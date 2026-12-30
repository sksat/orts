//! Pure simulation orchestration engine for `orts serve`.
//!
//! [`ServeEngine`] owns the simulation state machine — group construction,
//! propagation, snapshotting, the history buffer,
//! dynamic satellite add, and the terminated-event ring — with **no tokio,
//! no channels, and no wall-clock pacing**. The serve layer
//! ([`super::manager`]) wraps it in a tokio task and owns everything the
//! engine deliberately does not: the broadcast/oneshot wiring, the
//! idle/running/paused state machine, wall-clock pacing, and the stream-io
//! bridge lifecycle.
//!
//! Outbound traffic leaves the engine as return values (pre-serialized
//! broadcast strings on [`EngineInit`] / [`StepOutput`] / [`AddOutput`], and
//! the paced [`HistoryState`] list on [`StepOutput::states`]) rather than via
//! a channel, and stream-io bytes are pumped through an injected [`StreamIo`]
//! sink/source. That is what lets the engine — including its failure modes
//! (integration error, controller fault, stream overflow / stuck peer) — be
//! unit-tested in-process without a runtime.

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::Arc;

use orts::OrbitalState;
use orts::group::IndependentGroup;
use orts::group::prop_group::{PropGroupOutcome, SatId};
use orts::orbital::OrbitalSystem;
use orts::orbital::gravity::GravityField;
use orts::record::entity_path::EntityPath;
use orts::spacecraft::{SpacecraftDynamics, SpacecraftState};

use crate::config::SatelliteConfig;
use crate::satellite::{SatelliteInfo, SatelliteSpec};
use crate::sim::controlled::ControlledSatellite;
use crate::sim::core::{
    AttitudePayload, AttitudeSource, HistoryState, JointState, MechanismState, ModelLoads,
    accel_breakdown, make_history_state, sat_params, spacecraft_dynamics_for, spacecraft_loads,
};
use crate::sim::mode::{
    SimMode, ensure_streams_supported, select_sim_mode, unhonored_config_warnings,
    validate_satellite_spec,
};
use crate::sim::params::SimParams;
use orts::setup::{build_orbital_system, default_third_bodies};

use super::history::HistoryBuffer;
use super::pacing::Pacing;
use super::protocol::{WsMessage, state_json};
use super::stream_bridge::{OutboundPush, StreamKey};

/// The plugin cache this server's simulations share, in the async mode
/// `params` carries.
///
/// One cache serves the initial fleet and every satellite a client adds later,
/// so the mode is fixed when the simulation starts. `params` has it from
/// `PluginBackendOverrides`, which the serve command fills from its own
/// command line — a `serve` nobody asked keeps `Deterministic`.
#[cfg(feature = "plugin-wasm")]
fn build_plugin_cache(params: &SimParams) -> Result<orts::plugin::wasm::WasmPluginCache, String> {
    #[cfg(feature = "plugin-wasm-async")]
    let cache =
        orts::plugin::wasm::WasmPluginCache::new_with_async_mode(params.resolve_async_mode());
    #[cfg(not(feature = "plugin-wasm-async"))]
    let cache = orts::plugin::wasm::WasmPluginCache::new();
    cache.map_err(|e| format!("WASM plugin cache init failed: {e}"))
}

/// Sink/source for stream-io bytes, injected into [`ServeEngine::step_chunk`].
///
/// The engine knows only each satellite's declared stream *names* (indexed by
/// satellite position in the fleet); resolving those to concrete transports
/// (the tokio-backed [`super::stream_bridge::StreamEndpoint`]s) is the serve
/// layer's job. Keeping the resolution behind this trait is what lets tests
/// drive the engine's stream failure modes (overflow halt, stuck-peer halt)
/// with an in-memory fake instead of a live WebSocket bridge.
pub(super) trait StreamIo {
    /// Drain bytes staged for satellite index `sat_idx`, stream `name`, since
    /// the last tick. The bool is `true` when the staging buffer overflowed —
    /// bytes were lost to the bound, so the engine must halt the sim.
    fn take_inbound(&mut self, sat_idx: usize, name: &str) -> (Vec<u8>, bool);

    /// Forward FSW-produced bytes towards the active peer for satellite index
    /// `sat_idx`, stream `name`. [`OutboundPush::Stuck`] halts the sim.
    fn push_outbound(&mut self, sat_idx: usize, name: &str, bytes: Vec<u8>) -> OutboundPush;
}

/// Simulation group that dynamically switches between orbit-only, spacecraft, and controlled modes.
enum SimGroup {
    OrbitOnly(IndependentGroup<OrbitalSystem>),
    Spacecraft(IndependentGroup<SpacecraftDynamics<Box<dyn GravityField>>>),
    /// Plugin-controlled satellites (direct integration, no IndependentGroup).
    Controlled(Vec<ControlledSatellite>),
}

/// Extracted state from a single satellite for protocol serialization.
struct SatSnapshot {
    orbit: OrbitalState,
    attitude: Option<AttitudePayload>,
    /// What every model is doing to this satellite: accelerations per force,
    /// force and torque per model.
    loads: ModelLoads,
    joints: Vec<JointState>,
    mechanisms: Vec<MechanismState>,
}

impl SatSnapshot {
    /// This as the sample of the satellite at `entity_path` at sim time `t`.
    fn into_history_state(
        self,
        entity_path: EntityPath,
        t: f64,
        mu: f64,
        body_radius: f64,
    ) -> HistoryState {
        make_history_state(
            entity_path,
            t,
            self.orbit.position(),
            self.orbit.velocity(),
            mu,
            body_radius,
            self.loads,
            self.attitude,
        )
        .with_mechanisms(self.joints, self.mechanisms)
    }
}

impl SimGroup {
    fn propagate_to(&mut self, t: f64) -> Result<PropGroupOutcome, utsuroi::IntegrationError> {
        match self {
            SimGroup::OrbitOnly(g) => g.propagate_to(t),
            SimGroup::Spacecraft(g) => g.propagate_to(t),
            SimGroup::Controlled(_) => {
                // Controlled satellites are stepped via step_controlled_to(),
                // not through IndependentGroup::propagate_to.
                Ok(PropGroupOutcome {
                    terminations: vec![],
                })
            }
        }
    }

    /// Step controlled satellites up to target time `t` in dt_ctrl increments.
    ///
    /// Controller errors are fatal: a `PluginError` from `update()` means the
    /// controller output cannot be trusted (bad command, guest trap, stream-io
    /// overrun fault, ...), so the error is propagated and the caller halts
    /// the simulation instead of integrating bad state forward.
    /// `metas` is the caller's satellite metadata in group order, which is
    /// where the real ids live: an entry that waits must not depend on the
    /// group's ordering staying put, so what is queued is the id. Only a
    /// satellite that stopped costs one.
    ///
    /// `stopped` is an argument rather than a return value so a later
    /// satellite's error does not discard what was already collected: those
    /// satellites are marked terminated and answer `None` from then on, so a
    /// dropped entry is a termination that is never reported.
    fn step_controlled_to(
        &mut self,
        current_t: f64,
        target_t: f64,
        params: &SimParams,
        stopped: &mut Vec<(SatId, crate::sim::controlled::Termination)>,
        metas: &[SatMeta],
    ) -> Result<(), String> {
        let SimGroup::Controlled(sats) = self else {
            return Ok(());
        };
        // The two are built together, satellite by satellite, and nothing
        // removes or reorders either; this says so where an id is read.
        assert_eq!(
            metas.len(),
            sats.len(),
            "the satellite metadata and the controlled group have drifted apart"
        );
        for (i, sat) in sats.iter_mut().enumerate() {
            crate::config::validate_sample_period(sat.controller.sample_period())?;
            // `target_t - current_t` is the stream/output interval, which has
            // no reason to be a multiple of the controller period: this used
            // to call the controller once per span with `dt = span`, so a span
            // shorter than the period ran the controller too often and
            // shortened its hold.
            let term = crate::sim::controlled::advance_controlled(sat, current_t, target_t, params)
                .map_err(|e| format!("controlled simulation error at t={current_t:.3}: {e}"))?;
            if let Some(term) = term {
                // The id, not the index: the entry can wait across steps, and
                // a satellite added meanwhile pushes onto the same vector.
                stopped.push((SatId::from(metas[i].spec.id.as_str()), term));
            }
        }
        Ok(())
    }

    /// Number of satellites.
    fn len(&self) -> usize {
        match self {
            SimGroup::OrbitOnly(g) => g.satellites().count(),
            SimGroup::Spacecraft(g) => g.satellites().count(),
            SimGroup::Controlled(sats) => sats.len(),
        }
    }

    /// Check if satellite at index is terminated.
    fn is_terminated(&self, idx: usize) -> bool {
        match self {
            SimGroup::OrbitOnly(g) => g.satellites().nth(idx).unwrap().terminated,
            SimGroup::Spacecraft(g) => g.satellites().nth(idx).unwrap().terminated,
            SimGroup::Controlled(sats) => sats[idx].terminated.is_some(),
        }
    }

    /// Get the current time of satellite at index.
    fn sat_t(&self, idx: usize) -> f64 {
        match self {
            SimGroup::OrbitOnly(g) => g.satellites().nth(idx).unwrap().t,
            SimGroup::Spacecraft(g) => g.satellites().nth(idx).unwrap().t,
            // Controlled satellites don't track per-sat time in the group.
            // step_chunk uses target_t directly for these.
            SimGroup::Controlled(_) => f64::MAX,
        }
    }

    /// Extract snapshot (orbit + optional attitude + accel breakdown) for satellite at index.
    fn snapshot(&self, idx: usize, t: f64) -> SatSnapshot {
        match self {
            SimGroup::OrbitOnly(g) => {
                let (entry, dyn_sys) = g.satellites_with_dynamics().nth(idx).unwrap();
                SatSnapshot {
                    orbit: entry.state.clone(),
                    attitude: None,
                    // No attitude, so no body frame to report a model's load in.
                    loads: ModelLoads::accelerations(accel_breakdown(dyn_sys, t, &entry.state)),
                    joints: Vec::new(),
                    mechanisms: Vec::new(),
                }
            }
            SimGroup::Spacecraft(g) => {
                let (entry, dyn_sys) = g.satellites_with_dynamics().nth(idx).unwrap();
                let sc = &entry.state.plant;
                let q = sc.attitude.quaternion;
                let w = sc.attitude.angular_velocity;
                SatSnapshot {
                    orbit: sc.orbit.clone(),
                    attitude: Some(AttitudePayload {
                        quaternion_wxyz: [q[0], q[1], q[2], q[3]],
                        angular_velocity_body: [w[0], w[1], w[2]],
                        source: AttitudeSource::Propagated,
                        rw_momentum: None,
                    }),
                    loads: spacecraft_loads(dyn_sys, t, &entry.state),
                    joints: Vec::new(),
                    mechanisms: Vec::new(),
                }
            }
            SimGroup::Controlled(sats) => {
                let sat = &sats[idx];
                let sc = &sat.state.plant;
                let q = sc.attitude.quaternion;
                let w = sc.attitude.angular_velocity;
                let rw_mom = if sat.has_rw && !sat.state.aux.is_empty() {
                    Some(sat.state.aux.clone())
                } else {
                    None
                };
                SatSnapshot {
                    orbit: sc.orbit.clone(),
                    attitude: Some(AttitudePayload {
                        quaternion_wxyz: [q[0], q[1], q[2], q[3]],
                        angular_velocity_body: [w[0], w[1], w[2]],
                        source: AttitudeSource::Propagated,
                        rw_momentum: rw_mom,
                    }),
                    loads: spacecraft_loads(&sat.dynamics, t, &sat.state),
                    joints: sat.joint_devices.joints_at(t),
                    mechanisms: sat.joint_devices.mechanisms_at(t),
                }
            }
        }
    }

    /// Push a new satellite (orbit-only mode).
    fn push_orbit_satellite(
        &mut self,
        id: &str,
        state: OrbitalState,
        t: f64,
        system: OrbitalSystem,
    ) {
        match self {
            SimGroup::OrbitOnly(g) => g.push_satellite_at(id, state, t, system),
            SimGroup::Spacecraft(_) | SimGroup::Controlled(_) => {
                panic!("Cannot add orbit-only satellite to spacecraft/controlled simulation")
            }
        }
    }

    /// Push a new controlled satellite. Requires the group to be in
    /// `Controlled` mode.
    #[cfg(feature = "plugin-wasm")]
    fn push_controlled_satellite(&mut self, sat: ControlledSatellite) {
        match self {
            SimGroup::Controlled(sats) => sats.push(sat),
            SimGroup::OrbitOnly(_) | SimGroup::Spacecraft(_) => {
                panic!("Cannot add controlled satellite to orbit-only/spacecraft simulation")
            }
        }
    }
}

/// Maximum number of replay-able `simulation_terminated` events the server
/// retains for late-connecting clients. Without a cap, long-running sims with
/// many deorbiting satellites would grow this vector unbounded, and every new
/// client would pay the replay cost.
pub(super) const TERMINATED_EVENTS_CAP: usize = 1024;

/// Push a serialized `simulation_terminated` message into a ring-buffered
/// event queue, dropping the oldest entries once the cap is reached.
pub(super) fn push_terminated_capped(events: &mut VecDeque<String>, msg: String) {
    events.push_back(msg);
    while events.len() > TERMINATED_EVENTS_CAP {
        events.pop_front();
    }
}

/// Per-satellite metadata for serve mode.
struct SatMeta {
    spec: SatelliteSpec,
    next_save_t: f64,
}

/// Snapshot of engine state for a (re)connecting client, assembled by the
/// serve layer into a [`super::manager::SimStatusResponse`]. The engine is
/// deliberately unaware of the running/paused distinction (that lives in the
/// serve loop), so this carries only the data, not the state label.
pub(super) struct StatusData {
    pub info_json: String,
    pub terminated_events: Vec<String>,
    pub history_states: Vec<HistoryState>,
}

/// What [`ServeEngine::build`] hands back to the serve layer: the engine plus
/// the side effects the serve layer must perform (broadcast the initial
/// Info/State messages; register the stream-io bridge endpoints).
pub(super) struct EngineInit {
    pub engine: ServeEngine,
    /// Pre-serialized Info + initial-state messages to broadcast immediately.
    pub initial_broadcasts: Vec<String>,
    /// Per-satellite `(sat_id, declared stream names)`, indexed like the
    /// fleet. The serve layer flattens this into the bridge's endpoint keys
    /// and resolves each into a [`super::stream_bridge::StreamEndpoint`].
    pub stream_layout: Vec<(String, Vec<String>)>,
}

/// Result of [`ServeEngine::step_chunk`]: the paced state samples plus any
/// immediate broadcasts (currently `simulation_terminated` events) produced
/// during the chunk.
#[derive(Debug)]
pub(super) struct StepOutput {
    /// Per-output-interval state samples, sorted by time. The serve layer
    /// paces these to the wall clock.
    pub states: Vec<HistoryState>,
    /// Pre-serialized messages to broadcast immediately (not paced), in order.
    pub broadcasts: Vec<String>,
}

/// A chunk that ended on an error, with what it had already produced.
///
/// The intervals before the failing one are done: the satellites they stopped
/// were reported and put in the replay list, and their samples on an output
/// interval are in the history. The partial output holds more than that: the
/// samples between output intervals (a stream step shorter than
/// `output_interval` produces them, and the history does not keep them), and
/// the terminations of controlled satellites the failing interval confirmed
/// before it failed. Handing them back with the error is what lets the serve layer
/// deliver them to the clients that are connected — otherwise a permanent
/// fault (a guest trap, a bad command) means a termination those clients never
/// hear about, while a client that connects later reads it from the replay
/// list.
pub(super) struct ChunkFailure {
    /// Why the chunk stopped, as the serve layer reports it.
    pub error: String,
    /// The samples and broadcasts the intervals before it produced.
    pub partial: StepOutput,
}

impl std::fmt::Debug for ChunkFailure {
    /// The counts rather than the samples: this is what a test's `expect`
    /// prints, and a chunk's worth of states is unreadable there.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChunkFailure")
            .field("error", &self.error)
            .field("states", &self.partial.states.len())
            .field("broadcasts", &self.partial.broadcasts.len())
            .finish()
    }
}

/// Result of [`ServeEngine::add_satellite`].
pub(super) struct AddOutput {
    pub info: SatelliteInfo,
    pub t: f64,
    /// Pre-serialized State + `satellite_added` messages to broadcast.
    pub broadcasts: Vec<String>,
}

/// Pure simulation orchestration engine. See the module docs for the
/// engine/serve responsibility split.
pub(super) struct ServeEngine {
    params: Arc<SimParams>,
    group: SimGroup,
    metas: Vec<SatMeta>,
    history: HistoryBuffer,
    /// The Info message as built, kept typed so a satellite added at runtime
    /// can be appended to it: `status_data` hands this to every client that
    /// connects after the add.
    info: WsMessage,
    /// Ring-buffered queue of `simulation_terminated` payloads, replayed to
    /// late-connecting clients. Bounded by [`TERMINATED_EVENTS_CAP`] to avoid
    /// unbounded growth in long-running sims with many deorbiting satellites.
    terminated_events: VecDeque<String>,
    /// Controlled satellites that stopped and have not been reported yet.
    ///
    /// A satellite that stopped answers `None` from then on, so a dropped entry
    /// is a termination nothing else would report. An error raised while
    /// stepping a later satellite of the same interval therefore leaves the
    /// entries here.
    ///
    /// Entries taken in an interval that then fails are reported all the same:
    /// their broadcast is part of the [`ChunkFailure::partial`] the chunk hands
    /// back, and the serve layer sends that before it pauses the run.
    pending_terminations: Vec<(SatId, crate::sim::controlled::Termination)>,
    /// The error of the chunk that failed, once one has. Set by
    /// [`Self::step_chunk`] and never cleared: every error it returns ends the
    /// engine's run, and a new run is a new engine.
    ///
    /// An interval steps each controlled satellite before the clock moves.
    /// `advance_controlled` commits a satellite's state at every controller
    /// tick, while `current_t` and `steps_done` advance only once the whole
    /// interval has gone through. A failure in between leaves the satellites
    /// ahead of `current_t`: a controller's `update` that fails after the
    /// integration to its tick, or a stuck outbound peer once every satellite
    /// reached the interval's end. `advance_controlled` integrates from the
    /// time it is handed, so stepping on would take the advanced state for one
    /// at the older time (#538).
    halted: Option<String>,
    current_t: f64,
    /// How many `stream_step` boundaries have been crossed. The next boundary
    /// is `(steps_done + 1) * stream_step`, not `current_t + stream_step`:
    /// repeated addition drifts below the exact multiple — measured, six 0.1 s
    /// steps accumulate to 0.6 while `6 * 0.1` is 0.6000000000000001 — and a
    /// controller tick scheduled on the exact multiple would then fall outside
    /// the interval that should have run it, and be taken a whole interval
    /// late.
    steps_done: u64,
    /// Each satellite's declared stream names, indexed like `metas`. The
    /// engine iterates these to pump the injected [`StreamIo`]; resolving a
    /// name to a transport is the serve layer's concern.
    sat_streams: Vec<Vec<String>>,
    /// Sim-time step per output interval. Equal to `params.stream_interval`
    /// normally; lowered to the controller tick when stream-io streams are
    /// wired so the bridge pumps (and the serve wall clock syncs) at tick
    /// granularity.
    stream_step: f64,
    /// Whether any satellite declared stream-io streams. When `true` each
    /// output interval is one controller tick, and [`Self::pacing`] is
    /// realtime.
    has_streams: bool,
    /// The pacing the serve loop runs this simulation at, as announced in
    /// `info`.
    pacing: Pacing,
    /// Shared WASM plugin cache, kept alive for the whole engine lifetime so
    /// dynamic `add_satellite` calls can reuse the compiled guest components
    /// and (for the async backend) the shared runtime thread. `None` outside
    /// controlled mode or when `plugin-wasm` is disabled.
    #[cfg(feature = "plugin-wasm")]
    wasm_cache: Option<orts::plugin::wasm::WasmPluginCache>,
    /// Resolved plugin backend (sync / async) for this engine. Locked in at
    /// construction so dynamic additions stay on the same backend as the
    /// initial fleet.
    #[cfg(feature = "plugin-wasm")]
    plugin_backend: Option<crate::sim::params::ResolvedPluginBackend>,
}

impl ServeEngine {
    /// Build the engine from resolved [`SimParams`], emitting the initial
    /// Info/State broadcasts and the stream layout the serve layer needs.
    ///
    /// Keeping the constructor's only "input" type `Arc<SimParams>` is
    /// deliberate: when config assembly is unified (issue #98) this is the
    /// single line that changes to take a `SimulationPlan` — nothing leaks
    /// into the serve loop or the connection layer.
    /// `pacing` is the one the simulation was asked to run at; it is carried
    /// into `info` as [`Pacing::for_fleet`] resolves it, and kept for the
    /// serve loop ([`Self::pacing`]). The engine itself never looks at a clock.
    pub(super) fn build(
        params: Arc<SimParams>,
        mut history: HistoryBuffer,
        pacing: Pacing,
    ) -> Result<EngineInit, String> {
        let config = params.integrator_config();

        let body_radius = params.body.properties().radius;
        let atmosphere_altitude = params.body.properties().atmosphere_altitude;

        // Mode selection is shared with `orts run` so the same config cannot
        // get attitude dynamics under one entry point and not the other.
        let mode = select_sim_mode(&params.satellites)?;
        // The same check the runtime `add_satellite` path applies, so a config
        // that starts the server is held to it too: `serve --config` reaches
        // here without passing through `validate_sim_config`.
        for spec in &params.satellites {
            validate_satellite_spec(spec)?;
        }
        // No logger is installed in the CLI, so warnings go to stderr
        // directly rather than through `log`.
        for w in unhonored_config_warnings(&params.satellites, mode, false) {
            eprintln!("Warning: {w}");
        }
        let use_spacecraft = mode == SimMode::Spacecraft;
        let has_controller = mode == SimMode::Controlled;

        let mut metas: Vec<SatMeta> = Vec::new();
        let third_bodies = default_third_bodies(&params.body)
            .map_err(|e| format!("central body {}: {e}", params.body.properties().name))?;

        // Eagerly build the WASM plugin cache so the same instance
        // can serve both the initial fleet and any dynamic
        // `add_satellite` calls received later. For non-controlled
        // runs the cache stays `None` and dynamic add will reject
        // satellites with a `controller` config.
        #[cfg(feature = "plugin-wasm")]
        let (mut wasm_cache, plugin_backend) = if has_controller {
            (
                Some(build_plugin_cache(&params)?),
                Some(params.resolve_plugin_backend()),
            )
        } else {
            (None, None)
        };

        let group = if has_controller {
            // Plugin-controlled mode: direct integration under the controller.
            let mut controlled_sats = Vec::new();
            {
                #[cfg(feature = "plugin-wasm")]
                let mut ctx = crate::sim::controlled::ControlledBuildContext {
                    params: &params,
                    wasm_cache: wasm_cache
                        .as_mut()
                        .expect("wasm_cache must be Some when has_controller"),
                    plugin_backend: plugin_backend
                        .expect("plugin_backend must be Some when has_controller"),
                };
                #[cfg(not(feature = "plugin-wasm"))]
                let mut ctx = crate::sim::controlled::ControlledBuildContext { params: &params };
                for spec in &params.satellites {
                    let mut sat = crate::sim::controlled::build_controlled_satellite(
                        spec,
                        params.epoch,
                        0.0,
                        &mut ctx,
                    )
                    .map_err(|e| format!("controlled satellite '{}': {e}", spec.id))?;
                    // `serve` routes no msg-io; see `ControlledSatellite`.
                    sat.discards_messages = true;
                    controlled_sats.push(sat);
                    metas.push(SatMeta {
                        spec: spec.clone(),
                        next_save_t: params.output_interval,
                    });
                }
            }

            SimGroup::Controlled(controlled_sats)
        } else if use_spacecraft {
            let sc_event_checker = move |_t: f64,
                                         state: &orts::effector::AugmentedState<
                SpacecraftState,
            >|
                  -> ControlFlow<String> {
                let r = state.plant.orbit.position().magnitude();
                if r < body_radius {
                    ControlFlow::Break(format!("collision at {:.1} km altitude", r - body_radius))
                } else if let Some(atm_alt) = atmosphere_altitude {
                    if r < body_radius + atm_alt {
                        ControlFlow::Break(format!(
                            "atmospheric entry at {:.1} km altitude",
                            r - body_radius
                        ))
                    } else {
                        ControlFlow::Continue(())
                    }
                } else {
                    ControlFlow::Continue(())
                }
            };
            let mut sc_group = IndependentGroup::new(config)
                .with_root_search(params.root_search)
                .with_sample_interval(crate::sim::core::EVENT_SAMPLE_INTERVAL_S)
                .with_event_checker(sc_event_checker);

            for spec in &params.satellites {
                let att = spec.attitude_config.as_ref().unwrap();
                let dynamics = spacecraft_dynamics_for(spec, att, &params, &third_bodies)?;

                let orbit = spec
                    .initial_state(params.mu, params.epoch)
                    .map_err(|e| format!("satellite '{}': {e}", spec.id))?;
                let plant = SpacecraftState {
                    orbit,
                    attitude: orts::attitude::AttitudeState {
                        quaternion: att.normalized_initial_quaternion(),
                        angular_velocity: nalgebra::Vector3::from_row_slice(
                            &att.initial_angular_velocity,
                        ),
                    },
                    mass: att.mass,
                };
                let initial = dynamics.initial_augmented_state(plant);
                sc_group = sc_group.add_satellite(spec.id.as_str(), initial, dynamics);
                metas.push(SatMeta {
                    spec: spec.clone(),
                    next_save_t: params.output_interval,
                });
            }
            SimGroup::Spacecraft(sc_group)
        } else {
            let orbit_event_checker = move |_t: f64, state: &OrbitalState| -> ControlFlow<String> {
                let r = state.position().magnitude();
                if r < body_radius {
                    ControlFlow::Break(format!("collision at {:.1} km altitude", r - body_radius))
                } else if let Some(atm_alt) = atmosphere_altitude {
                    if r < body_radius + atm_alt {
                        ControlFlow::Break(format!(
                            "atmospheric entry at {:.1} km altitude",
                            r - body_radius
                        ))
                    } else {
                        ControlFlow::Continue(())
                    }
                } else {
                    ControlFlow::Continue(())
                }
            };
            let mut orbit_group = IndependentGroup::new(config)
                .with_root_search(params.root_search)
                .with_sample_interval(crate::sim::core::EVENT_SAMPLE_INTERVAL_S)
                .with_event_checker(orbit_event_checker);

            for spec in &params.satellites {
                let system = build_orbital_system(
                    &params.body,
                    params.central_gravity(),
                    params.epoch,
                    &sat_params(spec),
                    &third_bodies,
                    params.build_atmosphere_model(),
                )
                .map_err(|e| format!("solar force models: {e}"))?;
                let initial = spec
                    .initial_state(params.mu, params.epoch)
                    .map_err(|e| format!("satellite '{}': {e}", spec.id))?;
                orbit_group = orbit_group.add_satellite(spec.id.as_str(), initial, system);
                metas.push(SatMeta {
                    spec: spec.clone(),
                    next_save_t: params.output_interval,
                });
            }
            SimGroup::OrbitOnly(orbit_group)
        };

        // Build the Info message (broadcast by the serve layer; also retained
        // for status replay to late-connecting clients).
        let has_streams = metas.iter().any(|m| !m.spec.streams.is_empty());
        let pacing = pacing.for_fleet(has_streams);
        let info_msg = build_info_message(&params, pacing)?;
        let info_json = serde_json::to_string(&info_msg).expect("failed to serialize info");
        let mut initial_broadcasts = vec![info_json];

        // Emit initial states.
        #[allow(clippy::needless_range_loop)]
        for i in 0..group.len() {
            let hs = group.snapshot(i, 0.0).into_history_state(
                metas[i].spec.entity_path(),
                0.0,
                params.mu,
                body_radius,
            );
            initial_broadcasts.push(state_json(&hs));
            history.push(hs);
        }

        // Validate every declared stream-io stream of this fleet. Registration
        // of the bridge endpoints themselves is the serve layer's job (it owns
        // the tokio-backed bridge); the engine only validates and reports the
        // layout.
        let stream_keys: Vec<StreamKey> = metas
            .iter()
            .flat_map(|m| {
                let id = m.spec.id.clone();
                m.spec
                    .streams
                    .iter()
                    .map(move |s| (id.clone(), s.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        // Streams are pumped through the controller; in orbit-only /
        // spacecraft mode the endpoints would be black holes (accepted but
        // never drained). Rejected by the same rule `orts run` applies.
        ensure_streams_supported(mode, &params.satellites)?;
        // A duplicate (sat, stream) pair would pump the same controller
        // stream twice per tick and alias one endpoint; reject it. Both
        // parts also become URL path segments (`/stream/{sat}/{stream}`),
        // so an empty or '/'-containing name would mint an unreachable
        // endpoint — reject those too.
        {
            let mut seen = std::collections::HashSet::new();
            for key in &stream_keys {
                let (sat, stream) = key;
                if invalid_path_segment(sat) || invalid_path_segment(stream) {
                    return Err(format!(
                        "invalid stream declaration '{stream}' on satellite '{sat}': \
                         satellite ids and stream names must be non-empty and must \
                         not contain '/' (they form the endpoint URL path)"
                    ));
                }
                if !seen.insert(key) {
                    return Err(format!(
                        "duplicate stream declaration '{stream}' on satellite '{sat}'"
                    ));
                }
            }
        }

        // Per-satellite declared stream names, indexed like `metas`. The
        // engine pumps these; the serve layer resolves them to endpoints.
        let sat_streams: Vec<Vec<String>> = metas.iter().map(|m| m.spec.streams.clone()).collect();
        let stream_layout: Vec<(String, Vec<String>)> = metas
            .iter()
            .map(|m| (m.spec.id.clone(), m.spec.streams.clone()))
            .collect();

        // With stream-io streams wired, the loop runs in realtime and steps
        // one controller tick at a time. `step_controlled_to` steps *every*
        // controller over each interval, so a global tick shorter than a
        // controller's own period would over-step it; require a uniform
        // sample period (resolving it here surfaces a mixed-rate fleet as a
        // construction error, handled uniformly with other startup errors).
        let stream_step = if has_streams {
            let SimGroup::Controlled(sats) = &group else {
                // Unreachable: the stream-keys check above already rejected
                // declared streams outside controlled mode.
                return Err("stream-io bridge requires a controlled simulation".to_string());
            };
            let periods: Vec<f64> = sats.iter().map(|s| s.controller.sample_period()).collect();
            uniform_tick(&periods)?
        } else {
            params.stream_interval
        };

        let engine = ServeEngine {
            params,
            group,
            metas,
            history,
            info: info_msg,
            terminated_events: VecDeque::new(),
            pending_terminations: Vec::new(),
            halted: None,
            current_t: 0.0,
            steps_done: 0,
            sat_streams,
            stream_step,
            has_streams,
            pacing,
            #[cfg(feature = "plugin-wasm")]
            wasm_cache,
            #[cfg(feature = "plugin-wasm")]
            plugin_backend,
        };

        Ok(EngineInit {
            engine,
            initial_broadcasts,
            stream_layout,
        })
    }

    /// Whether the fleet declared stream-io streams, which step one
    /// controller tick per output interval and always run in realtime.
    pub(super) fn has_streams(&self) -> bool {
        self.has_streams
    }

    /// The pacing to run at: the one asked for, or realtime when the fleet
    /// has streams (see [`Pacing::for_fleet`]).
    pub(super) fn pacing(&self) -> Pacing {
        self.pacing
    }

    /// Sim-time advanced per output interval (the realtime tick when streams
    /// are wired, otherwise `params.stream_interval`). The serve layer uses
    /// this to size each chunk's wall-clock budget. Distinct from
    /// [`step_chunk`](Self::step_chunk), which actually advances the sim.
    pub(super) fn effective_step(&self) -> f64 {
        self.stream_step
    }

    /// Current simulation time.
    pub(super) fn current_t(&self) -> f64 {
        self.current_t
    }

    /// The error that halted this engine, if a chunk has failed. The engine
    /// does not step again once it has (see the field's doc).
    pub(super) fn halted(&self) -> Option<&str> {
        self.halted.as_deref()
    }

    /// Pump staged inbound bytes from the injected sink into each controller
    /// (frozen into the FSW's next tick). A staging overflow halts the sim
    /// (bytes were lost to the bound — the no-drop contract is broken).
    fn pump_streams_inbound(&mut self, streams: &mut dyn StreamIo) -> Result<(), String> {
        let SimGroup::Controlled(sats) = &mut self.group else {
            return Ok(());
        };
        for (i, sat) in sats.iter_mut().enumerate() {
            let Some(names) = self.sat_streams.get(i) else {
                continue; // defensive: sat_streams is kept metas-aligned
            };
            for name in names {
                let (bytes, overflowed) = streams.take_inbound(i, name);
                if overflowed {
                    return Err(format!(
                        "stream-io: inbound staging overflow on {}/{name} (sim not draining fast enough)",
                        self.metas[i].spec.id
                    ));
                }
                if !bytes.is_empty() {
                    sat.controller.stream_deliver(name, bytes);
                }
            }
        }
        Ok(())
    }

    /// Pump FSW-written bytes out through the injected source. A connected but
    /// stuck peer halts the sim (no-drop contract); no peer discards
    /// (transient-disconnect policy).
    fn pump_streams_outbound(&mut self, streams: &mut dyn StreamIo) -> Result<(), String> {
        let SimGroup::Controlled(sats) = &mut self.group else {
            return Ok(());
        };
        for (i, sat) in sats.iter_mut().enumerate() {
            let Some(names) = self.sat_streams.get(i) else {
                continue; // defensive: sat_streams is kept metas-aligned
            };
            for name in names {
                let bytes = sat.controller.stream_take(name);
                if bytes.is_empty() {
                    continue;
                }
                match streams.push_outbound(i, name, bytes) {
                    OutboundPush::Sent | OutboundPush::NoPeer => {}
                    OutboundPush::Stuck => {
                        return Err(format!(
                            "stream-io: peer on {}/{name} is connected but not draining",
                            self.metas[i].spec.id
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// Propagate `outputs_per_chunk` output intervals, collecting outputs.
    ///
    /// Any fatal error — a controller fault (bad command / guest trap /
    /// stream-io overrun) or an integration error — aborts the chunk with
    /// `Err`; the serve layer halts (pauses) the simulation rather than
    /// integrating untrusted state forward.
    ///
    /// Every error ends the engine's run: the first is kept in `halted`, and
    /// each later call returns it again without touching the satellites.
    pub(super) fn step_chunk(
        &mut self,
        outputs_per_chunk: usize,
        streams: &mut dyn StreamIo,
    ) -> Result<StepOutput, ChunkFailure> {
        if let Some(fault) = &self.halted {
            // A halted engine steps nothing, so there is nothing to hand back.
            return Err(ChunkFailure {
                error: format!("the simulation halted on a fault and does not step again: {fault}"),
                partial: StepOutput {
                    states: Vec::new(),
                    broadcasts: Vec::new(),
                },
            });
        }
        let chunk = self.run_chunk(outputs_per_chunk, streams);
        if let Err(failure) = &chunk {
            self.halted = Some(failure.error.clone());
        }
        chunk
    }

    /// The intervals of one chunk. [`Self::step_chunk`] keeps the error that
    /// ends it.
    fn run_chunk(
        &mut self,
        outputs_per_chunk: usize,
        streams: &mut dyn StreamIo,
    ) -> Result<StepOutput, ChunkFailure> {
        let mut all_outputs = Vec::new();
        let mut broadcasts = Vec::new();
        let body_radius = self.params.body.properties().radius;

        for _ in 0..outputs_per_chunk {
            if let Err(error) =
                self.step_one_interval(streams, body_radius, &mut all_outputs, &mut broadcasts)
            {
                // A satellite this interval stopped before it failed is
                // reported here: the interval turns its entry into a message
                // only after every satellite has been stepped.
                self.report_pending_terminations(&mut broadcasts);
                all_outputs.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
                return Err(ChunkFailure {
                    error,
                    partial: StepOutput {
                        states: all_outputs,
                        broadcasts,
                    },
                });
            }
        }

        all_outputs.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
        Ok(StepOutput {
            states: all_outputs,
            broadcasts,
        })
    }

    /// One output interval: the pumps, the step, the samples it produces.
    ///
    /// Separate from [`ServeEngine::step_chunk`] so that the samples and
    /// broadcasts an interval finished are kept by the caller, whichever way
    /// this interval ends.
    fn step_one_interval(
        &mut self,
        streams: &mut dyn StreamIo,
        body_radius: f64,
        all_outputs: &mut Vec<HistoryState>,
        broadcasts: &mut Vec<String>,
    ) -> Result<(), String> {
        let target_t = (self.steps_done + 1) as f64 * self.stream_step;

        // stream-io bridge: freeze this interval's inbound bytes into the
        // controllers before stepping; flush FSW output to the peers
        // after. (With streams wired, `stream_step` equals the controller
        // tick, so this is the tick-boundary pump.)
        self.pump_streams_inbound(streams)?;

        // Controlled satellites: step in dt_ctrl increments up to target_t.
        // Into the engine's own queue: an error here halts the run, and what
        // stopped before it is reported by `run_chunk`'s failure branch,
        // since the engine does not step again after a fault (see `halted`).
        self.group.step_controlled_to(
            self.current_t,
            target_t,
            &self.params,
            &mut self.pending_terminations,
            &self.metas,
        )?;

        self.pump_streams_outbound(streams)?;

        // Integration errors are no longer fatal panics: surface them as
        // an engine error so the serve layer halts gracefully (and so the
        // failure mode is unit-testable without a runtime).
        let outcome = self
            .group
            .propagate_to(target_t)
            .map_err(|e| format!("integration error at t={target_t:.3}: {e}"))?;

        let n = self.group.len();
        let is_controlled = matches!(self.group, SimGroup::Controlled(_));
        for i in 0..n {
            if self.group.is_terminated(i) {
                continue;
            }

            let t = if is_controlled {
                target_t
            } else {
                self.group.sat_t(i)
            };
            let hs = self.group.snapshot(i, t).into_history_state(
                self.metas[i].spec.entity_path(),
                t,
                self.params.mu,
                body_radius,
            );

            if hs.t >= self.metas[i].next_save_t - 1e-9 {
                self.history.push(hs.clone());
                self.metas[i].next_save_t += self.params.output_interval;
            }

            all_outputs.push(hs);
        }

        // The controlled satellites are stepped outside `propagate_to`, so
        // their terminations are added here and travel the same path: the
        // broadcast, and the ring replayed to a client that reconnects.
        let mut outcome = outcome;
        for (id, term) in std::mem::take(&mut self.pending_terminations) {
            outcome
                .terminations
                .push(orts::group::prop_group::SatelliteTermination {
                    satellite_id: id,
                    t: term.t,
                    reason: term.reason,
                });
        }

        for term in &outcome.terminations {
            self.report_termination(&term.satellite_id, term.t, &term.reason, broadcasts);
        }

        self.current_t = target_t;
        self.steps_done += 1;
        Ok(())
    }

    /// Announce one satellite's termination: the log line, the replay list and
    /// the broadcast the connected clients receive.
    fn report_termination(
        &mut self,
        satellite_id: &SatId,
        t: f64,
        reason: &str,
        broadcasts: &mut Vec<String>,
    ) {
        eprintln!("Simulation terminated for {satellite_id} at t={t:.2}s: {reason}");
        let sid_str: &str = satellite_id.as_ref();
        let term_entity_path =
            orts::record::entity_path::EntityPath::parse(&format!("/world/sat/{sid_str}"));
        let msg = serde_json::to_string(&WsMessage::SimulationTerminated {
            entity_path: term_entity_path,
            t,
            reason: reason.to_string(),
        })
        .expect("failed to serialize termination message");
        push_terminated_capped(&mut self.terminated_events, msg.clone());
        broadcasts.push(msg);
    }

    /// Report the controlled terminations an interval confirmed before it
    /// failed.
    ///
    /// `step_controlled_to` stops a satellite and leaves it in
    /// `pending_terminations`; the interval turns those into messages after it
    /// has stepped every satellite, so a failure in between (a later
    /// satellite's controller, the outbound pump, the integration) would leave
    /// them in the queue. A fault that does not clear means no later interval
    /// takes them, and they would reach neither the connected clients nor the
    /// replay list.
    fn report_pending_terminations(&mut self, broadcasts: &mut Vec<String>) {
        for (id, term) in std::mem::take(&mut self.pending_terminations) {
            self.report_termination(&id, term.t, &term.reason, broadcasts);
        }
    }

    /// Record a satellite added at runtime in the retained Info.
    ///
    /// A client that connects after the add is sent this snapshot and never
    /// sees the `satellite_added` broadcast, so without this the satellite is
    /// missing from its metadata — the models it carries among them.
    fn remember_satellite(&mut self, satellite: SatelliteInfo) {
        if let WsMessage::Info { satellites, .. } = &mut self.info {
            match satellites.iter_mut().find(|s| s.id == satellite.id) {
                Some(existing) => *existing = satellite,
                None => satellites.push(satellite),
            }
        }
    }

    /// Assemble the status snapshot for a (re)connecting client.
    ///
    /// The history is always a bounded, downsampled overview maintained in
    /// O(1) regardless of sim duration — see [`HistoryBuffer::overview`] — so
    /// reconnects to long-running sims never ship an unbounded payload. The
    /// server is deliberately time-range-agnostic: any display window the
    /// client cares about is served from its own buffers plus follow-up
    /// [`query_range`](Self::query_range) requests.
    pub(super) fn status_data(&self) -> StatusData {
        StatusData {
            info_json: serde_json::to_string(&self.info).expect("failed to serialize info"),
            terminated_events: self.terminated_events.iter().cloned().collect(),
            history_states: self.history.overview(),
        }
    }

    /// The status as of `sent_until`: what a client has been sent while a
    /// realtime interval holds back states the engine has already stepped.
    ///
    /// Terminations after `sent_until` are left out, and so are history
    /// samples. The overview keeps its newest sample by overwriting its last
    /// one once it thins out, so the newest sample sent may be gone from it;
    /// `newest_sent` (the serve loop's own record, one per satellite) puts it
    /// back. Taken from the history instead, it could mean reading the whole
    /// recording back from disk on a reconnect.
    pub(super) fn status_data_until<'a>(
        &self,
        sent_until: f64,
        newest_sent: impl IntoIterator<Item = &'a HistoryState>,
    ) -> StatusData {
        let mut data = self.status_data();
        data.terminated_events.retain(|json| {
            serde_json::from_str::<serde_json::Value>(json)
                .ok()
                .and_then(|v| v["t"].as_f64())
                .is_none_or(|t| t <= sent_until)
        });
        data.history_states.retain(|s| s.t <= sent_until);
        for state in newest_sent {
            let present = data
                .history_states
                .iter()
                .any(|s| s.entity_path == state.entity_path && s.t >= state.t);
            if state.t <= sent_until && !present {
                data.history_states.push(state.clone());
            }
        }
        data.history_states
            .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
        data
    }

    /// Query a time range from history (filtered before downsampling so the
    /// `max_points` budget applies to the target entity only).
    pub(super) fn query_range(
        &self,
        t_min: f64,
        t_max: f64,
        max_points: Option<usize>,
        entity_path: Option<&orts::record::entity_path::EntityPath>,
    ) -> Vec<HistoryState> {
        self.history
            .query_range(t_min, t_max, max_points, entity_path)
    }

    /// Add a satellite to the running simulation, dispatching on the current
    /// mode. Returns the new satellite's info plus the State + `satellite_added`
    /// messages for the serve layer to broadcast.
    pub(super) fn add_satellite(
        &mut self,
        satellite: SatelliteConfig,
    ) -> Result<AddOutput, String> {
        // stream-io streams require an endpoint registered before the loop's
        // realtime/pacing mode was decided; dynamic wiring is not supported.
        if !satellite.streams.is_empty() {
            return Err(
                "Dynamically added satellites cannot declare stream-io streams; \
                 declare them in the initial config."
                    .to_string(),
            );
        }

        // The id has to name an entity of its own, and one no satellite in the
        // running fleet already answers to. Both paths below resolve the id from
        // `self.metas.len()`, so an entry with no `id` becomes `sat-<len>` —
        // which the initial config may have already spelled out — and the two
        // would share an entity path: commands reach whichever comes last and
        // state lookups find the first. Same rules a config file gets, applied
        // against the fleet as it stands rather than against one list.
        let id = satellite.resolved_id(self.metas.len());
        crate::satellite::validate_id(&id)?;
        let entity = crate::satellite::entity_path_for_id(&id).to_string();
        if let Some(taken) = self
            .metas
            .iter()
            .find(|m| m.spec.entity_path().to_string() == entity)
        {
            return Err(format!(
                "satellite id '{id}' names the same entity as '{}', which is already in \
                 the simulation; ids must be unique{}",
                taken.spec.id,
                if satellite.id.is_none() {
                    format!(
                        " — this request has no `id`, so it defaults to '{id}'; give it an explicit id"
                    )
                } else {
                    String::new()
                }
            ));
        }

        // Branch on the running simulation mode. Controlled and spacecraft
        // paths are handled inline; the orbit-only path continues below.
        match &self.group {
            SimGroup::Controlled(_) => return self.add_controlled_satellite(satellite),
            SimGroup::Spacecraft(_) => {
                return Err("Cannot add satellite to spacecraft simulation".to_string());
            }
            SimGroup::OrbitOnly(_) => {}
        }

        // Reject attitude-enabled satellites in orbit-only mode
        if satellite.attitude.is_some() {
            return Err(
                "Cannot add attitude-enabled satellite to orbit-only simulation. \
                 Start with attitude config for all satellites to use spacecraft mode."
                    .to_string(),
            );
        }
        // A controller here would never be stepped: the orbit-only group has no
        // control loop, and the mode is fixed at construction. Reject rather
        // than accept the satellite and drop its controller.
        if satellite.controller.is_some() {
            return Err(
                "Cannot add a controlled satellite to orbit-only simulation: the control \
                 loop is not running, so the controller would never be stepped. Start with \
                 a controller on every satellite to use controlled mode."
                    .to_string(),
            );
        }

        // Field-level validation, as the controlled add path does. Without it
        // this path held a dynamically-added satellite to a weaker standard
        // than the same config loaded from a file.
        satellite.validate()?;

        let sat_index = self.metas.len();
        let spec = satellite.to_satellite_spec(sat_index, self.params.body, self.params.mu)?;
        // The rules a built spec answers to, the controlled add path's included
        // (#492): the derived period reaches clients in `SatelliteInfo`, and an
        // orbit large enough overflows it.
        crate::sim::mode::validate_satellite_spec(&spec)?;
        // Sensors / actuators only act through a control loop; say so instead
        // of accepting them into an orbit-only fleet unnoticed.
        for w in unhonored_config_warnings(std::slice::from_ref(&spec), SimMode::OrbitOnly, false) {
            eprintln!("Warning: {w}");
        }
        // SGP4/TEME is Earth-centered; reject a TLE/OMM orbit on a non-Earth sim.
        crate::sim::params::validate_element_set_body(
            self.params.body,
            std::slice::from_ref(&spec),
        )?;
        let third_bodies = default_third_bodies(&self.params.body)
            .map_err(|e| format!("central body {}: {e}", self.params.body.properties().name))?;
        let system = build_orbital_system(
            &self.params.body,
            self.params.central_gravity(),
            self.params.epoch,
            &sat_params(&spec),
            &third_bodies,
            self.params.build_atmosphere_model(),
        )
        .map_err(|e| format!("solar force models: {e}"))?;
        // Evaluate the initial state at the instant the satellite enters the
        // running sim (epoch + current_t), so a TLE/OMM is propagated to "now"
        // rather than to t = 0. The system above uses epoch (the t = 0 ref).
        let initial = spec.initial_state(
            self.params.mu,
            self.params.epoch.map(|e| e.add_si_seconds(self.current_t)),
        )?;
        // Read before the satellite moves into the group: the models it
        // carries are what the viewer keys its charts on, and this system is
        // the one that will be integrated.
        let perturbations: Vec<String> =
            system.model_names().into_iter().map(String::from).collect();
        self.group
            .push_orbit_satellite(spec.id.as_str(), initial.clone(), self.current_t, system);

        let sat_info = spec.info(&self.params.body, self.params.mu, perturbations);
        self.remember_satellite(sat_info.clone());
        let t = self.current_t;
        let sat_entity_path = spec.entity_path();

        self.metas.push(SatMeta {
            spec,
            next_save_t: self.current_t + self.params.output_interval,
        });
        // Keep `sat_streams` index-aligned with `metas` (dynamic adds cannot
        // declare streams, so the entry is empty).
        self.sat_streams.push(Vec::new());

        let body_radius = self.params.body.properties().radius;
        // Through the same snapshot every later sample goes through.
        let hs = self
            .group
            .snapshot(self.metas.len() - 1, self.current_t)
            .into_history_state(sat_entity_path, self.current_t, self.params.mu, body_radius);
        let state_msg = state_json(&hs);
        self.history.push(hs);

        let added_msg = serde_json::to_string(&WsMessage::SatelliteAdded {
            satellite: sat_info.clone(),
            t,
        })
        .expect("failed to serialize satellite_added");

        Ok(AddOutput {
            info: sat_info,
            t,
            broadcasts: vec![state_msg, added_msg],
        })
    }

    /// Build and install a new controlled satellite at runtime.
    ///
    /// Only available when the engine was started in controlled mode (the
    /// initial fleet had all satellites with `controller` config). Re-uses the
    /// shared `WasmPluginCache` held on the engine so dynamic adds do not pay
    /// the Cranelift compile cost again.
    #[cfg(feature = "plugin-wasm")]
    fn add_controlled_satellite(
        &mut self,
        satellite: SatelliteConfig,
    ) -> Result<AddOutput, String> {
        if satellite.attitude.is_none() {
            return Err("Cannot add orbit-only satellite to controlled simulation. \
                 The dynamically-added satellite must have an attitude config."
                .to_string());
        }
        if satellite.controller.is_none() {
            return Err(
                "Cannot add controller-less satellite to controlled simulation. \
                 The dynamically-added satellite must have a controller config."
                    .to_string(),
            );
        }
        // Field-level validation (thruster direction_body != 0 etc.) so
        // a dynamic add over WebSocket cannot reach ThrusterSpec::new() and
        // panic. Matches SimConfig::load's validation behaviour.
        satellite.validate()?;

        let wasm_cache = self.wasm_cache.as_mut().ok_or_else(|| {
            "WASM plugin cache not initialized; cannot add controlled satellite".to_string()
        })?;
        let plugin_backend = self.plugin_backend.ok_or_else(|| {
            "plugin backend not resolved; cannot add controlled satellite".to_string()
        })?;

        let sat_index = self.metas.len();
        let spec = satellite.to_satellite_spec(sat_index, self.params.body, self.params.mu)?;
        // SGP4/TEME is Earth-centered; reject a TLE/OMM orbit on a non-Earth sim.
        crate::sim::params::validate_element_set_body(
            self.params.body,
            std::slice::from_ref(&spec),
        )?;
        // Re-use the startup validation so we cannot crash
        // build_controlled_satellite → build_spacecraft_dynamics on
        // a singular inertia tensor or non-positive mass.
        validate_satellite_spec(&spec)?;
        // Evaluate the initial state at the instant the satellite enters the
        // running sim (epoch + current_t), so a TLE/OMM is propagated to "now".
        let initial_epoch = self.params.epoch.map(|e| e.add_si_seconds(self.current_t));
        let mut new_sat = {
            let mut ctx = crate::sim::controlled::ControlledBuildContext {
                params: &self.params,
                wasm_cache,
                plugin_backend,
            };
            crate::sim::controlled::build_controlled_satellite(
                &spec,
                initial_epoch,
                self.current_t,
                &mut ctx,
            )
            .map_err(|e| format!("build controlled satellite: {e}"))?
        };
        // `serve` routes no msg-io; see `ControlledSatellite`.
        new_sat.discards_messages = true;

        // Read before the satellite moves into the group.
        let perturbations: Vec<String> = new_sat
            .dynamics
            .model_names()
            .into_iter()
            .map(String::from)
            .collect();
        self.group.push_controlled_satellite(new_sat);

        let sat_info = spec.info(&self.params.body, self.params.mu, perturbations);
        self.remember_satellite(sat_info.clone());
        let t = self.current_t;
        let sat_entity_path = spec.entity_path();

        self.metas.push(SatMeta {
            spec,
            next_save_t: self.current_t + self.params.output_interval,
        });
        // Keep `sat_streams` index-aligned with `metas` (dynamic adds cannot
        // declare streams, so the entry is empty).
        self.sat_streams.push(Vec::new());

        let body_radius = self.params.body.properties().radius;
        // Through the same snapshot every later sample goes through.
        let hs = self
            .group
            .snapshot(self.metas.len() - 1, self.current_t)
            .into_history_state(sat_entity_path, self.current_t, self.params.mu, body_radius);
        let state_msg = state_json(&hs);
        self.history.push(hs);

        let added_msg = serde_json::to_string(&WsMessage::SatelliteAdded {
            satellite: sat_info.clone(),
            t,
        })
        .expect("failed to serialize satellite_added");

        Ok(AddOutput {
            info: sat_info,
            t,
            broadcasts: vec![state_msg, added_msg],
        })
    }

    /// Non-plugin-wasm stub: dynamic add into controlled mode is impossible
    /// without the WASM backend compiled in.
    #[cfg(not(feature = "plugin-wasm"))]
    fn add_controlled_satellite(
        &mut self,
        _satellite: SatelliteConfig,
    ) -> Result<AddOutput, String> {
        Err("Controlled simulation requires the `plugin-wasm` feature; \
             cannot add controlled satellite"
            .to_string())
    }
}

/// Build the Info WsMessage from SimParams.
///
/// Names the force models per satellite, which means building each satellite's
/// system — so a central body whose solar models cannot be built is reported
/// here too, rather than announced with an empty perturbation list.
fn build_info_message(params: &SimParams, pacing: Pacing) -> Result<WsMessage, String> {
    let third_bodies = default_third_bodies(&params.body)
        .map_err(|e| format!("central body {}: {e}", params.body.properties().name))?;
    let satellites_info: Vec<SatelliteInfo> = params
        .satellites
        .iter()
        .map(|s| {
            // Panel forces need an attitude, so they live only on a
            // `SpacecraftDynamics`. Reading the model names off an
            // `OrbitalSystem` would report the wrong set for such a satellite.
            let perturbations: Vec<String> = match &s.attitude_config {
                Some(att) => spacecraft_dynamics_for(s, att, params, &third_bodies)?
                    .model_names()
                    .into_iter()
                    .map(String::from)
                    .collect(),
                None => build_orbital_system(
                    &params.body,
                    params.central_gravity(),
                    params.epoch,
                    &sat_params(s),
                    &third_bodies,
                    params.build_atmosphere_model(),
                )
                .map_err(|e| format!("solar force models: {e}"))?
                .model_names()
                .into_iter()
                .map(String::from)
                .collect(),
            };
            Ok(s.info(&params.body, params.mu, perturbations))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(WsMessage::Info {
        mu: params.mu,
        dt: params.dt,
        output_interval: params.output_interval,
        stream_interval: params.stream_interval,
        central_body: serde_json::to_value(params.body)
            .unwrap()
            .as_str()
            .unwrap()
            .to_string(),
        central_body_radius: params.body.properties().radius,
        epoch_jd: params.epoch.map(|e| e.jd()),
        satellites: satellites_info,
        pacing: Some(pacing),
    })
}

/// Whether `s` cannot be used as one path segment of a stream endpoint URL
/// (`/stream/{sat}/{stream}`): empty or containing a path separator.
fn invalid_path_segment(s: &str) -> bool {
    s.is_empty() || s.contains('/')
}

/// The single sample period shared by all controllers, or an error when the
/// fleet mixes periods (the stream-io bridge steps every controller on the
/// same global tick, so mixed rates would over-step the slower ones).
///
/// Exact equality, not a tolerance. The first period becomes the interval the
/// bridge pumps on, and each controller now ticks on its own
/// `base + n · period`: with `[0.1, 0.1000000005]` the second controller's
/// first tick falls just past the 0.1 boundary, so it does not tick in that
/// interval and instead ticks on the next pump — after the bytes staged for
/// the later interval were already handed over. A tolerance that once only
/// smoothed over rounding now decides which interval a controller sees.
fn uniform_tick(periods: &[f64]) -> Result<f64, String> {
    let Some(&first) = periods.first() else {
        return Err("stream-io bridge requires at least one controller".to_string());
    };
    if periods.iter().any(|p| *p != first) {
        return Err(format!(
            "stream-io bridge requires one controller sample period, got {periods:?}; \
             the bridge pumps on a single interval, and a period that differs even \
             slightly ticks in a different interval than the bytes it should read"
        ));
    }
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::test_support::{
        Chatty, FailsFirstTick, NullStreamIo, StuckOnce, TICK, TM, controlled_engine,
        satellite_position_and_time,
    };
    use super::*;

    /// Build an engine from a TOML config snippet. The whole point of the
    /// engine/serve split (issue #99) is that this needs no tokio runtime,
    /// no broadcast channel, and no stream bridge.
    fn engine_from_toml(toml: &str) -> Result<EngineInit, String> {
        let config: crate::config::SimConfig = toml::from_str(toml).expect("valid test toml");
        let params = Arc::new(SimParams::from_config(&config).expect("valid test config"));
        let data_dir = std::env::temp_dir().join(format!(
            "orts-engine-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let body_radius = params.body.properties().radius;
        let history = HistoryBuffer::new(5000, data_dir, params.mu, body_radius);
        ServeEngine::build(params, history, Pacing::Accelerated)
    }

    /// The cache a simulation shares is built in the mode its params carry.
    ///
    /// This is the step that makes `--plugin-backend-async-mode` mean anything
    /// on a `serve`: the flag rides `PluginBackendOverrides` into `SimParams`,
    /// and the cache has to be created with it rather than with
    /// `WasmPluginCache::new()`, whose mode is always `Deterministic`.
    #[cfg(feature = "plugin-wasm-async")]
    #[test]
    fn the_plugin_cache_is_built_in_the_mode_the_params_carry() {
        use crate::cli::PluginAsyncModeChoice;
        use orts::plugin::wasm::AsyncMode;

        let config: crate::config::SimConfig = toml::from_str(ORBIT_ONLY).expect("valid test toml");
        for (choice, expected) in [
            (
                PluginAsyncModeChoice::Deterministic,
                AsyncMode::Deterministic,
            ),
            (PluginAsyncModeChoice::Throughput, AsyncMode::Throughput),
        ] {
            let mut params = SimParams::from_config(&config).expect("valid test config");
            params.plugin_backend_async_mode = choice;
            let cache = build_plugin_cache(&params).expect("a cache needs no plugin file");
            assert_eq!(
                cache.async_mode(),
                expected,
                "params asking for {choice:?} build a cache in {expected:?}"
            );
        }
    }

    /// A single, stable orbit-only satellite — the cheapest engine to build.
    const ORBIT_ONLY: &str = r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
"#;

    #[test]
    fn new_orbit_only_emits_info_and_initial_state() {
        let init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        // First broadcast is Info, then one initial State for the sole sat.
        assert!(init.initial_broadcasts[0].contains("\"type\":\"info\""));
        assert_eq!(init.initial_broadcasts.len(), 2);
        assert!(init.initial_broadcasts[1].contains("\"type\":\"state\""));
        assert!(!init.engine.has_streams());
        assert_eq!(init.engine.pacing(), Pacing::Accelerated);
        assert_eq!(init.engine.current_t(), 0.0);
        // No declared streams → empty layout entry for the one satellite.
        assert_eq!(init.stream_layout, vec![("sat-a".to_string(), vec![])]);
    }

    /// Output boundaries are exact multiples of the step, not an accumulated
    /// sum.
    ///
    /// `current_t + stream_step` drifts below `n * stream_step`: measured,
    /// six 0.1 s steps accumulate to 0.6 while `6 * 0.1` is
    /// 0.6000000000000001. A controller tick is scheduled on the exact
    /// multiple (`tick_base_t + n * sample_period`), so a boundary that lands
    /// below it leaves the tick outside the interval that should have run it,
    /// and it is taken a whole interval late.
    #[test]
    fn output_boundaries_are_exact_multiples_of_the_step() {
        let mut init = engine_from_toml(
            r#"
dt = 0.01
output_interval = 0.1
stream_interval = 0.1

[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
"#,
        )
        .expect("engine builds");
        let step = init.engine.effective_step();
        assert!((step - 0.1).abs() < 1e-12, "the step is the one configured");

        // Past the sixth boundary, where accumulation starts trailing.
        for n in 1..=12u32 {
            init.engine
                .step_chunk(1, &mut NullStreamIo)
                .expect("a stable orbit propagates");
            let expected = f64::from(n) * step;
            assert_eq!(
                init.engine.current_t(),
                expected,
                "boundary {n} must be n * step exactly, not an accumulated sum"
            );
        }
    }

    #[test]
    fn step_chunk_advances_time_and_produces_states() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let step = init.engine.effective_step();
        let out = init
            .engine
            .step_chunk(3, &mut NullStreamIo)
            .expect("stable orbit propagates");
        // current_t advances by exactly n * step.
        assert!((init.engine.current_t() - 3.0 * step).abs() < 1e-9);
        assert!(!out.states.is_empty(), "a live satellite emits states");
        // A stable 500 km orbit neither deorbits nor collides.
        assert!(
            out.broadcasts.is_empty(),
            "no terminations for a stable orbit"
        );
    }

    /// An orbit is integrated on past its period, the way `orts run` does.
    ///
    /// The engine used to put a satellite back on its epoch state at the first
    /// output boundary past each period whenever the central body had no J2.
    /// Neither half of that held: Mercury and Venus have no J2 but carry the
    /// Sun's third-body pull, which the reset discarded, and even a pure
    /// two-body orbit (around the Sun) was rewound by the part of an interval
    /// that ran past the period. On a circular orbit every chord between
    /// consecutive samples is the same length; a rewind shortens one.
    #[test]
    fn an_orbit_is_integrated_on_past_its_period() {
        // (body, altitude km, output interval s)
        for (body, altitude, interval) in [("venus", 400.0, 10.0), ("sun", 695_700.0, 90.0)] {
            let mut init = engine_from_toml(&format!(
                r#"
body = "{body}"
dt = {interval}
output_interval = {interval}
stream_interval = {interval}

[[satellites]]
id = "sat-a"
orbit = {{ type = "circular", altitude = {altitude} }}
"#
            ))
            .expect("engine builds");
            let period = init.engine.metas[0].spec.period;
            // A reset rewinds by how far the first output boundary past the
            // period lies past it, so the fixture keeps that well above zero.
            let rewind = (period / interval).ceil() * interval - period;
            assert!(
                rewind > 0.2 * interval,
                "{body}: the first boundary past the period is only {rewind} s past it"
            );

            let intervals = (period / interval).ceil() as usize + 3;
            let mut positions = Vec::new();
            for _ in 0..intervals {
                let out = init
                    .engine
                    .step_chunk(1, &mut NullStreamIo)
                    .expect("a stable orbit propagates");
                positions.extend(
                    out.states
                        .iter()
                        .map(|s| nalgebra::Vector3::from(s.position)),
                );
            }
            assert_eq!(
                positions.len(),
                intervals,
                "{body}: one sample per interval"
            );

            let chords: Vec<f64> = positions.windows(2).map(|w| (w[1] - w[0]).norm()).collect();
            for (k, chord) in chords.iter().enumerate() {
                let ratio = chord / chords[0];
                assert!(
                    (ratio - 1.0).abs() < 1e-3,
                    "{body}: the chord after sample {k} is {ratio} of the first \
                     (period {period} s, interval {interval} s)"
                );
            }
        }
    }

    /// Past its period, an orbit around Venus still carries what the Sun's
    /// third-body pull did to it over that period.
    ///
    /// Equal chords do not show this: a two-body orbit has them too. The
    /// reference is integrated here from the equation of motion, sharing only
    /// the Sun's position and the constants with the engine.
    #[test]
    fn an_orbit_keeps_the_suns_pull_past_its_period() {
        use nalgebra::Vector3;

        let step = 10.0;
        let mut init = engine_from_toml(&format!(
            r#"
body = "venus"
epoch = "2026-03-03T00:00:00Z"
dt = {step}
output_interval = {step}
stream_interval = {step}

[[satellites]]
id = "sat-a"
orbit = {{ type = "circular", altitude = 400 }}
"#
        ))
        .expect("engine builds");
        let params = Arc::clone(&init.engine.params);
        let epoch = params.epoch.expect("the config names an epoch");
        let start = init.engine.metas[0]
            .spec
            .initial_state(params.mu, params.epoch)
            .expect("a circular orbit has a state");
        let intervals = (init.engine.metas[0].spec.period / step).ceil() as usize + 1;

        let mut served = Vector3::zeros();
        for _ in 0..intervals {
            let out = init
                .engine
                .step_chunk(1, &mut NullStreamIo)
                .expect("a stable orbit propagates");
            served = Vector3::from(out.states[0].position);
        }

        // RK4 on r'' = -mu r/|r|^3 + mu_sun ((s - r)/|s - r|^3 - s/|s|^3).
        let reference = |mu_sun: f64| {
            let accel = |t: f64, r: Vector3<f64>| {
                let sun = arika::sun::sun_position_from_body(
                    arika::body::KnownBody::Venus,
                    &epoch.add_si_seconds(t).to_tdb(),
                )
                .expect("Venus has a Sun ephemeris")
                .into_inner();
                let to_sun = sun - r;
                -params.mu * r / r.norm().powi(3)
                    + mu_sun * (to_sun / to_sun.norm().powi(3) - sun / sun.norm().powi(3))
            };
            let (mut r, mut v) = (*start.position(), *start.velocity());
            for n in 0..intervals {
                let t = n as f64 * step;
                let (k1r, k1v) = (v, accel(t, r));
                let (k2r, k2v) = (
                    v + k1v * step / 2.0,
                    accel(t + step / 2.0, r + k1r * step / 2.0),
                );
                let (k3r, k3v) = (
                    v + k2v * step / 2.0,
                    accel(t + step / 2.0, r + k2r * step / 2.0),
                );
                let (k4r, k4v) = (v + k3v * step, accel(t + step, r + k3r * step));
                r += (k1r + 2.0 * k2r + 2.0 * k3r + k4r) * step / 6.0;
                v += (k1v + 2.0 * k2v + 2.0 * k3v + k4v) * step / 6.0;
            }
            r
        };
        let with_sun = reference(arika::sun::MU);
        let pull = (with_sun - reference(0.0)).norm();
        let error = (served - with_sun).norm();
        assert!(
            error < 0.05 * pull,
            "{error} km from the reference, which the Sun moved by {pull} km"
        );
    }

    #[test]
    fn low_orbit_terminates_and_fills_the_replay_ring() {
        // Below the Kármán line (Earth atmosphere_altitude = 100 km): the
        // event checker breaks on the first interval → an atmospheric-entry
        // termination, broadcast immediately and retained for replay.
        let mut init = engine_from_toml(
            r#"
[[satellites]]
id = "doomed"
orbit = { type = "circular", altitude = 50 }
"#,
        )
        .expect("engine builds");
        let out = init
            .engine
            .step_chunk(1, &mut NullStreamIo)
            .expect("a termination is not an error");
        assert_eq!(out.broadcasts.len(), 1, "exactly one termination event");
        assert!(out.broadcasts[0].contains("simulation_terminated"));
        // The event is retained for late-connecting clients (status replay).
        assert_eq!(init.engine.status_data().terminated_events.len(), 1);
    }

    #[test]
    fn a_controlled_satellite_below_the_line_is_broadcast_once_and_kept_for_replay() {
        use orts::plugin::{Command, PluginController, PluginError, TickInput};
        use orts::spacecraft::SpacecraftState;

        struct Idle;
        impl PluginController for Idle {
            fn name(&self) -> &str {
                "idle"
            }
            fn sample_period(&self) -> f64 {
                1.0
            }
            fn update(&mut self, _input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
                Ok(None)
            }
        }

        // The config gives the engine its metas and history; the group is then
        // replaced, which is what a controlled run has and what TOML alone
        // cannot build here (that needs a WASM plugin).
        let mut init = engine_from_toml(
            r#"
[[satellites]]
id = "doomed"
orbit = { type = "circular", altitude = 50 }
"#,
        )
        .expect("engine builds");

        let body = arika::body::KnownBody::Earth;
        let mu = body.properties().mu;
        let dynamics = orts::setup::build_spacecraft_dynamics(
            &body,
            orts::setup::CentralGravity::Zonal { mu: mu },
            None,
            &orts::setup::SatelliteParams {
                has_drag: false,
                ballistic_coeff: None,
                srp_area_to_mass: None,
                srp_cr: None,
                disturbances: orts::setup::DisturbanceTorques::default(),
                shape: None,
            },
            &[],
            nalgebra::Matrix3::identity() * 10.0,
            None,
        )
        .expect("Earth has a Sun ephemeris");
        // 50 km up: inside the atmosphere at t=0.
        let r = body.properties().radius + 50.0;
        let v = (mu / r).sqrt();
        let plant = SpacecraftState {
            orbit: orts::orbital::OrbitalState::new(
                nalgebra::Vector3::new(r, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v, 0.0),
            ),
            attitude: orts::attitude::AttitudeState {
                quaternion: nalgebra::Vector4::new(1.0, 0.0, 0.0, 0.0),
                angular_velocity: nalgebra::Vector3::zeros(),
            },
            mass: 500.0,
        };
        let state = dynamics.initial_augmented_state(plant);
        init.engine.group = SimGroup::Controlled(vec![ControlledSatellite::for_test(
            dynamics,
            state,
            Box::new(Idle),
            body,
        )]);

        let first = init
            .engine
            .step_chunk(1, &mut NullStreamIo)
            .expect("a termination is not an error");
        assert_eq!(
            first.broadcasts.len(),
            1,
            "the client hears about the termination once: {:?}",
            first.broadcasts
        );
        assert!(first.broadcasts[0].contains("simulation_terminated"));
        assert!(
            first.broadcasts[0].contains("doomed"),
            "the message carries the satellite's own id: {}",
            first.broadcasts[0]
        );
        assert_eq!(init.engine.status_data().terminated_events.len(), 1);

        // A second step must not repeat it: the satellite is terminated and
        // `advance_controlled` answers nothing new.
        let second = init
            .engine
            .step_chunk(1, &mut NullStreamIo)
            .expect("stepping a stopped fleet is not an error");
        assert!(
            second.broadcasts.is_empty(),
            "the termination was broadcast again: {:?}",
            second.broadcasts
        );
        assert_eq!(init.engine.status_data().terminated_events.len(), 1);
    }

    /// A satellite a client adds with an orbit whose derived period overflows
    /// is refused: that period reaches clients in `SatelliteInfo` (#492).
    #[test]
    fn add_refuses_an_orbit_whose_derived_period_overflows() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{ "id": "huge", "orbit": { "type": "circular", "altitude": 1e103 } }"#,
        )
        .expect("valid satellite config");
        let err = match init.engine.add_satellite(cfg) {
            Err(e) => e,
            Ok(_) => panic!("an infinite period must be refused"),
        };
        assert!(
            err.contains("huge") && err.contains("period"),
            "the message names the satellite and what is wrong: {err}"
        );
    }

    /// A chunk that fails partway hands back the terminations its finished
    /// intervals produced, so the clients that are connected hear about them.
    ///
    /// The fault is the real one: the inbound pump reports a staging overflow,
    /// which `step_chunk` turns into its error. Before this, that error threw
    /// away the broadcast of the satellite that had already stopped, and a
    /// permanent fault (a guest trap, a bad command) meant no later chunk
    /// would carry it either.
    #[test]
    fn a_failed_chunk_keeps_what_its_finished_intervals_produced() {
        use orts::plugin::{Command, PluginController, PluginError, TickInput};
        use orts::spacecraft::SpacecraftState;

        struct Idle;
        impl PluginController for Idle {
            fn name(&self) -> &str {
                "idle"
            }
            fn sample_period(&self) -> f64 {
                1.0
            }
            fn update(&mut self, _input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
                Ok(None)
            }
        }

        /// Reports a staging overflow from the second interval's pump on.
        struct OverflowsAfterTheFirstInterval {
            takes: usize,
        }
        impl StreamIo for OverflowsAfterTheFirstInterval {
            fn take_inbound(&mut self, _sat_idx: usize, _name: &str) -> (Vec<u8>, bool) {
                self.takes += 1;
                (Vec::new(), self.takes > 1)
            }
            fn push_outbound(
                &mut self,
                _sat_idx: usize,
                _name: &str,
                _bytes: Vec<u8>,
            ) -> OutboundPush {
                OutboundPush::NoPeer
            }
        }

        // The config gives the engine its metas and history; the group is then
        // replaced, which is what a controlled run has and what TOML alone
        // cannot build here (that needs a WASM plugin).
        let mut init = engine_from_toml(
            r#"
[[satellites]]
id = "doomed"
orbit = { type = "circular", altitude = 50 }

[[satellites]]
id = "healthy"
orbit = { type = "circular", altitude = 500 }
"#,
        )
        .expect("engine builds");

        let body = arika::body::KnownBody::Earth;
        let mu = body.properties().mu;
        // 50 km up is inside the atmosphere at t=0, so that satellite's first
        // interval ends it; 500 km keeps flying and keeps producing samples.
        let controlled = |altitude: f64| {
            let dynamics = orts::setup::build_spacecraft_dynamics(
                &body,
                orts::setup::CentralGravity::Zonal { mu },
                None,
                &orts::setup::SatelliteParams {
                    has_drag: false,
                    ballistic_coeff: None,
                    srp_area_to_mass: None,
                    srp_cr: None,
                    disturbances: orts::setup::DisturbanceTorques::default(),
                    shape: None,
                },
                &[],
                nalgebra::Matrix3::identity() * 10.0,
                None,
            )
            .expect("Earth has a Sun ephemeris");
            let r = body.properties().radius + altitude;
            let v = (mu / r).sqrt();
            let plant = SpacecraftState {
                orbit: orts::orbital::OrbitalState::new(
                    nalgebra::Vector3::new(r, 0.0, 0.0),
                    nalgebra::Vector3::new(0.0, v, 0.0),
                ),
                attitude: orts::attitude::AttitudeState {
                    quaternion: nalgebra::Vector4::new(1.0, 0.0, 0.0, 0.0),
                    angular_velocity: nalgebra::Vector3::zeros(),
                },
                mass: 500.0,
            };
            let state = dynamics.initial_augmented_state(plant);
            ControlledSatellite::for_test(dynamics, state, Box::new(Idle), body)
        };
        init.engine.group = SimGroup::Controlled(vec![controlled(50.0), controlled(500.0)]);
        // A declared stream is what the pumps walk, so this is what lets the
        // inbound pump be the thing that fails. One stream on one satellite
        // means one `take_inbound` per interval.
        init.engine.sat_streams = vec![vec!["tc".to_string()], Vec::new()];

        let mut streams = OverflowsAfterTheFirstInterval { takes: 0 };
        let failure = init
            .engine
            .step_chunk(2, &mut streams)
            .expect_err("the second interval's pump overflows");

        assert!(
            failure.error.contains("inbound staging overflow"),
            "the error is the pump's: {}",
            failure.error
        );
        assert_eq!(
            failure.partial.broadcasts.len(),
            1,
            "the termination of the first interval comes back with the error: {:?}",
            failure.partial.broadcasts
        );
        assert!(failure.partial.broadcasts[0].contains("simulation_terminated"));
        assert!(
            failure.partial.broadcasts[0].contains("doomed"),
            "and it names the satellite: {}",
            failure.partial.broadcasts[0]
        );
        assert!(
            failure
                .partial
                .states
                .iter()
                .any(|st| st.entity_path.to_string().contains("healthy")),
            "and so do the samples the surviving satellite produced in it: {:?}",
            failure.partial.states.len()
        );
        assert_eq!(
            init.engine.status_data().terminated_events.len(),
            1,
            "the replay list holds it exactly once"
        );

        // The engine does not step after a fault (#538); the chunk it refuses
        // must not repeat the termination either.
        let refused = init
            .engine
            .step_chunk(1, &mut NullStreamIo)
            .expect_err("a halted engine does not step");
        assert!(
            refused.partial.broadcasts.is_empty(),
            "the termination went out twice: {:?}",
            refused.partial.broadcasts
        );
        assert_eq!(init.engine.status_data().terminated_events.len(), 1);
    }

    /// A termination the failing interval itself confirmed is reported too.
    ///
    /// `step_controlled_to` stops a satellite and leaves it in
    /// `pending_terminations`; the interval turns those into messages after
    /// every satellite has been stepped, so a failure in between — here the
    /// outbound pump meeting a stuck peer — used to leave the entry in the
    /// queue, out of reach of both the connected clients and the replay list.
    #[test]
    fn a_termination_confirmed_before_the_failure_is_reported() {
        use orts::plugin::{Command, PluginController, PluginError, TickInput};
        use orts::spacecraft::SpacecraftState;

        /// Writes a byte every tick, so the outbound pump has something to push.
        struct Chatty;
        impl PluginController for Chatty {
            fn name(&self) -> &str {
                "chatty"
            }
            fn sample_period(&self) -> f64 {
                1.0
            }
            fn update(&mut self, _input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
                Ok(None)
            }
            fn stream_take(&mut self, _stream: &str) -> Vec<u8> {
                vec![0x42]
            }
        }

        /// The peer a `--stream-stdio` client would be: connected and stuck.
        struct StuckPeer;
        impl StreamIo for StuckPeer {
            fn take_inbound(&mut self, _sat_idx: usize, _name: &str) -> (Vec<u8>, bool) {
                (Vec::new(), false)
            }
            fn push_outbound(
                &mut self,
                _sat_idx: usize,
                _name: &str,
                _bytes: Vec<u8>,
            ) -> OutboundPush {
                OutboundPush::Stuck
            }
        }

        let mut init = engine_from_toml(
            r#"
[[satellites]]
id = "doomed"
orbit = { type = "circular", altitude = 50 }
"#,
        )
        .expect("engine builds");

        let body = arika::body::KnownBody::Earth;
        let mu = body.properties().mu;
        let dynamics = orts::setup::build_spacecraft_dynamics(
            &body,
            orts::setup::CentralGravity::Zonal { mu },
            None,
            &orts::setup::SatelliteParams {
                has_drag: false,
                ballistic_coeff: None,
                srp_area_to_mass: None,
                srp_cr: None,
                disturbances: orts::setup::DisturbanceTorques::default(),
                shape: None,
            },
            &[],
            nalgebra::Matrix3::identity() * 10.0,
            None,
        )
        .expect("Earth has a Sun ephemeris");
        // 50 km up: inside the atmosphere at t=0, so this interval stops it.
        let r = body.properties().radius + 50.0;
        let v = (mu / r).sqrt();
        let plant = SpacecraftState {
            orbit: orts::orbital::OrbitalState::new(
                nalgebra::Vector3::new(r, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v, 0.0),
            ),
            attitude: orts::attitude::AttitudeState {
                quaternion: nalgebra::Vector4::new(1.0, 0.0, 0.0, 0.0),
                angular_velocity: nalgebra::Vector3::zeros(),
            },
            mass: 500.0,
        };
        let state = dynamics.initial_augmented_state(plant);
        init.engine.group = SimGroup::Controlled(vec![ControlledSatellite::for_test(
            dynamics,
            state,
            Box::new(Chatty),
            body,
        )]);
        init.engine.sat_streams = vec![vec!["tm".to_string()]];

        let failure = init
            .engine
            .step_chunk(1, &mut StuckPeer)
            .expect_err("the outbound pump meets a stuck peer");

        assert!(
            failure.error.contains("not draining"),
            "the error is the peer's: {}",
            failure.error
        );
        assert_eq!(
            failure.partial.broadcasts.len(),
            1,
            "the termination this interval confirmed is reported: {:?}",
            failure.partial.broadcasts
        );
        assert!(failure.partial.broadcasts[0].contains("simulation_terminated"));
        assert_eq!(
            init.engine.status_data().terminated_events.len(),
            1,
            "and a client that connects later reads it once"
        );
    }

    #[test]
    fn add_orbit_satellite_succeeds_and_broadcasts() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{ "id": "sat-b", "orbit": { "type": "circular", "altitude": 700 } }"#,
        )
        .expect("valid satellite config");
        let added = init.engine.add_satellite(cfg).expect("orbit-only add ok");
        assert_eq!(added.t, 0.0);
        assert!(added.info.id.contains("sat-b"));
        // A State message plus a satellite_added announcement.
        assert_eq!(added.broadcasts.len(), 2);
        assert!(
            added
                .broadcasts
                .iter()
                .any(|m| m.contains("satellite_added"))
        );

        // That first state carries the same acceleration breakdown every later
        // sample does. It is built outside `snapshot`, so it is the sample that
        // would go out empty.
        let first: serde_json::Value =
            serde_json::from_str(&added.broadcasts[0]).expect("the first broadcast is JSON");
        assert_eq!(first["type"], "state");
        assert!(
            first["accelerations"]["gravity"].is_number(),
            "the add-time state should report its accelerations: {first}"
        );

        // The announcement names the models this satellite carries. The viewer
        // keys its charts on this list, so an empty one hides every chart the
        // added satellite would have brought.
        let announced: serde_json::Value = serde_json::from_str(
            added
                .broadcasts
                .iter()
                .find(|m| m.contains("satellite_added"))
                .expect("a satellite_added broadcast"),
        )
        .expect("the announcement is JSON");
        let models: Vec<&str> = announced["satellite"]["perturbations"]
            .as_array()
            .expect("perturbations is an array")
            .iter()
            .map(|m| m.as_str().expect("a model name"))
            .collect();
        // Measured: an orbit-only satellite around Earth carries these three.
        assert!(
            models.contains(&"zonal_gravity"),
            "the added satellite should report its models: {models:?}"
        );
        assert!(
            models.contains(&"third_body_sun") && models.contains(&"third_body_moon"),
            "including the third bodies the system was built with: {models:?}"
        );
    }

    /// A client that connects after the add is sent the retained Info and
    /// never sees the announcement, so the added satellite has to be in it.
    #[test]
    fn a_satellite_added_at_runtime_is_in_the_retained_info() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{ "id": "sat-b", "orbit": { "type": "circular", "altitude": 700 } }"#,
        )
        .expect("valid satellite config");
        init.engine.add_satellite(cfg).expect("orbit-only add ok");

        let info: serde_json::Value = serde_json::from_str(&init.engine.status_data().info_json)
            .expect("the retained info is JSON");
        let ids: Vec<&str> = info["satellites"]
            .as_array()
            .expect("satellites is an array")
            .iter()
            .map(|s| s["id"].as_str().expect("an id"))
            .collect();
        assert!(
            ids.iter().any(|id| id.contains("sat-b")),
            "the added satellite should be in the retained info: {ids:?}"
        );

        let added = info["satellites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"].as_str().unwrap().contains("sat-b"))
            .unwrap();
        assert!(
            !added["perturbations"].as_array().unwrap().is_empty(),
            "and with the models it carries: {added}"
        );
    }

    /// A satellite added at runtime is integrated on past its own period too.
    ///
    /// It starts from its orbit's state at the time it is added, so a reset
    /// would have put it back on that state at the first output boundary past
    /// `added_t + period` — on Venus, whose runs carry the Sun's third-body
    /// pull, and with the rewind that boundary leaves.
    #[test]
    fn an_added_satellite_is_integrated_on_past_its_own_period() {
        let interval = 10.0;
        let mut init = engine_from_toml(&format!(
            r#"
body = "venus"
dt = {interval}
output_interval = {interval}
stream_interval = {interval}

[[satellites]]
id = "sat-a"
orbit = {{ type = "circular", altitude = 400 }}
"#
        ))
        .expect("engine builds");
        // Add it at a time other than 0, as a client would.
        for _ in 0..37 {
            init.engine
                .step_chunk(1, &mut NullStreamIo)
                .expect("a stable orbit propagates");
        }
        let added_t = init.engine.current_t();

        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{ "id": "sat-b", "orbit": { "type": "circular", "altitude": 800 } }"#,
        )
        .expect("valid satellite config");
        init.engine.add_satellite(cfg).expect("orbit-only add ok");
        let added = init
            .engine
            .metas
            .last()
            .expect("the added satellite is in metas");
        let (added_path, period) = (added.spec.entity_path(), added.spec.period);
        let rewind = ((added_t + period) / interval).ceil() * interval - (added_t + period);
        assert!(
            rewind > 0.2 * interval,
            "the first boundary past the added satellite's period is only {rewind} s past it"
        );

        let intervals = (period / interval).ceil() as usize + 3;
        let mut positions = Vec::new();
        for _ in 0..intervals {
            let out = init
                .engine
                .step_chunk(1, &mut NullStreamIo)
                .expect("a stable orbit propagates");
            positions.extend(
                out.states
                    .iter()
                    .filter(|s| s.entity_path == added_path)
                    .map(|s| nalgebra::Vector3::from(s.position)),
            );
        }
        assert_eq!(positions.len(), intervals, "one sample per interval");

        let chords: Vec<f64> = positions.windows(2).map(|w| (w[1] - w[0]).norm()).collect();
        for (k, chord) in chords.iter().enumerate() {
            let ratio = chord / chords[0];
            assert!(
                (ratio - 1.0).abs() < 1e-3,
                "the chord after sample {k} is {ratio} of the first \
                 (added at {added_t} s, period {period} s)"
            );
        }
    }

    #[test]
    fn add_attitude_satellite_to_orbit_only_is_rejected() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{
                "id": "att",
                "orbit": { "type": "circular", "altitude": 700 },
                "attitude": { "inertia_diag": [10, 10, 10], "mass": 50 }
            }"#,
        )
        .expect("valid satellite config");
        let err = init.engine.add_satellite(cfg).err().unwrap();
        assert!(err.contains("orbit-only simulation"), "got: {err}");
    }

    /// A controller on a satellite added to an orbit-only sim would never be
    /// stepped (the mode is fixed at construction), so the add is rejected
    /// rather than silently dropping the controller.
    #[test]
    fn add_controlled_satellite_to_orbit_only_is_rejected() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{
                "id": "ctrl",
                "orbit": { "type": "circular", "altitude": 700 },
                "controller": { "type": "wasm", "path": "ctrl.wasm" }
            }"#,
        )
        .expect("valid satellite config");
        let err = init.engine.add_satellite(cfg).err().unwrap();
        assert!(err.contains("orbit-only simulation"), "got: {err}");
        assert!(err.contains("control loop"), "got: {err}");
    }

    #[test]
    fn add_satellite_with_streams_is_rejected() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{
                "id": "streamed",
                "orbit": { "type": "circular", "altitude": 700 },
                "streams": ["comlink"]
            }"#,
        )
        .expect("valid satellite config");
        let err = init.engine.add_satellite(cfg).err().unwrap();
        assert!(err.contains("stream-io streams"), "got: {err}");
    }

    #[test]
    fn mixed_attitude_config_is_rejected_at_construction() {
        let err = engine_from_toml(
            r#"
[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [10, 10, 10], mass = 50 }

[[satellites]]
id = "b"
orbit = { type = "circular", altitude = 600 }
"#,
        )
        .err()
        .unwrap();
        assert!(err.contains("Mixed attitude config"), "got: {err}");
    }

    /// The group the engine builds must be the mode `select_sim_mode` names —
    /// the same function `orts run` dispatches on. Without this, `serve` can
    /// drift back to its own inline condition and the two entry points can
    /// silently disagree about whether a config has attitude dynamics.
    #[test]
    fn serve_group_matches_shared_mode_selection() {
        const ATTITUDE: &str = r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [10, 20, 30], mass = 50 }
"#;
        for toml in [ORBIT_ONLY, ATTITUDE] {
            let config: crate::config::SimConfig = toml::from_str(toml).expect("valid test toml");
            let params = SimParams::from_config(&config).expect("valid test config");
            let mode = select_sim_mode(&params.satellites).expect("valid fleet");
            let init = engine_from_toml(toml).expect("engine builds");
            let group_mode = match init.engine.group {
                SimGroup::OrbitOnly(_) => SimMode::OrbitOnly,
                SimGroup::Spacecraft(_) => SimMode::Spacecraft,
                SimGroup::Controlled(_) => SimMode::Controlled,
            };
            assert_eq!(group_mode, mode, "config:{toml}");
        }
    }

    /// Model names on the dynamics a serve-built attitude satellite propagates
    /// with. Reaches through the group rather than rebuilding, so it sees what
    /// the integrator will actually evaluate.
    fn serve_model_names(toml: &str) -> Vec<String> {
        let init = engine_from_toml(toml).expect("engine builds");
        let SimGroup::Spacecraft(group) = &init.engine.group else {
            panic!("expected an attitude fleet");
        };
        let (_, dynamics) = group
            .satellites_with_dynamics()
            .next()
            .expect("one satellite");
        dynamics
            .model_names()
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// A satellite with attitude dynamics gets the gravity-gradient torque.
    ///
    /// This is what makes the disturbance actually reach `dω/dt`; asserting it
    /// on the group is what keeps the registration honest wherever it lives.
    #[test]
    fn serve_installs_the_gravity_gradient_torque() {
        const ATTITUDE: &str = r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [10, 20, 30], mass = 50 }
"#;
        let names = serve_model_names(ATTITUDE);
        let count = names.iter().filter(|n| *n == "gravity_gradient").count();
        assert_eq!(
            count, 1,
            "the torque should be installed exactly once, got {names:?}"
        );
    }

    const PANEL_TOML: &str = r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [10, 20, 30], mass = 50 }

[[satellites.panels]]
area = 4.0
normal = [1.0, 0.0, 0.0]
cd = 2.2
specular = 0.2
diffuse = 0.1
cp_offset = [0.0, 1.5, 0.0]
"#;

    /// A `back` table in config has to reach the dynamics, not just the spec.
    ///
    /// The config tests stop at `SpacecraftShape`; this one takes both configs
    /// through to the models the integrator evaluates and puts the Sun behind
    /// the written face. Without `back` the plate is dark there and SRP is
    /// exactly zero; with it, the far face is lit. That is the user-facing
    /// claim, and nothing else in the suite makes it.
    ///
    /// The attitude is derived from the Sun's actual position at the config's
    /// epoch, which is "now" when the config does not name one — assuming a
    /// fixed direction would make this pass or fail depending on the date.
    #[test]
    fn a_back_table_lights_the_plate_from_behind() {
        let srp_magnitude = |toml: &str| -> f64 {
            let init = engine_from_toml(toml).expect("engine builds");
            let SimGroup::Spacecraft(group) = &init.engine.group else {
                panic!("expected an attitude fleet");
            };
            let (_, dynamics) = group
                .satellites_with_dynamics()
                .next()
                .expect("one satellite");
            // Put the spacecraft sunward of Earth and its panel normal away
            // from the Sun, so the written face is the dark one.
            // Where the Sun is depends on the epoch, and the epoch depends on
            // when the test runs, so the geometry is built from the Sun rather
            // than assumed: the attitude turns the written face away from it.
            let epoch = init.engine.params.epoch.expect("panel SRP needs an epoch");
            let sun_pos = arika::sun::sun_position_eci(&epoch.to_tdb()).into_inner();
            // Sunward of Earth, so the cylindrical shadow never applies.
            let sat_pos = sun_pos.normalize() * 7000.0;
            let s_hat = (sun_pos - sat_pos).normalize();

            let body_x = nalgebra::Vector3::x();
            let attitude = nalgebra::UnitQuaternion::rotation_between(&body_x, &(-s_hat))
                .unwrap_or_else(|| {
                    nalgebra::UnitQuaternion::from_axis_angle(
                        &nalgebra::Vector3::y_axis(),
                        std::f64::consts::PI,
                    )
                });
            // The premise, checked rather than trusted: in the body frame the
            // Sun sits opposite the panel normal, whatever the epoch is.
            let s_body = attitude.inverse_transform_vector(&s_hat);
            assert!(
                s_body.dot(&body_x) < -0.999,
                "the written face has to be the dark one: s_body·x = {}",
                s_body.dot(&body_x)
            );

            let probe = orts::SpacecraftState {
                orbit: orts::orbital::OrbitalState::new(
                    sat_pos,
                    nalgebra::Vector3::new(0.0, 7.5, 0.0),
                ),
                attitude: orts::attitude::AttitudeState {
                    quaternion: nalgebra::Vector4::new(
                        attitude.w, attitude.i, attitude.j, attitude.k,
                    ),
                    ..orts::attitude::AttitudeState::identity()
                },
                mass: 50.0,
            };

            dynamics
                .model_breakdown(0.0, &dynamics.initial_augmented_state(probe))
                .into_iter()
                .find(|(name, _)| *name == "panel_srp")
                .map(|(_, loads)| loads.acceleration_inertial.magnitude())
                .expect("panel_srp is installed")
        };

        // The panel normal is +x in both configs; the Sun ends up on -x of it.
        let one_face = srp_magnitude(PANEL_TOML);
        let two_faces = srp_magnitude(&format!(
            "{PANEL_TOML}back = {{ specular = 0.05, diffuse = 0.4 }}\n"
        ));

        assert_eq!(
            one_face, 0.0,
            "one written face, lit from behind, feels nothing"
        );
        assert!(
            two_faces > 0.0,
            "the back face has to feel it: got {two_faces:e}"
        );
    }

    /// Panels written in config have to reach the dynamics the integrator
    /// evaluates, replacing the isotropic models rather than joining them.
    #[test]
    fn serve_installs_the_panel_models_from_config() {
        let names = serve_model_names(PANEL_TOML);
        assert!(names.iter().any(|n| n == "panel_srp"), "got {names:?}");
        assert!(names.iter().any(|n| n == "panel_drag"), "got {names:?}");
        assert!(!names.iter().any(|n| n == "srp"), "got {names:?}");
        assert!(!names.iter().any(|n| n == "drag"), "got {names:?}");
    }

    /// An off-centre panel has to actually turn the spacecraft. Angular
    /// momentum is the integral of the torque, so it moving away from its
    /// initial value is the disturbance taking effect.
    #[test]
    fn a_panel_offset_from_the_com_changes_the_angular_momentum() {
        use orts::spacecraft::SpacecraftState;
        use utsuroi::DynamicalSystem;

        let init = engine_from_toml(PANEL_TOML).expect("engine builds");
        let SimGroup::Spacecraft(group) = &init.engine.group else {
            panic!("expected an attitude fleet");
        };
        let (entry, dynamics) = group
            .satellites_with_dynamics()
            .next()
            .expect("one satellite");

        let inertia = nalgebra::Matrix3::from_diagonal(&nalgebra::Vector3::new(10.0, 20.0, 30.0));
        let momentum = |s: &SpacecraftState| (inertia * s.attitude.angular_velocity).norm();

        let start = entry.state.plant.clone();
        assert_eq!(momentum(&start), 0.0, "starts at rest");

        // A few orbits at a coarse step: enough for the torque to integrate up.
        let mut state = entry.state.clone();
        let mut t = 0.0;
        for _ in 0..600 {
            let dy = dynamics.derivatives(t, &state);
            state = utsuroi::OdeState::axpy(&state, 30.0, &dy);
            t += 30.0;
        }
        let after = momentum(&state.plant);
        assert!(
            after > 1e-9,
            "an off-centre panel should spin the spacecraft up, |L| = {after:e}"
        );
    }

    /// The wire reports a panel force under the name of the force, because the
    /// viewer's columns and its perturbation total are keyed on those names.
    #[test]
    fn panel_accelerations_report_as_drag_and_srp() {
        let init = engine_from_toml(PANEL_TOML).expect("engine builds");
        let SimGroup::Spacecraft(group) = &init.engine.group else {
            panic!("expected an attitude fleet");
        };
        let (entry, dynamics) = group
            .satellites_with_dynamics()
            .next()
            .expect("one satellite");
        let accels = spacecraft_loads(dynamics, 0.0, &entry.state).accelerations;

        assert!(accels.contains_key("srp"), "keys: {:?}", accels.keys());
        assert!(accels.contains_key("drag"), "keys: {:?}", accels.keys());
        assert!(
            !accels.contains_key("panel_srp") && !accels.contains_key("panel_drag"),
            "the model names should not reach the wire: {:?}",
            accels.keys()
        );
    }

    /// The snapshot every live message and history point is built from carries
    /// a torque per model, keyed by the model's own name rather than by the
    /// force channel the accelerations use.
    ///
    /// Both go through `snapshot`, so this is what decides whether the viewer
    /// can see an attitude disturbance at all.
    #[test]
    fn a_snapshot_carries_each_models_load() {
        // `diag(10, 40, 45)` turned 45 degrees about y in a 400 km orbit, the
        // arrangement `run`'s own test derives `|tau_y| = 6.7e-5 N.m` for. The
        // panel fixture starts aligned with the orbital frame, where the
        // gravity-gradient torque vanishes, and carries no epoch, where the
        // panel models report nothing.
        const TILTED: &str = r#"
epoch = "2026-03-03T00:00:00Z"

[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 400 }

[satellites.attitude]
inertia_diag = [10.0, 40.0, 45.0]
mass = 500
initial_quaternion = [0.9238795325112867, 0.0, 0.3826834323650898, 0.0]

[[satellites.panels]]
area = 2.0
normal = [1.0, 0.0, 0.0]
cd = 2.2
cp_offset = [0.0, 0.0, 1.5]

# Turned into the motion, which starts along the axis the body is tilted about.
[[satellites.panels]]
area = 2.0
normal = [0.0, 1.0, 0.0]
cd = 2.2
cp_offset = [0.0, 0.0, 1.5]
"#;
        let init = engine_from_toml(TILTED).expect("engine builds");
        let snap = init.engine.group.snapshot(0, 0.0);

        let models: Vec<&str> = snap
            .loads
            .per_model
            .iter()
            .map(|t| t.model.as_str())
            .collect();
        for model in ["gravity_gradient", "panel_srp", "panel_drag"] {
            assert!(
                models.contains(&model),
                "{model} should report its torque: {models:?}"
            );
        }
        assert!(
            snap.loads
                .per_model
                .iter()
                .any(|t| t.torque_body_nm.iter().any(|c| *c != 0.0)),
            "an off-centre panel fleet should produce some torque: {:?}",
            snap.loads.per_model
        );
        // The panels the loads count are the ones a client is told of.
        let WsMessage::Info { satellites, .. } =
            build_info_message(&init.engine.params, Pacing::default()).expect("info")
        else {
            panic!("expected an info message");
        };
        let info = &satellites[0];
        assert_eq!(info.panels.len(), 2);
        assert_eq!(info.panels[1].normal, [0.0, 1.0, 0.0]);
        assert_eq!(info.panels[1].center_m, [0.0, 0.0, 1.5]);
        assert_eq!(info.panels[1].area_m2, 2.0);
        assert_eq!(info.panels[1].corners_m, None, "given by its area alone");

        // Only the panel turned into the motion has drag on it. It acts at that
        // panel, and is the whole of what the model reports.
        let drag = snap
            .loads
            .per_model
            .iter()
            .find(|l| l.model == "panel_drag")
            .expect("checked above");
        assert_eq!(drag.force, "drag");
        let [panel] = drag.panels.as_slice() else {
            panic!("one panel has drag on it: {drag:?}");
        };
        assert_eq!(panel.panel, 1);
        assert_eq!(panel.point_body_m, [0.0, 0.0, 1.5]);
        assert!(
            panel.force_body_n[1] < 0.0,
            "drag opposes the motion: {drag:?}"
        );
        let mass_times_accel = 500.0 * snap.loads.accelerations["drag"] * 1e3;
        let norm = |v: [f64; 3]| nalgebra::Vector3::from(v).magnitude();
        assert!((norm(panel.force_body_n) / mass_times_accel - 1.0).abs() < 1e-12);
        for (part, whole) in panel.force_body_n.iter().zip(drag.force_body_n) {
            assert!((part - whole).abs() < 1e-12 * mass_times_accel, "{drag:?}");
        }
        // The accelerations keep their force-channel names beside it.
        assert!(snap.loads.accelerations.contains_key("srp"));
    }

    /// A controlled satellite reports both breakdowns, and where its joints are.
    ///
    /// The controlled arm of `snapshot` is its own code path, and it reported
    /// an empty acceleration map before this: the spacecraft arm's test says
    /// nothing about it. Built here rather than through a config, because a
    /// controlled satellite needs a plugin guest that a unit test cannot build.
    #[test]
    fn a_controlled_satellite_reports_both_breakdowns_and_its_mechanisms() {
        use crate::sim::controlled::ControlledSatellite;
        use crate::sim::joint_devices::{JointDevices, WiredMechanism};
        use orts::plugin::{Command, PluginController, PluginError, TickInput};
        use orts::spacecraft::{OneShotFault, OneShotRamp, OneShotRampSpec, SpacecraftState};

        struct Idle;
        impl PluginController for Idle {
            fn name(&self) -> &str {
                "idle"
            }
            fn sample_period(&self) -> f64 {
                1.0
            }
            fn update(&mut self, _input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
                Ok(None)
            }
        }

        let body = arika::body::KnownBody::Earth;
        let mu = body.properties().mu;
        let inertia = nalgebra::Matrix3::from_diagonal(&nalgebra::Vector3::new(10.0, 40.0, 45.0));
        let dynamics = orts::setup::build_spacecraft_dynamics(
            &body,
            orts::setup::CentralGravity::Zonal { mu: mu },
            None,
            &orts::setup::SatelliteParams {
                has_drag: false,
                ballistic_coeff: None,
                srp_area_to_mass: None,
                srp_cr: None,
                disturbances: orts::setup::DisturbanceTorques::default(),
                shape: None,
            },
            &[],
            inertia,
            None,
        )
        .expect("Earth has a Sun ephemeris");

        let r = body.properties().radius + 400.0;
        let v = (mu / r).sqrt();
        // Turned 45 degrees about y, where the gravity-gradient torque is
        // largest for this inertia; aligned with the orbital frame it vanishes.
        let plant = SpacecraftState {
            orbit: orts::orbital::OrbitalState::new(
                nalgebra::Vector3::new(r, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v, 0.0),
            ),
            attitude: orts::attitude::AttitudeState {
                quaternion: nalgebra::Vector4::new(
                    0.9238795325112867,
                    0.0,
                    0.3826834323650898,
                    0.0,
                ),
                angular_velocity: nalgebra::Vector3::zeros(),
            },
            mass: 500.0,
        };
        let state = dynamics.initial_augmented_state(plant);
        let mut sat = ControlledSatellite::for_test(dynamics, state, Box::new(Idle), body);
        // Turning for 2 s, at 0.25 rad/s, and stuck 1 s from now.
        let mut ramp = OneShotRamp::new(OneShotRampSpec {
            from_rad: 0.0,
            to_rad: 2.0,
            duration_s: 8.0,
            fault: Some(OneShotFault::StuckAtRad(0.75)),
        })
        .unwrap();
        ramp.trigger(-2.0);
        let latch = WiredMechanism {
            name: "latch".into(),
            trigger_output: "release".into(),
            joint: "hinge".into(),
            ramp,
        };
        sat.joint_devices = JointDevices::new(vec![latch], vec![]).unwrap();
        let group = SimGroup::Controlled(vec![sat]);
        for (t, rotation_rad, faulted) in [(0.0, 0.5, false), (2.0, 0.75, true)] {
            let sample = group.snapshot(0, t).into_history_state(
                EntityPath::parse("/world/sat/a"),
                t,
                mu,
                body.properties().radius,
            );
            assert_eq!(
                sample.joints,
                [JointState {
                    name: "hinge".into(),
                    rotation_rad,
                }]
            );
            assert_eq!(
                sample.mechanisms,
                [MechanismState {
                    name: "latch".into(),
                    faulted,
                }]
            );
        }
        // Through `SimGroup::Controlled`'s own snapshot arm, which is the one
        // that used to report an empty pair for every controlled satellite.
        let loads = group.snapshot(0, 0.0).loads;

        assert!(
            loads.accelerations.contains_key("gravity"),
            "a controlled satellite reports its accelerations: {:?}",
            loads.accelerations.keys()
        );
        let gg = loads
            .per_model
            .iter()
            .find(|t| t.model == "gravity_gradient")
            .expect("the gravity-gradient torque is reported");
        assert!(
            gg.torque_body_nm[1].abs() > 1e-9,
            "the torque should be the measured one, got {:?}",
            gg.torque_body_nm
        );
    }

    /// Turning the torque off in config has to reach the dynamics the
    /// integrator evaluates, not just the parsed config.
    #[test]
    fn serve_honors_a_disabled_gravity_gradient() {
        const DISABLED: &str = r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [10, 20, 30], mass = 50 }
disturbances = { gravity_gradient = false }
"#;
        let names = serve_model_names(DISABLED);
        assert!(
            !names.iter().any(|n| n == "gravity_gradient"),
            "gravity_gradient = false should keep the torque off the dynamics, got {names:?}"
        );
    }

    /// `serve --config` reaches `build` without passing through
    /// `validate_sim_config`, so the attitude check has to live here too — the
    /// runtime `add_satellite` path already applied it, which left a config
    /// that starts the server held to a weaker standard than one added later.
    #[test]
    fn unintegrable_attitude_is_rejected_at_construction() {
        let err = engine_from_toml(
            r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [nan, 20, 30], mass = 50 }
"#,
        )
        .err()
        .expect("a non-finite inertia component should be rejected");
        assert!(err.contains("non-finite"), "got: {err}");
    }

    #[test]
    fn streams_without_controller_are_rejected_at_construction() {
        let err = engine_from_toml(
            r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
streams = ["comlink"]
"#,
        )
        .err()
        .unwrap();
        assert!(
            err.contains("streams require a plugin-controlled simulation"),
            "got: {err}"
        );
    }

    #[test]
    fn invalid_path_segment_rejects_empty_and_slash() {
        assert!(invalid_path_segment(""));
        assert!(invalid_path_segment("a/b"));
        assert!(!invalid_path_segment("comlink"));
        assert!(!invalid_path_segment("uart-0"));
    }

    #[test]
    fn uniform_tick_accepts_a_single_shared_period() {
        assert_eq!(uniform_tick(&[1.0]), Ok(1.0));
        assert_eq!(uniform_tick(&[0.5, 0.5, 0.5]), Ok(0.5));
    }

    #[test]
    fn uniform_tick_rejects_mixed_periods() {
        // A 1.0 s controller stepped on a 0.1 s global tick would update
        // 10x too often — must be rejected, not silently mis-simulated.
        assert!(uniform_tick(&[0.1, 1.0]).is_err());
        // And a period that differs only slightly: the bridge pumps on the
        // first one, so the second controller's ticks fall in a different
        // interval than the bytes staged for them.
        assert!(
            uniform_tick(&[0.1, 0.100_000_000_5]).is_err(),
            "a near-equal period still reads the wrong interval"
        );
    }

    #[test]
    fn uniform_tick_rejects_empty_fleet() {
        assert!(uniform_tick(&[]).is_err());
    }

    #[test]
    fn terminated_events_ring_buffer_caps_at_limit() {
        let mut events: VecDeque<String> = VecDeque::new();
        for i in 0..(TERMINATED_EVENTS_CAP + 250) {
            push_terminated_capped(&mut events, format!("event-{i}"));
        }
        assert_eq!(
            events.len(),
            TERMINATED_EVENTS_CAP,
            "ring buffer must stay at cap after overflow"
        );
        // Oldest entries must be dropped first, newest preserved.
        let first = events.front().unwrap();
        let last = events.back().unwrap();
        assert_eq!(first, &format!("event-{}", 250));
        assert_eq!(last, &format!("event-{}", TERMINATED_EVENTS_CAP + 249));
    }

    #[test]
    fn terminated_events_below_cap_keeps_all() {
        let mut events: VecDeque<String> = VecDeque::new();
        for i in 0..10 {
            push_terminated_capped(&mut events, format!("event-{i}"));
        }
        assert_eq!(events.len(), 10);
        assert_eq!(events.front().unwrap(), "event-0");
        assert_eq!(events.back().unwrap(), "event-9");
    }

    /// `add_satellite` refuses an id that names a satellite already running.
    ///
    /// The entity path is the fleet's addressing scheme, so two satellites on
    /// one path make commands reach whichever was pushed last and state lookups
    /// find the first. A config file is checked for this; the live path was not.
    #[test]
    fn add_satellite_refuses_an_id_already_in_the_fleet() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{
                "id": "sat-a",
                "orbit": { "type": "circular", "altitude": 700 }
            }"#,
        )
        .expect("valid satellite config");
        let err = init
            .engine
            .add_satellite(cfg)
            .err()
            .expect("an id already in the fleet must be refused");
        assert!(err.contains("sat-a"), "the message names the id: {err}");
        assert!(err.contains("unique"), "got: {err}");
    }

    /// `add_satellite` refuses a TLE it cannot parse and keeps the fleet it
    /// had (#554).
    ///
    /// `SatelliteConfig::validate` does not parse the lines, so a malformed
    /// TLE used to reach `to_satellite_spec` and panic there — measured, in
    /// the manager task, which lost the running simulation and left the server
    /// closing every connection.
    #[test]
    fn add_satellite_refuses_a_tle_it_cannot_parse() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let before = init.engine.metas.len();
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{
                "id": "bad",
                "orbit": { "type": "tle", "line1": "1 x", "line2": "2 y" }
            }"#,
        )
        .expect("valid satellite config");
        let err = init
            .engine
            .add_satellite(cfg)
            .err()
            .expect("a malformed TLE must be refused");
        assert!(err.contains("TLE"), "got: {err}");
        assert_eq!(init.engine.metas.len(), before, "the fleet is unchanged");
    }

    /// The same collision, reached through an omitted id.
    ///
    /// A request with no `id` takes `sat-<fleet size>`, which the initial config
    /// can already have spelled out. The error says so, because the request
    /// itself carries no id to look at.
    #[test]
    fn add_satellite_refuses_a_default_id_the_config_took() {
        // One satellite, explicitly named `sat-1`: the next default id.
        let mut init = engine_from_toml(
            r#"
[[satellites]]
id = "sat-1"
orbit = { type = "circular", altitude = 500 }
"#,
        )
        .expect("engine builds");
        let cfg: SatelliteConfig =
            serde_json::from_str(r#"{ "orbit": { "type": "circular", "altitude": 700 } }"#)
                .expect("valid satellite config");
        let err = init
            .engine
            .add_satellite(cfg)
            .err()
            .expect("a default id the config took must be refused");
        assert!(err.contains("sat-1"), "the message names the id: {err}");
        assert!(
            err.contains("no `id`"),
            "the message says the id was defaulted: {err}"
        );
    }

    /// An id that names no entity of its own is refused here too.
    ///
    /// `/` contributes no path segment, so it collapses to the `/world/sat` root
    /// the whole fleet shares.
    #[test]
    fn add_satellite_refuses_an_id_naming_no_entity() {
        let mut init = engine_from_toml(ORBIT_ONLY).expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{
                "id": "/",
                "orbit": { "type": "circular", "altitude": 700 }
            }"#,
        )
        .expect("valid satellite config");
        let err = init
            .engine
            .add_satellite(cfg)
            .err()
            .expect("an id naming no entity must be refused");
        assert!(err.contains("no path segment"), "got: {err}");
    }

    /// Two id spellings that name one entity are a collision here too.
    ///
    /// `EntityPath` drops empty segments, so `a` and `/a` both parse to
    /// `/world/sat/a`. Comparing the resolved paths catches that; comparing the
    /// id strings would not.
    #[test]
    fn add_satellite_refuses_an_id_spelled_differently_for_one_entity() {
        let mut init = engine_from_toml(
            r#"
[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 500 }
"#,
        )
        .expect("engine builds");
        let cfg: SatelliteConfig = serde_json::from_str(
            r#"{
                "id": "/a",
                "orbit": { "type": "circular", "altitude": 700 }
            }"#,
        )
        .expect("valid satellite config");
        let err = init
            .engine
            .add_satellite(cfg)
            .err()
            .expect("an id naming an entity already in the fleet must be refused");
        assert!(err.contains("unique"), "got: {err}");
    }

    /// `[gravity_field]` swaps the oblateness model: the spherical-harmonic
    /// field is installed and the zonal one is not (both carry J2).
    #[test]
    fn serve_installs_the_gravity_field_instead_of_zonal_gravity() {
        let toml = format!(
            r#"
epoch = "2024-03-20T12:00:00Z"

[gravity_field]
path = '{}'
degree = 8

[[satellites]]
id = "sat-a"
orbit = {{ type = "circular", altitude = 500 }}
attitude = {{ inertia_diag = [10, 20, 30], mass = 50 }}
"#,
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../tobari/tests/fixtures/orekit_geopotential_70x70.gfc"
            )
        );
        let names = serve_model_names(&toml);
        assert!(
            names.iter().any(|n| n == "spherical_harmonic_gravity"),
            "{names:?}"
        );
        assert!(!names.iter().any(|n| n == "zonal_gravity"), "{names:?}");
    }

    /// A stuck outbound peer fails the interval after the satellite has been
    /// stepped to the interval's end, while the engine's clock stays at its
    /// start (#538). The engine then refuses to step: integrating from the
    /// clock would take the advanced state for one at the older time.
    #[test]
    fn a_stuck_peer_stops_the_engine_for_good() {
        let mut engine = controlled_engine(Box::new(Chatty), &[TM]);
        // The same peer for both calls, as the serve loop keeps it: stuck on
        // the first push, draining by the second.
        let mut peer = StuckOnce::default();

        let err = engine
            .step_chunk(1, &mut peer)
            .err()
            .expect("a stuck peer halts the run")
            .error;
        assert!(err.contains("not draining"), "got: {err}");
        let (position, state_t) = satellite_position_and_time(&engine);
        assert_eq!(engine.current_t(), 0.0, "the clock stays at the start");
        assert_eq!(
            state_t,
            engine.effective_step(),
            "while the satellite reached the interval's end"
        );
        assert_eq!(peer.pushes, 1);

        let refused = engine
            .step_chunk(1, &mut peer)
            .err()
            .expect("a halted engine stepped again once its peer drained")
            .error;
        assert!(
            refused.contains("not draining"),
            "the refusal carries the fault that halted the run: {refused}"
        );
        assert_eq!(
            satellite_position_and_time(&engine),
            (position, state_t),
            "the satellite was integrated again"
        );
        assert_eq!(peer.pushes, 1, "the refused step sent bytes to the peer");
        assert_eq!(engine.current_t(), 0.0);
    }

    /// A controller whose `update` fails after the satellite was integrated
    /// to its tick leaves the state at the tick and the clock at the start of
    /// the interval (#538). The engine refuses to step again, as it does
    /// after a stuck peer.
    #[test]
    fn a_failed_controller_stops_the_engine_for_good() {
        let controller = FailsFirstTick::default();
        let updates = Arc::clone(&controller.updates);
        let mut engine = controlled_engine(Box::new(controller), &[]);
        let calls = || updates.load(std::sync::atomic::Ordering::SeqCst);

        let err = engine
            .step_chunk(1, &mut NullStreamIo)
            .err()
            .expect("a failed update halts the run")
            .error;
        assert!(err.contains("controller error"), "got: {err}");
        let (position, state_t) = satellite_position_and_time(&engine);
        assert_eq!(engine.current_t(), 0.0, "the clock stays at the start");
        assert_eq!(
            state_t, TICK,
            "while the satellite was integrated to the tick that failed"
        );
        assert_eq!(calls(), 1);

        let refused = engine
            .step_chunk(1, &mut NullStreamIo)
            .err()
            .expect("a halted engine stepped again once its controller recovered")
            .error;
        assert!(
            refused.contains("controller error"),
            "the refusal carries the fault that halted the run: {refused}"
        );
        assert_eq!(
            satellite_position_and_time(&engine),
            (position, state_t),
            "the satellite was integrated again"
        );
        assert_eq!(calls(), 1, "the refused step ran the controller");
        assert_eq!(engine.current_t(), 0.0);
    }
}

/// Controlled engines and fault injectors, for the tests of this module and of
/// the serve loop (`super::manager`).
///
/// A controlled satellite needs a plugin guest, which a unit test cannot
/// build. The engine is built from an orbit-only config and its group is then
/// replaced, which only this module can do.
#[cfg(test)]
pub(super) mod test_support {
    use super::*;
    use orts::plugin::{Command, PluginController, PluginError, TickInput};
    use orts::spacecraft::SpacecraftState;

    /// The fixture controllers' sample period [s]. An engine whose satellite
    /// declares no streams steps the config's default interval of 10 s, ten
    /// ticks; one that declares streams steps one tick per interval.
    pub(in crate::commands::serve) const TICK: f64 = 1.0;

    /// The stream [`Chatty`] writes to.
    pub(in crate::commands::serve) const TM: &str = "tm";

    /// An engine flying one satellite, "sat-a", on a 500 km circular orbit
    /// under `controller`, with `streams` declared on it.
    pub(in crate::commands::serve) fn controlled_engine(
        controller: Box<dyn PluginController>,
        streams: &[&str],
    ) -> ServeEngine {
        let period = controller.sample_period();
        let config: crate::config::SimConfig = toml::from_str(
            r#"
[[satellites]]
id = "sat-a"
orbit = { type = "circular", altitude = 500 }
"#,
        )
        .expect("valid test toml");
        let params = Arc::new(SimParams::from_config(&config).expect("valid test config"));
        let data_dir = std::env::temp_dir().join(format!(
            "orts-engine-fixture-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let body = arika::body::KnownBody::Earth;
        let mu = body.properties().mu;
        let history = HistoryBuffer::new(5000, data_dir, mu, body.properties().radius);
        let mut engine = ServeEngine::build(params, history, Pacing::Accelerated)
            .expect("engine builds")
            .engine;

        let dynamics = orts::setup::build_spacecraft_dynamics(
            &body,
            orts::setup::CentralGravity::Zonal { mu },
            None,
            &orts::setup::SatelliteParams {
                has_drag: false,
                ballistic_coeff: None,
                srp_area_to_mass: None,
                srp_cr: None,
                disturbances: orts::setup::DisturbanceTorques::default(),
                shape: None,
            },
            &[],
            nalgebra::Matrix3::identity() * 10.0,
            None,
        )
        .expect("Earth has a Sun ephemeris");
        let r = body.properties().radius + 500.0;
        let v = (mu / r).sqrt();
        let plant = SpacecraftState {
            orbit: orts::orbital::OrbitalState::new(
                nalgebra::Vector3::new(r, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v, 0.0),
            ),
            attitude: orts::attitude::AttitudeState {
                quaternion: nalgebra::Vector4::new(1.0, 0.0, 0.0, 0.0),
                angular_velocity: nalgebra::Vector3::zeros(),
            },
            mass: 500.0,
        };
        let state = dynamics.initial_augmented_state(plant);
        engine.group = SimGroup::Controlled(vec![ControlledSatellite::for_test(
            dynamics, state, controller, body,
        )]);
        engine.sat_streams = vec![streams.iter().map(|s| s.to_string()).collect()];
        // What `ServeEngine::build` sets up for a fleet that declares streams:
        // realtime pacing, and one controller tick per interval.
        if !streams.is_empty() {
            engine.has_streams = true;
            engine.pacing = Pacing::Realtime;
            engine.stream_step = uniform_tick(&[period]).expect("a single positive period");
        }
        engine
    }

    /// Where the fixture's satellite is [km], and the time its state belongs
    /// to [s].
    pub(in crate::commands::serve) fn satellite_position_and_time(
        engine: &ServeEngine,
    ) -> (nalgebra::Vector3<f64>, f64) {
        let SimGroup::Controlled(sats) = &engine.group else {
            panic!("the fixture builds a controlled engine");
        };
        (*sats[0].state.plant.orbit.position(), sats[0].state_t)
    }

    /// A controller that commands nothing and has bytes for [`TM`] whenever
    /// the host asks.
    pub(in crate::commands::serve) struct Chatty;

    impl PluginController for Chatty {
        fn name(&self) -> &str {
            "chatty"
        }
        fn sample_period(&self) -> f64 {
            TICK
        }
        fn update(&mut self, _input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
            Ok(None)
        }
        fn stream_take(&mut self, stream: &str) -> Vec<u8> {
            if stream == TM {
                b"telemetry".to_vec()
            } else {
                Vec::new()
            }
        }
    }

    /// A controller whose first `update` fails, as a guest trap would, and
    /// whose later ones command nothing.
    #[derive(Default)]
    pub(in crate::commands::serve) struct FailsFirstTick {
        /// How many times `update` was called, shared with the test that
        /// hands the controller to the engine.
        pub updates: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl PluginController for FailsFirstTick {
        fn name(&self) -> &str {
            "fails-first-tick"
        }
        fn sample_period(&self) -> f64 {
            TICK
        }
        fn update(&mut self, _input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
            let earlier = self
                .updates
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if earlier == 0 {
                Err(PluginError::Runtime("guest trapped".to_string()))
            } else {
                Ok(None)
            }
        }
    }

    /// A [`StreamIo`] that has nothing to pump. Orbit-only / spacecraft runs
    /// never touch it (their pumps early-return), and neither does a
    /// controlled satellite that declares no streams.
    pub(in crate::commands::serve) struct NullStreamIo;

    impl StreamIo for NullStreamIo {
        fn take_inbound(&mut self, _sat_idx: usize, _name: &str) -> (Vec<u8>, bool) {
            (Vec::new(), false)
        }
        fn push_outbound(&mut self, _sat_idx: usize, _name: &str, _bytes: Vec<u8>) -> OutboundPush {
            OutboundPush::NoPeer
        }
    }

    /// A peer that is connected and stuck on the first push, and drains every
    /// later one: one that recovered before a client asked to resume.
    #[derive(Default)]
    pub(in crate::commands::serve) struct StuckOnce {
        /// How many pushes reached the peer.
        pub pushes: usize,
    }

    impl StreamIo for StuckOnce {
        fn take_inbound(&mut self, _sat_idx: usize, _name: &str) -> (Vec<u8>, bool) {
            (Vec::new(), false)
        }
        fn push_outbound(&mut self, _sat_idx: usize, _name: &str, _bytes: Vec<u8>) -> OutboundPush {
            self.pushes += 1;
            if self.pushes == 1 {
                OutboundPush::Stuck
            } else {
                OutboundPush::Sent
            }
        }
    }
}
