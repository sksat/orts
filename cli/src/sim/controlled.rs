//! 離散制御 + ZOH 積分ループ。
//!
//! Config から宇宙機ダイナミクス + プラグインコントローラ + センサ + RW を
//! 組み立て、制御サンプル周期ごとに積分 -> センサ評価 -> プラグイン呼び出し ->
//! アクチュエータ更新 を繰り返す。`orts run` と `orts serve` の両方から使う。

use arika::epoch::Epoch;
use orts::effector::AugmentedState;
use orts::orbital::gravity::GravityField;
use orts::plugin::{
    ActuatorBundle, ActuatorTelemetry, MtqCommand, PluginController, RwTelemetry, TickInput,
};
use orts::sensor::{
    Gyroscope, Magnetometer, MtqCoupling, OnboardMagneticSources, SensorBundle, StarTracker,
};
use orts::setup::default_third_bodies;

use crate::sim::core::{EVENT_SAMPLE_INTERVAL_S, spacecraft_dynamics_for};
use crate::sim::joint_devices::JointDevices;
use core::ops::ControlFlow;
use nalgebra::Vector3;
use orts::boundary::{Boundaries, BoundaryWalk, HasBoundaries, Span, walk_to_target};
use orts::group::IntegratorConfig;
use orts::spacecraft::{
    MtqAssembly, ReactionWheelAssembly, SpacecraftDynamics, SpacecraftState, ThrusterAssembly,
    ThrusterAssemblyCore, ThrusterSpec,
};
use tobari::magnetic::igrf::Igrf;
use utsuroi::{
    Dop853, DormandPrince, IntegrationError, Integrator, Rk4, RootSearch, RootSlot, SegmentContext,
    Segments,
};

use crate::config::{ControllerConfig, MtqConfig, ReactionWheelConfig, SensorChoice, SensorConfig};
use crate::satellite::SatelliteSpec;
#[cfg(feature = "plugin-wasm")]
use crate::sim::params::ResolvedPluginBackend;
use crate::sim::params::SimParams;
use crate::sim::telemetry::{MagnetometerTelemetry, read_magnetometers, sample_epoch};

#[cfg(feature = "plugin-wasm")]
use orts::plugin::wasm::WasmPluginCache;

/// Shared build context for constructing multiple controlled satellites.
///
/// Holds resources that should be shared across all satellites in a
/// simulation (e.g. the WASM engine + compiled component cache), so
/// that 1000 satellites don't each pay the full WASM compilation cost.
pub struct ControlledBuildContext<'a> {
    pub params: &'a SimParams,
    #[cfg(feature = "plugin-wasm")]
    pub wasm_cache: &'a mut WasmPluginCache,
    /// Which WASM backend to build controllers with. Resolved once by
    /// the caller (based on `--plugin-backend` and fleet size).
    #[cfg(feature = "plugin-wasm")]
    pub plugin_backend: ResolvedPluginBackend,
}

/// Why a satellite stopped being propagated, and the time of the state it
/// stopped at.
///
/// `t` is where the condition was detected, which is one of two places: the
/// start of the span, when the state handed to [`advance_controlled`] already
/// satisfies it, or the end of the step that first landed past the boundary
/// (the surface, or the top of the atmosphere where the body has one).
/// Neither is the crossing itself — the same meaning the event checker has in
/// [`orts::group::IndependentGroup`].
#[derive(Debug, Clone)]
pub struct Termination {
    pub t: f64,
    pub reason: String,
}

/// 制御付き衛星の状態。
pub struct ControlledSatellite {
    pub dynamics: SpacecraftDynamics<Box<dyn GravityField>>,
    pub state: AugmentedState<SpacecraftState>,
    /// Sim time `state` belongs to [s].
    ///
    /// Starts at the time the satellite entered the simulation, and moves with
    /// `state`: to a span's end when the span completes, or to where the
    /// termination check stopped it. A terminated satellite keeps the time it
    /// stopped at.
    pub state_t: f64,
    /// Set when the termination check broke on this satellite. It is then not
    /// propagated, ticked, or sampled again.
    pub terminated: Option<Termination>,
    pub controller: Box<dyn PluginController>,
    pub sensors: SensorBundle,
    pub actuators: ActuatorBundle,
    /// RW effector が登録されているかどうか。
    pub has_rw: bool,
    /// The MTQ rods' geometry, limits and state across commands (remanence,
    /// response), or `None` without an MTQ.
    ///
    /// The one owner of the rods' moments: each held MTQ command is applied to
    /// it, the rebuilt model's torque evaluates its moment profile, and the
    /// magnetometer reads its moments at the same time
    /// (DESIGN.md "MTQ の rod の moment は、遅れて追従する駆動と残留磁化から決める").
    pub mtq: Option<orts::spacecraft::MtqMomentDrive>,
    /// Central body this satellite orbits.
    ///
    /// A commanded MTQ is rebuilt on every tick that carries a command, and the
    /// rebuild has to pick the same field model the first build did — so it
    /// needs the body, not just the moment.
    pub body: arika::body::KnownBody,
    /// Thruster specs (空なら thruster なし)。ZOH 境界で ThrusterAssembly を
    /// 作り直すために保持する。
    pub thruster_specs: Vec<ThrusterSpec>,
    /// What the controller's on-off lines are wired to.
    pub joint_devices: JointDevices,
    /// Drop the msg-io messages the controller sent, after each tick.
    ///
    /// `orts serve` routes no msg-io, so nothing takes the messages; left in
    /// the controller they would reach its backlog limit and halt the run.
    /// `orts run` leaves this off and logs them.
    pub discards_messages: bool,
    /// The onboard sources the sensors read at the latest tick, with its time:
    /// the left limit there. The command the tick returned is held from then
    /// on, so telemetry at that same instant takes these instead.
    pub tick_boundary_sources: Option<(f64, OnboardMagneticSources)>,
    /// An ideal, uncoupled magnetometer on the geomagnetic field model the
    /// sensors use: the field the recorder records, and compares the readings
    /// with. `None` about a body with no field model.
    pub geomagnetic_truth: Option<Magnetometer>,
    /// Sim time this satellite's controller schedule is anchored at [s]: where
    /// the satellite entered the simulation.
    tick_base_t: f64,
    /// Ticks this controller has already run since `tick_base_t`.
    ///
    /// The schedule belongs to the satellite because `sample_period` is fixed
    /// per controller and a fleet may mix rates. Output samples, stream flushes
    /// and the end of a run all cut the timeline at their own boundaries, and
    /// keeping the count here is what stops those cuts from moving the
    /// controller.
    ///
    /// A count rather than a running `next_tick_t += sample_period`: the sum
    /// drifts by a few ULPs per tick, which then has to be absorbed by a
    /// tolerance on every boundary comparison — and a tolerance wide enough to
    /// cover the drift also fires ticks that lie just past the boundary.
    ticks_done: u64,
}

impl ControlledSatellite {
    /// The magnetometers' readings and the geomagnetic field at sim time `t`,
    /// evaluated again from the state, which must be at `t`. `None` with
    /// neither a magnetometer nor a field model.
    pub fn magnetometer_telemetry(
        &mut self,
        t: f64,
        epoch: Option<&Epoch>,
    ) -> Option<MagnetometerTelemetry> {
        if self.sensors.magnetometers.is_empty() && self.geomagnetic_truth.is_none() {
            return None;
        }
        // At a tick, the command that was on up to it; anywhere else, the one
        // held now (DESIGN.md "tick 境界の左右").
        let sources = match &self.tick_boundary_sources {
            Some((at, sources)) if *at == t => sources.clone(),
            _ => self.onboard_magnetic_sources(t),
        };
        Some(read_magnetometers(
            &mut self.sensors.magnetometers,
            self.geomagnetic_truth.as_mut(),
            t,
            &self.state.plant,
            epoch,
            &sources,
        ))
    }

    /// The onboard magnetic sources at sim time `t`: the rods' moments under
    /// the command applied last. At a tick, read before the controller returns
    /// a new command, that is the command held over the interval ending there.
    /// An MTQ that has had no command yet is off.
    fn onboard_magnetic_sources(&self, t: f64) -> OnboardMagneticSources {
        match &self.mtq {
            Some(drive) => OnboardMagneticSources::none().with_mtq_rod_moments(drive.moments_at(t)),
            None => OnboardMagneticSources::none(),
        }
    }

    /// Assemble one for a test in another module of this crate, with no
    /// actuators and the tick schedule at its start.
    ///
    /// `build_controlled_satellite` needs a plugin guest, which a unit test
    /// cannot build, and the two schedule fields are private to this module —
    /// they are what decides when the controller runs, and nothing outside
    /// should set them.
    #[cfg(test)]
    pub(crate) fn for_test(
        dynamics: SpacecraftDynamics<Box<dyn GravityField>>,
        state: AugmentedState<SpacecraftState>,
        controller: Box<dyn PluginController>,
        body: arika::body::KnownBody,
    ) -> Self {
        Self {
            dynamics,
            state,
            state_t: 0.0,
            terminated: None,
            controller,
            sensors: SensorBundle::default(),
            actuators: ActuatorBundle::new(),
            has_rw: false,
            mtq: None,
            body,
            thruster_specs: Vec::new(),
            joint_devices: JointDevices::default(),
            discards_messages: false,
            tick_boundary_sources: None,
            geomagnetic_truth: None,
            tick_base_t: 0.0,
            ticks_done: 0,
        }
    }

    /// Sim time of this satellite's next controller tick [s].
    pub fn next_tick_t(&self) -> f64 {
        self.tick_base_t + (self.ticks_done + 1) as f64 * self.controller.sample_period()
    }

    /// Whether the next tick lands at or before `t`.
    pub fn tick_due_at(&self, t: f64) -> bool {
        self.next_tick_t() <= t
    }
}

/// Reject a sample period too small to move the clock from `start_t`.
///
/// [`crate::config::validate_sample_period`] only asks for a positive finite
/// period, which `1e-16` satisfies — and `5.0 + 1e-16 == 5.0`, so the schedule
/// would never leave `start_t` and every loop waiting on it would spin.
///
/// What this guarantees is that the schedule leaves the anchor. A tick time is
/// `base + n · period`, and an ULP grows with the magnitude of the value, so a
/// period that clears one ULP at the anchor does not clear one at every later
/// tick: far enough out, `base + n · period` and `base + (n+1) · period` round
/// together. That is not a run anyone reaches — a 0.1 s period needs t of about
/// 1e15 s, some 32 million years, before an ULP catches up with it — and this
/// check does not rule it out. What it does rule out is a period that cannot
/// separate the first two ticks from each other at the start.
fn validate_tick_advances(start_t: f64, sample_period: f64) -> Result<(), String> {
    // At least one ULP, so the ticks this schedule generates near the start
    // land on different f64 values. Later ticks are the runtime guard's
    // business: the ULP grows with the time, and no check here can bound
    // that (see the doc above).
    //
    // Sampling the first few ticks instead is not enough. `start_t + period >
    // start_t` accepts a period that separates the first tick from the start
    // but not the ticks from each other (measured: at `start_t = 5.0` and
    // `period = 5e-16`, ticks 1 and 2 both round to 5.000000000000001).
    // Checking two ticks is not enough either: `3 · f64::EPSILON` is 0.75 ULP
    // there, so ticks 1 and 2 do advance while tick 3 rounds back onto tick 2
    // (5.000000000000002 twice), and the controller would run twice at one
    // instant.
    //
    // The ULP grows with the magnitude of the time, so a period accepted here
    // can still collide far enough into a run. That is the case the doc above
    // describes and does not rule out: a 0.1 s period needs t of about 1e15 s.
    // The resolution at the anchor, and at the first tick: crossing a binade
    // doubles the ULP, so a period equal to the anchor's can be half of one
    // just above it. Measured: at `start_t = 8.0f64.next_down()` with
    // `period = 8.0 - start_t`, ticks 1 and 2 both land on 8.0.
    let ulp = start_t.next_up() - start_t;
    let first = start_t + sample_period;
    let ulp_at_first = first.next_up() - first;
    if sample_period >= ulp && sample_period >= ulp_at_first {
        Ok(())
    } else {
        // Name the resolution that the period actually fell short of: at a
        // binade boundary the anchor's is met and the first tick's is not.
        let needed = ulp.max(ulp_at_first);
        Err(format!(
            "controller sample period {sample_period} is below the sim clock's \
             resolution around t={start_t} ({needed}), so consecutive ticks \
             would land on the same instant"
        ))
    }
}

/// Install a spacecraft's propellant and the assembly that draws on it.
///
/// The propellant is the spacecraft's, so the pool is registered with
/// [`with_propellant`](SpacecraftDynamics::with_propellant) and the assembly
/// with [`with_propulsion`](SpacecraftDynamics::with_propulsion): that pairing
/// is what stops the burn once the tank is empty, where `with_model` would keep
/// it thrusting. A function rather than two lines inside the builder, so that
/// the case walking a depletion (`the_controlled_loop_stops_a_burn_at_the_propellant_floor`)
/// covers the wiring a run uses instead of a copy of it — the builder itself
/// needs a plugin guest, which a unit test cannot load.
fn install_thrusters(
    dynamics: SpacecraftDynamics<Box<dyn GravityField>>,
    specs: Vec<ThrusterSpec>,
    dry_mass: f64,
) -> SpacecraftDynamics<Box<dyn GravityField>> {
    let core = ThrusterAssemblyCore::new(specs);
    dynamics
        .with_propellant(orts::spacecraft::PropellantPool::new(dry_mass))
        .with_propulsion(ThrusterAssembly::new(core))
}

/// Config からプラグイン制御付き衛星を構築する。
///
/// `start_t` is the sim time this satellite starts at [s]: 0 for a fleet built
/// before the run, the current sim time for one added to a running `serve`. It
/// sets the phase of the satellite's controller schedule.
///
/// 複数衛星をループで構築する場合は、[`ControlledBuildContext`] 内の
/// `wasm_cache` を使い回すことで WASM コンポーネントのコンパイルが
/// 1 ファイルにつき 1 回だけで済む。
/// `initial_epoch` is the wall-clock instant at which the orbital initial
/// state is evaluated: the simulation epoch for a satellite present from the
/// start, or the simulation epoch advanced by the current sim time for a
/// dynamic add (so a TLE/OMM is propagated to the moment it enters). The
/// dynamics themselves use `params.epoch` as the `t = 0` reference, so
/// time-dependent force models stay aligned regardless of when the satellite
/// is added.
pub fn build_controlled_satellite(
    spec: &SatelliteSpec,
    initial_epoch: Option<Epoch>,
    start_t: f64,
    ctx: &mut ControlledBuildContext<'_>,
) -> Result<ControlledSatellite, String> {
    let params = ctx.params;

    let att = spec
        .attitude_config
        .as_ref()
        .ok_or("controller requires attitude config")?;
    let ctrl_config = spec
        .controller_config
        .as_ref()
        .ok_or("controlled satellite requires controller config")?;

    let third_bodies = default_third_bodies(&params.body)
        .map_err(|e| format!("central body {}: {e}", params.body.properties().name))?;

    // Dynamics を構築。
    let mut dynamics = spacecraft_dynamics_for(spec, att, params, &third_bodies)?;

    // RW を追加。
    let has_rw = spec.rw_config.is_some();
    if let Some(rw_config) = &spec.rw_config {
        let rw = match rw_config {
            ReactionWheelConfig::ThreeAxis {
                inertia,
                max_momentum,
                max_torque,
                speed_control_gain,
            } => {
                let mut rw =
                    ReactionWheelAssembly::three_axis(*inertia, *max_momentum, *max_torque);
                if let Some(gain) = speed_control_gain {
                    rw.speed_control_gain = *gain;
                }
                rw
            }
        };
        dynamics = dynamics.with_effector(rw);
    }

    // MTQ を追加。
    let mtq = match &spec.mtq_config {
        Some(mtq_config @ MtqConfig::ThreeAxis { max_moment, .. }) => {
            warn_no_field_model(params.body, "magnetorquer", "its torque is zero", &spec.id);
            let core = orts::spacecraft::MtqAssemblyCore::three_axis(*max_moment);
            // Off and demagnetized at the start, so the first build is the
            // command-less assembly.
            dynamics = dynamics.with_model(mtq_for_body(params.body, &core, None, None));
            Some(mtq_drive_for(mtq_config, core, start_t)?)
        }
        None => None,
    };

    // Thruster を追加。
    let thruster_specs = if let Some(cfg) = &spec.thruster_config {
        let specs: Vec<ThrusterSpec> = cfg
            .thrusters
            .iter()
            .map(|t| {
                let mut s = ThrusterSpec::new(
                    t.thrust_n,
                    t.isp_s,
                    Vector3::from_row_slice(&t.direction_body),
                );
                if let Some(off) = t.offset_body {
                    s = s.with_offset(Vector3::from_row_slice(&off));
                }
                s
            })
            .collect();
        dynamics = install_thrusters(dynamics, specs.clone(), cfg.dry_mass);
        specs
    } else {
        Vec::new()
    };

    // 初期状態。`initial_epoch` で評価（動的追加なら epoch + current_t）。
    let orbit = spec.initial_state(params.mu, initial_epoch)?;
    let plant = SpacecraftState {
        orbit,
        attitude: orts::attitude::AttitudeState {
            quaternion: att.normalized_initial_quaternion(),
            angular_velocity: nalgebra::Vector3::from_row_slice(&att.initial_angular_velocity),
        },
        mass: att.mass,
    };
    let state = dynamics.initial_augmented_state(plant);

    // コントローラを構築（cache 経由）。宣言された stream-io stream も
    // ここで配線される（serve が WS endpoint として公開する）。
    let controller = build_controller(ctrl_config, &spec.id, &spec.streams, ctx)?;

    // センサを構築。
    let sensors = build_sensor_bundle(spec.sensors.as_deref(), params.body, &spec.id)?;
    let geomagnetic_truth = crate::sim::telemetry::geomagnetic_truth_for(params.body);

    let actuators = ActuatorBundle::new();
    let sample_period = controller.sample_period();
    crate::config::validate_sample_period(sample_period)?;
    validate_tick_advances(start_t, sample_period)?;
    // The propagation is cut at every controller tick, so the period bounds
    // the RK4 step as well as `--dt` does.
    if let Some(drive) = &mtq {
        warn_unresolved_mtq_response(params, sample_period, drive.time_constants(), &spec.id);
        warn_relaxation_within_mtq_response(drive, &spec.id);
    }

    Ok(ControlledSatellite {
        dynamics,
        state,
        state_t: start_t,
        terminated: None,
        controller,
        sensors,
        actuators,
        has_rw,
        mtq,
        body: params.body,
        thruster_specs,
        joint_devices: spec.joint_devices.clone(),
        discards_messages: false,
        tick_boundary_sources: None,
        geomagnetic_truth,
        tick_base_t: start_t,
        ticks_done: 0,
    })
}

/// Refuse an MTQ command whose length does not match the rods.
fn check_mtq_command_len(cmd: &MtqCommand, num_mtqs: usize) -> Result<(), String> {
    let cmd_len = match cmd {
        MtqCommand::Moments(v) | MtqCommand::NormalizedMoments(v) => v.len(),
    };
    if cmd_len != num_mtqs {
        return Err(format!(
            "mtq command length ({cmd_len}) != MTQ count ({num_mtqs})"
        ));
    }
    Ok(())
}

/// Push the commands the actuator bundle currently holds into the dynamics.
///
/// Called right after a controller tick, so any span propagated afterwards is
/// pure integration under a held command. A command the controller did not name
/// keeps its previous value — the zero-order hold the plugin contract promises —
/// so this is also what carries a command across a span with no tick in it.
fn apply_held_commands(sat: &mut ControlledSatellite, t: f64) -> Result<(), String> {
    // 前 tick のコマンドで RW を設定。
    if sat.has_rw
        && sat.actuators.has_rw_command()
        && let Some(rw) = sat
            .dynamics
            .effector_by_name_mut::<ReactionWheelAssembly>("reaction_wheels")
    {
        use orts::plugin::RwCommand;
        if let Some(rw_cmd) = sat.actuators.rw_command() {
            let cmd_len = match rw_cmd {
                RwCommand::Torques(v) | RwCommand::Speeds(v) => v.len(),
            };
            if cmd_len != rw.wheels().len() {
                return Err(format!(
                    "rw command length ({}) != wheel count ({})",
                    cmd_len,
                    rw.wheels().len()
                ));
            }
            rw.command = rw_cmd.clone();
        }
    }

    // 前 tick のコマンドで MTQ を設定（モデルを差し替え）。
    if let Some(drive) = &mut sat.mtq
        && sat.actuators.has_mtq_command()
        && let Some(mtq_cmd) = sat.actuators.mtq_command()
    {
        check_mtq_command_len(mtq_cmd, drive.core().num_mtqs())?;
        // The command takes over from here: the rods start from their moments
        // at `t` towards it. A command held over several ticks is applied at
        // each, which leaves the moments on the same curve.
        drive.apply(t, mtq_cmd);
        // Same factory as the initial build, so the field model stays the one
        // this body has.
        let rebuilt = mtq_for_body(
            sat.body,
            drive.core(),
            Some(&mtq_cmd.clone()),
            Some(drive.profile().clone()),
        );
        sat.dynamics.replace_model("mtq_assembly", rebuilt);
    }

    // 前 tick のコマンドで Thruster を設定（モデルを差し替え）。
    // TODO: specs.clone() のコストが気になったら、
    // dynamics.model_by_name_mut::<ThrusterAssembly>() を追加して
    // in-place で command だけ書き換える方式に移行する（MTQ も同様）。
    if !sat.thruster_specs.is_empty()
        && sat.actuators.has_thruster_command()
        && let Some(thruster_cmd) = sat.actuators.thruster_command()
    {
        use orts::plugin::ThrusterCommand;
        let ThrusterCommand::Throttles(v) = thruster_cmd;
        if v.len() != sat.thruster_specs.len() {
            return Err(format!(
                "thruster command length ({}) != thruster count ({})",
                v.len(),
                sat.thruster_specs.len()
            ));
        }
        let core = ThrusterAssemblyCore::new(sat.thruster_specs.clone());
        let mut assembly = ThrusterAssembly::new(core);
        assembly.command = thruster_cmd.clone();
        if sat
            .dynamics
            .replace_model("thruster_assembly", Box::new(assembly))
            .is_none()
        {
            return Err("thruster_assembly model not registered in dynamics".into());
        }
    }
    Ok(())
}

/// The next moment anything happens in a fleet: the earliest controller tick
/// due, or `horizon` if none falls before it.
///
/// An empty fleet has no tick, so the horizon is the answer. Taking the
/// shortest `sample_period` in the fleet instead — one tick rate for everyone
/// — ran every slower controller at that rate.
pub fn next_fleet_event_t(sats: &[ControlledSatellite], horizon: f64) -> f64 {
    sats.iter()
        .filter(|sat| sat.terminated.is_none())
        .map(|sat| sat.next_tick_t())
        .fold(f64::INFINITY, f64::min)
        .min(horizon)
}

/// Advance one satellite across `[from, to]`.
///
/// Propagates to each tick due inside the span, ticks the controller there,
/// then propagates the rest of the span under the command that tick left. The
/// span is the caller's — `stream_interval` in `serve`, the gap between fleet
/// events in `run` — and has no reason to be a multiple of the controller's
/// period, so a span shorter than the period integrates without a tick.
///
/// Takes `params` rather than an integrator and an epoch so that both callers
/// read the same fields: the integrator selection lives in
/// [`SimParams::integrator_config`] and neither `run` nor `serve` can hand this
/// loop a different one. That is the shape the fix here needed — the selection
/// used to be the caller's to make, and the controlled callers made a different
/// one from the groups.
pub fn advance_controlled(
    sat: &mut ControlledSatellite,
    from: f64,
    to: f64,
    params: &SimParams,
) -> Result<Option<Termination>, String> {
    // Already terminated: nothing to propagate, and nothing new to report.
    // The caller distinguishes "stopped now" from "stopped earlier" by this.
    if sat.terminated.is_some() {
        return Ok(None);
    }

    let integrator = params.integrator_config();
    // The count `SimParams` derived came from the run's own span, and this
    // call's target can be further away than that (see `at_least_for_span`).
    let search = crate::sim::params::at_least_for_span(params.root_search, to - from);
    let epoch = params.epoch.as_ref();
    let check = crate::sim::core::body_event_checker::<AugmentedState<SpacecraftState>>(params);

    // A satellite can be added below the surface, and the steppers check their
    // own initial state — but only of the span they are given, so a span that
    // is never integrated (`to <= from`) would slip past.
    if let ControlFlow::Break(reason) = check(from, &sat.state) {
        let term = Termination { t: from, reason };
        sat.terminated = Some(term.clone());
        return Ok(Some(term));
    }

    let mut t = from;
    while sat.tick_due_at(to) {
        let tick_t = sat.next_tick_t();
        // The controller is not called at an instant the satellite did not
        // reach: termination wins over a tick at the same time.
        if let Some(term) = propagate_controlled(sat, t, tick_t, &integrator, search, &check)? {
            return Ok(Some(term));
        }
        tick_controller(sat, tick_t, epoch)?;
        t = tick_t;
    }
    propagate_controlled(sat, t, to, &integrator, search, &check)
}

/// Integrate `[t0, t1]` under the command the actuators already hold.
///
/// No controller call: `t1` is wherever the caller needs the state next — an
/// output sample, a stream flush, the end of the run — and those boundaries do
/// not have to be controller ticks. `PluginController::sample_period` is a
/// *fixed* period, so a controller runs on its own schedule via
/// [`tick_controller`] and nothing else may move it.
///
/// `integrator` carries the step the config asked for. For `Rk4` that is the
/// fixed step, capped by the span so it cannot reach past `t1`; for the adaptive
/// pair it is the first step the controller tries.
///
/// The adaptive steppers are rebuilt for each span rather than carried across
/// them, which is what `IndependentGroup` does for its own spans. Keeping a
/// stepper's own `dt` instead would drag the truncated last step of one span
/// into the next: `advance_to` computes `h = dt.min(t_target - t)` and then
/// stores `h * factor`, so a span boundary would shrink the step the next span
/// starts from.
pub fn propagate_controlled<E>(
    sat: &mut ControlledSatellite,
    t0: f64,
    t1: f64,
    integrator: &IntegratorConfig,
    search: RootSearch,
    event_check: &E,
) -> Result<Option<Termination>, String>
where
    E: Fn(f64, &AugmentedState<SpacecraftState>) -> ControlFlow<String>,
{
    // Anything that can say what went wrong: the solver's own errors, and the
    // system's refusal of the state a boundary walk was handed. The wording is
    // about the span rather than about integrating, since a refused state is
    // not something the solver failed at.
    let span = |e: &dyn std::fmt::Display| format!("propagation failed on [{t0:.3}, {t1:.3}]: {e}");

    // Before the no-op guard: `t1 <= t0` is true for a `t0` of `+inf`, so an
    // invalid span would be reported as one already covered. `Segments::new`
    // rejects it too, but it is reached only past this guard, and a span that
    // runs backwards stays the no-op it has always been rather than becoming
    // an error.
    if !t0.is_finite() || !t1.is_finite() {
        return Err(span(&IntegrationError::InvalidTimeSpan { t0, t_end: t1 }));
    }
    if t1 <= t0 {
        return Ok(None);
    }

    // One segment at a time, so that no switch of the right-hand side falls
    // strictly inside a step and the stage on a segment's end reads the mode
    // that held inside it. Without this, a burn window narrower than the
    // largest gap between adjacent stage times contributes nothing at all, and
    // one covering a whole step loses the weight of the stage on its exclusive
    // end. `Segments::new` also rejects a span no loop can walk: `t1 <= t0` is
    // false for a NaN, and so is a loop's own `t < t1`, so nothing here would
    // step and the solvers would never see the span.
    //
    // The state stays local until every segment has succeeded. A satellite
    // carries no integration time of its own, so committing each segment would
    // leave a failed span with the state at the last boundary while the caller
    // still holds `t0` — and serve pauses on such an error and can resume from
    // there, propagating a state that belongs to a later instant.
    let mut state = sat.state.clone();

    // The boundaries this satellite's effectors declare, and one guard each.
    // Both live across the segments below, so that a boundary reported at one
    // segment's end is not reported again at the next one's start.
    let boundaries = sat.dynamics.boundaries();
    let mut slots = vec![RootSlot::new(); boundaries.len()];

    for segment in Segments::new(&sat.dynamics, t0, t1).map_err(|e| span(&e))? {
        let t = segment.start();
        let segment_end = segment.end();
        let bound = segment.system();

        // A later segment starts from a state the check has already
        // accepted, and the steppers document that asking again about the same
        // `(t, state)` can change what a stateful predicate answers.
        let started_checked = segment.is_continuation();
        let segment_times = SegmentContext::new(t, segment_end);
        let mut observe = |_: f64, _: &AugmentedState<SpacecraftState>| {};

        // The walk rather than `try_integrate`: the same steps, but it takes
        // the event predicate and stops at the boundaries the effectors
        // declared. `integrate` panics on a bad step or a stalled clock, and
        // this path returns `Result` so serve can send the client an Error
        // down its graceful-halt path. A `dt` wider than the segment is not
        // clamped — the last step of a segment lands on `segment_end` itself,
        // which is what a segment ending at a switch of the right-hand side
        // needs.
        let (walk, reached_t, next_state) = match integrator {
            IntegratorConfig::Rk4 { dt } => walk_to_target(
                Boundaries {
                    system: &sat.dynamics,
                    declared: &boundaries,
                    slots: &mut slots,
                    search,
                    segment: Some(&segment_times),
                },
                Span {
                    from: t,
                    to: segment_end,
                    start_is_checked: started_checked,
                },
                state.clone(),
                |state, t, checked| {
                    let stepper = Rk4.stepper(bound, state, t, *dt);
                    if checked {
                        stepper.from_checked_state()
                    } else {
                        stepper
                    }
                },
                &mut observe,
                event_check,
            ),
            IntegratorConfig::Dp45 { dt, tolerances } => walk_to_target(
                Boundaries {
                    system: &sat.dynamics,
                    declared: &boundaries,
                    slots: &mut slots,
                    search,
                    segment: Some(&segment_times),
                },
                Span {
                    from: t,
                    to: segment_end,
                    start_is_checked: started_checked,
                },
                state.clone(),
                |state, t, checked| {
                    let stepper = DormandPrince
                        .stepper(bound, state, t, *dt, tolerances.clone())
                        .sample_every(EVENT_SAMPLE_INTERVAL_S);
                    if checked {
                        stepper.from_checked_state()
                    } else {
                        stepper
                    }
                },
                &mut observe,
                event_check,
            ),
            IntegratorConfig::Dop853 { dt, tolerances } => walk_to_target(
                Boundaries {
                    system: &sat.dynamics,
                    declared: &boundaries,
                    slots: &mut slots,
                    search,
                    segment: Some(&segment_times),
                },
                Span {
                    from: t,
                    to: segment_end,
                    start_is_checked: started_checked,
                },
                state.clone(),
                |state, t, checked| {
                    let stepper = Dop853
                        .stepper(bound, state, t, *dt, tolerances.clone())
                        .sample_every(EVENT_SAMPLE_INTERVAL_S);
                    if checked {
                        stepper.from_checked_state()
                    } else {
                        stepper
                    }
                },
                &mut observe,
                event_check,
            ),
        }
        .map_err(|e| span(&e))?;

        state = next_state;

        // An event is a normal early stop: commit where it stopped and leave
        // the remaining segments alone. No propagation to the segment end, and
        // no rounding of the time.
        if let BoundaryWalk::Stopped(reason) = walk {
            sat.state = state;
            sat.state_t = reached_t;
            let term = Termination {
                t: reached_t,
                reason,
            };
            sat.terminated = Some(term.clone());
            return Ok(Some(term));
        }
    }

    sat.state = state;
    sat.state_t = t1;
    Ok(None)
}

/// Run one controller tick at `t_next`: read the sensors, call the plugin, and
/// hand the command it returns to the dynamics.
///
/// The state must already have been propagated to `t_next` — the sensors are
/// read from it.
pub fn tick_controller(
    sat: &mut ControlledSatellite,
    t_next: f64,
    epoch: Option<&Epoch>,
) -> Result<(), String> {
    // The sensors would be read from a state that belongs to an earlier time.
    if sat.terminated.is_some() {
        return Ok(());
    }

    // センサ評価 + プラグイン呼び出し。
    let current_epoch = epoch.map(|e| e.add_si_seconds(t_next));
    // Before the controller runs: the field the magnetometer reads is the one
    // the rods made over the interval ending here (DESIGN.md "tick 境界の左右").
    // Kept with the tick's time, so telemetry at this instant reads the same.
    let sources = sat.onboard_magnetic_sources(t_next);
    sat.tick_boundary_sources = Some((t_next, sources.clone()));
    let sensors = sat.sensors.evaluate(
        t_next,
        &sat.state.plant,
        &sample_epoch(epoch, t_next),
        &sources,
    );
    let actuator_telemetry = ActuatorTelemetry {
        rw: if sat.has_rw {
            sat.dynamics
                .effector_by_name::<ReactionWheelAssembly>("reaction_wheels")
                .map(|rw| {
                    let core = rw.core();
                    let momentum = core.momentum_slice(&sat.state.aux);
                    RwTelemetry {
                        momentum: momentum.to_vec(),
                        speeds: momentum
                            .iter()
                            .zip(rw.wheels())
                            .map(|(h, w)| w.speed_from_momentum(*h))
                            .collect(),
                        realized_torques: core
                            .realized_torque_slice(&sat.state.aux)
                            .map(|s| s.to_vec()),
                    }
                })
        } else {
            None
        },
    };
    let discrete_inputs = sat.joint_devices.inputs_at(t_next);
    let input = TickInput {
        t: t_next,
        epoch: current_epoch.as_ref(),
        sensors: &sensors,
        actuators: &actuator_telemetry,
        discrete_inputs: &discrete_inputs,
        spacecraft: &sat.state.plant,
    };
    let command = sat
        .controller
        .update(&input)
        .map_err(|e| format!("controller error at t={t_next:.3}: {e}"))?;
    if let Some(cmd) = &command {
        // Before anything is taken: with a line that is wired to nothing, the rest
        // of the command is not taken either.
        sat.joint_devices
            .check_outputs(&cmd.discrete_outputs)
            .map_err(|e| format!("command error at t={t_next:.3}: {e}"))?;
        sat.actuators
            .apply(cmd)
            .map_err(|e| format!("actuator error at t={t_next:.3}: {e}"))?;
    }
    if sat.discards_messages {
        drop(sat.controller.take_outbound());
    }
    // Only once the whole tick has landed: `apply_held_commands` can reject a
    // command whose length does not match the actuator, and a schedule advanced
    // past a tick that failed would resume on the wrong phase.
    apply_held_commands(sat, t_next)?;
    // After the held commands, which can still be refused: a mechanism moves once,
    // so one set off by a command that was not taken could not be put back.
    if let Some(cmd) = &command {
        sat.joint_devices.set_outputs(&cmd.discrete_outputs, t_next);
    }
    // The schedule has to advance, or the caller's `while sat.tick_due_at(to)`
    // would tick again at this instant and never finish. Construction refuses
    // a period below the clock's resolution there, but that resolution doubles
    // at each binade boundary, so a period wide enough at the anchor can be
    // too narrow further along. The invariant is checked where it has to hold
    // rather than only where the satellite was built.
    let taken = sat.next_tick_t();
    sat.ticks_done += 1;
    let following = sat.next_tick_t();
    // `partial_cmp` rather than `!(following > taken)`: a NaN either side is
    // incomparable, and that has to count as "did not advance" too.
    if following.partial_cmp(&taken) != Some(core::cmp::Ordering::Greater) {
        return Err(format!(
            "controller sample period {} cannot advance the schedule past \
             t={taken}: the next tick lands on the same instant",
            sat.controller.sample_period()
        ));
    }
    Ok(())
}

// builder helpers

/// Where a WASM controller's component comes from.
#[cfg(feature = "plugin-wasm")]
enum WasmComponent<'a> {
    /// A file, named by a config given on the command line.
    Path(&'a std::path::Path),
    /// Bytes a WebSocket client uploaded to `orts serve`.
    Uploaded(&'a orts::plugin::wasm::ComponentBytes),
}

/// The component a controller config names.
///
/// A `sha256` is answered only by the bytes attached to it, never by a file,
/// so a reference that was not resolved fails here rather than falling back
/// to the filesystem.
#[cfg(feature = "plugin-wasm")]
fn wasm_component<'a>(
    path: Option<&'a str>,
    sha256: Option<&str>,
    uploaded: Option<&'a orts::plugin::wasm::ComponentBytes>,
) -> Result<WasmComponent<'a>, String> {
    match (path, sha256, uploaded) {
        (_, Some(sha256), Some(bytes)) if bytes.sha256_hex() == sha256 => {
            Ok(WasmComponent::Uploaded(bytes))
        }
        (_, Some(sha256), Some(bytes)) => Err(format!(
            "controller component sha256 {sha256} carries the bytes of sha256 {}",
            bytes.sha256_hex()
        )),
        (_, Some(sha256), None) => Err(format!(
            "controller component sha256 {sha256} was not uploaded: a `sha256` names a \
             component a WebSocket client sent to `orts serve` on its own connection"
        )),
        (Some(path), None, _) => Ok(WasmComponent::Path(std::path::Path::new(path))),
        (None, None, _) => Err("controller names no component (`path` or `sha256`)".to_string()),
    }
}

fn build_controller(
    config: &ControllerConfig,
    label: &str,
    streams: &[String],
    ctx: &mut ControlledBuildContext<'_>,
) -> Result<Box<dyn PluginController>, String> {
    match config {
        #[cfg(feature = "plugin-wasm")]
        ControllerConfig::Wasm {
            path,
            sha256,
            config,
            uploaded,
        } => {
            // An omitted `[satellites.controller.config]` deserializes to
            // `Value::Null`, whose `to_string()` is `"null"` — not something a
            // guest can parse as its config struct. `Plugin::init` takes the
            // empty string to mean "use the defaults", which is what an absent
            // config block asks for.
            let config_str = if config.is_null() {
                String::new()
            } else {
                config.to_string()
            };
            let component = wasm_component(path.as_deref(), sha256.as_deref(), uploaded.as_ref())?;
            let cache = &mut *ctx.wasm_cache;
            let body = ctx.params.body;
            let streams = streams.to_vec();
            match ctx.plugin_backend {
                ResolvedPluginBackend::Sync => {
                    let ctrl = match component {
                        WasmComponent::Path(path) => cache.build_sync_controller_with_streams(
                            path,
                            label,
                            &config_str,
                            streams,
                            body,
                        ),
                        WasmComponent::Uploaded(bytes) => cache
                            .build_sync_controller_from_bytes_with_streams(
                                bytes,
                                label,
                                &config_str,
                                streams,
                                body,
                            ),
                    }
                    .map_err(|e| format!("WasmController build failed: {e}"))?;
                    Ok(Box::new(ctrl))
                }
                #[cfg(feature = "plugin-wasm-async")]
                ResolvedPluginBackend::Async => {
                    let ctrl = match component {
                        WasmComponent::Path(path) => cache.build_async_controller_with_streams(
                            path,
                            label,
                            &config_str,
                            streams,
                            body,
                        ),
                        WasmComponent::Uploaded(bytes) => cache
                            .build_async_controller_from_bytes_with_streams(
                                bytes,
                                label,
                                &config_str,
                                streams,
                                body,
                            ),
                    }
                    .map_err(|e| format!("AsyncWasmController build failed: {e}"))?;
                    Ok(Box::new(ctrl))
                }
            }
        }
        #[cfg(not(feature = "plugin-wasm"))]
        ControllerConfig::Wasm { .. } => {
            let _ = ctx;
            let _ = label;
            let _ = streams;
            Err("WASM controller requires the 'plugin-wasm' feature. \
             Rebuild with: cargo build --features plugin-wasm"
                .to_string())
        }
    }
}

/// Whether `body`'s magnetic field is modelled.
///
/// The same rule the WASM host uses for `magnetic-field-eci`, so a run's
/// devices and its plugin agree about what the field is.
fn body_field_is_modelled(body: arika::body::KnownBody) -> bool {
    orts::magnetic::field_is_modelled(body)
}

#[cfg(test)]
thread_local! {
    /// How many warnings [`warn_no_field_model`] has emitted on this thread.
    ///
    /// The MTQ assembly is rebuilt on every tick that carries a command, so the
    /// warning has to sit outside that path. A test drives the rebuild and reads
    /// this back: the count stays where construction left it. Per-thread because
    /// tests run in parallel in one process, and each warning happens on the
    /// thread that built the device.
    static FIELD_WARNINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Warn that `device` has no field model on `body`, once where it is built.
///
/// Around a body without a model there is nothing to evaluate, and the stand-in
/// is zero: the device is built either way — the same spacecraft definition can
/// be pointed at any body — and is inert there rather than driven by a field
/// measured somewhere else. `effect` says what that means for this device,
/// since a controller that steers on the field goes quiet without failing.
fn warn_no_field_model(body: arika::body::KnownBody, device: &str, effect: &str, sat_id: &str) {
    if body_field_is_modelled(body) {
        return;
    }
    #[cfg(test)]
    FIELD_WARNINGS.with(|n| n.set(n.get() + 1));
    log::warn!(
        "{sat_id}: {device} has no magnetic field model for {} (only Earth's is modelled), \
         so {effect}. Control that steers on the field, such as B-dot, has nothing to act on.",
        body.properties().name
    );
}

/// The rods' state a magnetorquer config gives, off and demagnetized from
/// `start_t` on: each rod's time constant, remanence and relaxation.
fn mtq_drive_for(
    config: &MtqConfig,
    core: orts::spacecraft::MtqAssemblyCore,
    start_t: f64,
) -> Result<orts::spacecraft::MtqMomentDrive, String> {
    let mut drive = orts::spacecraft::MtqMomentDrive::new(core, start_t)
        .with_time_constants(config.time_constants())
        .with_relaxations(config.relaxations()?);
    if let Some(plays) = config.remanence_plays()? {
        drive = drive.with_remanence_plays(plays);
    }
    Ok(drive)
}

/// The magnetorquer assembly for `body`, with `command` already applied.
///
/// The assembly holds its field model as a type parameter, so the two cases are
/// two types; boxing them here keeps the choice in one place. Both the initial
/// build and the per-command rebuild go through this, so a magnetorquer cannot
/// end up on Earth's field after the first command. Silent: the rebuild runs on
/// every tick that carries a command, and the warning belongs where the device
/// is built.
fn mtq_for_body(
    body: arika::body::KnownBody,
    core: &orts::spacecraft::MtqAssemblyCore,
    command: Option<&MtqCommand>,
    profile: Option<orts::spacecraft::MtqMomentProfile>,
) -> Box<dyn orts::model::Model<orts::spacecraft::SpacecraftState>> {
    fn with<F: tobari::magnetic::MagneticFieldModel>(
        mut mtq: MtqAssembly<F>,
        command: Option<&MtqCommand>,
        profile: Option<orts::spacecraft::MtqMomentProfile>,
    ) -> MtqAssembly<F> {
        if let Some(cmd) = command {
            mtq.command = cmd.clone();
        }
        match profile {
            Some(profile) => mtq.with_moment_profile(profile),
            None => mtq,
        }
    }
    if body_field_is_modelled(body) {
        Box::new(with(
            MtqAssembly::new(core.clone(), Igrf::earth()),
            command,
            profile,
        ))
    } else {
        Box::new(with(
            MtqAssembly::new(core.clone(), tobari::magnetic::NoField),
            command,
            profile,
        ))
    }
}

/// Fixed-step steps longer than this fraction of the MTQ response time
/// constant step over the transient's torque: RK4 samples the exponential at
/// too few points within a step for its integral to come out right.
const MTQ_RESPONSE_STEPS_PER_TIME_CONSTANT: f64 = 5.0;

/// The RK4 step that is too long for an MTQ response with `time_constant`,
/// or `None` when it is resolved: an adaptive integrator, a step within the
/// bound, or no response to resolve. The step is the shorter of `--dt` and
/// the controller's `sample_period`, at which the propagation is cut.
fn unresolved_mtq_response_step(
    integrator: &IntegratorConfig,
    sample_period: f64,
    time_constant: f64,
) -> Option<f64> {
    match *integrator {
        IntegratorConfig::Rk4 { dt } => {
            let step = dt.min(sample_period);
            (time_constant > 0.0 && step > time_constant / MTQ_RESPONSE_STEPS_PER_TIME_CONSTANT)
                .then_some(step)
        }
        _ => None,
    }
}

/// The rod with the shortest positive time constant, and that time constant
/// [s]; `None` when no rod responds with a delay.
fn shortest_mtq_response(time_constants: &[f64]) -> Option<(usize, f64)> {
    time_constants
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, tau)| tau > 0.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The relaxation's shortest time constant must be at least this many response
/// time constants: the relaxation clock starts when the command goes to 0, but
/// the drive takes about 5 response time constants to fall, and over that
/// time the remanence is still driven. Driving again before the drive has
/// fallen also makes the remanence jump by about the relaxation over that
/// time. Both stay small while the relaxation is this much slower.
const MTQ_RELAXATION_RESPONSE_SEPARATION: f64 = 10.0;

/// The first rod whose relaxation has a term faster than
/// [`MTQ_RELAXATION_RESPONSE_SEPARATION`] response time constants: the rod,
/// its time constant and the term's [s].
fn relaxation_within_mtq_response(
    time_constants: &[f64],
    relaxations: &[orts::spacecraft::RemanenceRelaxation],
) -> Option<(usize, f64, f64)> {
    time_constants
        .iter()
        .zip(relaxations)
        .enumerate()
        .find_map(|(rod, (&tau, relaxation))| {
            let fastest = relaxation
                .terms()
                .iter()
                .map(|&(_, t)| t)
                .min_by(f64::total_cmp)?;
            (fastest < MTQ_RELAXATION_RESPONSE_SEPARATION * tau).then_some((rod, tau, fastest))
        })
}

/// Warn when a rod's remanence relaxes on the time scale of its response.
fn warn_relaxation_within_mtq_response(drive: &orts::spacecraft::MtqMomentDrive, sat_id: &str) {
    if let Some((rod, tau, fastest)) =
        relaxation_within_mtq_response(drive.time_constants(), drive.relaxations())
    {
        log::warn!(
            "{sat_id}: rod {rod}'s remanence_relaxation has a term of {fastest} s, under \
             {MTQ_RELAXATION_RESPONSE_SEPARATION} times its time_constant = {tau} s. The \
             relaxation is counted from when the command goes to 0, while the drive still \
             takes about 5 time constants to fall, so the remanence over that time is only \
             approximate."
        );
    }
}

/// Warn when a fixed-step integrator's step is too long for the MTQ response
/// of the rod with the shortest time constant: the magnetometer reads the
/// transient exactly, but its torque is integrated coarsely.
fn warn_unresolved_mtq_response(
    params: &SimParams,
    sample_period: f64,
    time_constants: &[f64],
    sat_id: &str,
) {
    let Some((rod, time_constant)) = shortest_mtq_response(time_constants) else {
        return;
    };
    if let Some(step) =
        unresolved_mtq_response_step(&params.integrator_config(), sample_period, time_constant)
    {
        log::warn!(
            "{sat_id}: rod {rod}'s magnetorquer time_constant = {time_constant} s is shorter than \
             {MTQ_RESPONSE_STEPS_PER_TIME_CONSTANT} RK4 steps of {step} s (the shorter of --dt \
             and the controller period), so the torque of the transient after each command is \
             integrated coarsely (the magnetometer still reads it exactly). Use a smaller --dt \
             or an adaptive integrator to resolve it."
        );
    }
}

/// Build the declared sensors for a satellite about `body`.
///
/// The sun sensor's reading is a direction to the Sun, so it depends on the
/// central body the same way the solar force models do.
///
/// One instance per kind; `SatelliteConfig::validate` refuses magnetometer
/// entries that disagree, so the first one speaks for all.
pub(crate) fn build_sensor_bundle(
    sensors: Option<&[SensorConfig]>,
    body: arika::body::KnownBody,
    sat_id: &str,
) -> Result<SensorBundle, String> {
    let sensors = match sensors {
        Some(s) => s,
        None => return Ok(SensorBundle::new()),
    };
    let kinds: Vec<SensorChoice> = sensors.iter().map(SensorConfig::kind).collect();
    let choices = kinds.as_slice();

    let magnetometers = if let Some(entry) = sensors
        .iter()
        .find(|s| s.kind() == SensorChoice::Magnetometer)
    {
        warn_no_field_model(
            body,
            "magnetometer",
            "its reading has no ambient field in it",
            sat_id,
        );
        let mut mag = Magnetometer::new(orts::magnetic::igrf_field_for_body(body));
        if let Some(rows) = entry.mtq_coupling() {
            // Validated finite, and one row per rod, by `SatelliteConfig::validate`.
            mag = mag.with_mtq_coupling(MtqCoupling::from_columns(
                rows.iter().map(|r| Vector3::from_row_slice(r)).collect(),
            ));
        }
        if let Some(b) = entry.residual_field() {
            // Validated finite by `SatelliteConfig::validate`.
            mag = mag.with_residual_field(Vector3::from(b));
        }
        vec![mag]
    } else {
        vec![]
    };

    Ok(SensorBundle {
        magnetometers,
        gyroscopes: if choices.contains(&SensorChoice::Gyroscope) {
            vec![Gyroscope::new()]
        } else {
            vec![]
        },
        star_trackers: if choices.contains(&SensorChoice::StarTracker) {
            vec![StarTracker::new()]
        } else {
            vec![]
        },
        sun_sensors: if choices.contains(&SensorChoice::SunSensor) {
            vec![orts::sensor::SunSensor::for_body(body).map_err(|e| format!("sun sensor: {e}"))?]
        } else {
            vec![]
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use arika::body::KnownBody;
    use orts::plugin::{Command, PluginError, TickInput};
    use std::sync::Arc;

    /// A controller that records the `t` of every tick it is given.
    ///
    /// The point of the tests below is *when* the controller runs, so it
    /// commands nothing and only keeps the schedule it saw.
    struct TickRecorder {
        period: f64,
        ticks: Arc<std::sync::Mutex<Vec<f64>>>,
    }

    impl PluginController for TickRecorder {
        fn name(&self) -> &str {
            "tick-recorder"
        }
        fn sample_period(&self) -> f64 {
            self.period
        }
        fn update(&mut self, input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
            self.ticks
                .lock()
                .expect("no panics in these tests")
                .push(input.t);
            Ok(None)
        }
    }

    /// Build a controlled satellite at 400 km with the given controller.
    ///
    /// Mirrors the dynamics `build_controlled_satellite` assembles, minus the
    /// actuators and the WASM plugin the real builder needs: what is under test
    /// is the tick schedule, and no command is ever issued.
    fn satellite_with(
        period: f64,
        start_t: f64,
    ) -> (ControlledSatellite, Arc<std::sync::Mutex<Vec<f64>>>) {
        use orts::orbital::OrbitalState;
        use orts::spacecraft::SpacecraftState;

        let ticks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let controller = TickRecorder {
            period,
            ticks: Arc::clone(&ticks),
        };

        let body = arika::body::KnownBody::Earth;
        let mu = body.properties().mu;
        let inertia = nalgebra::Matrix3::identity() * 10.0;
        let dynamics = orts::setup::build_spacecraft_dynamics(
            &body,
            orts::setup::CentralGravity::Zonal { mu: mu },
            None,
            &orts::setup::SatelliteParams {
                has_drag: false,
                ballistic_coeff: None,
                srp_area_to_mass: None,
                srp_cr: None,
                // This test watches the controller's tick cadence, so the plant
                // carries no disturbance torque and no panels to make one.
                disturbances: orts::setup::DisturbanceTorques::default(),
                shape: None,
            },
            &[],
            inertia,
            None,
        )
        .expect("Earth has a Sun ephemeris");

        // Circular orbit 400 km up, in the equatorial plane.
        let r = body.properties().radius + 400.0;
        let v = (mu / r).sqrt();
        let plant = SpacecraftState {
            orbit: OrbitalState::new(Vector3::new(r, 0.0, 0.0), Vector3::new(0.0, v, 0.0)),
            attitude: orts::attitude::AttitudeState {
                quaternion: nalgebra::Vector4::new(1.0, 0.0, 0.0, 0.0),
                angular_velocity: Vector3::zeros(),
            },
            mass: 500.0,
        };
        let state = dynamics.initial_augmented_state(plant);

        let sat = ControlledSatellite {
            dynamics,
            state,
            state_t: 0.0,
            terminated: None,
            controller: Box::new(controller),
            sensors: SensorBundle::default(),
            actuators: ActuatorBundle::new(),
            has_rw: false,
            mtq: None,
            body: arika::body::KnownBody::Earth,
            thruster_specs: Vec::new(),
            joint_devices: JointDevices::default(),
            discards_messages: false,
            tick_boundary_sources: None,
            geomagnetic_truth: None,
            tick_base_t: start_t,
            ticks_done: 0,
        };
        (sat, ticks)
    }

    /// Sets the named line high at every tick from `from` on, with the rest of
    /// `command`, and records the switch it sees.
    struct ReleaseFrom {
        from: f64,
        command: Command,
        switch: Arc<std::sync::Mutex<Vec<(f64, bool)>>>,
    }

    impl PluginController for ReleaseFrom {
        fn name(&self) -> &str {
            "release-from"
        }
        fn sample_period(&self) -> f64 {
            1.0
        }
        fn update(&mut self, input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
            let [end] = input.discrete_inputs else {
                panic!("one switch, got {:?}", input.discrete_inputs);
            };
            assert_eq!(end.name, "wing.end");
            self.switch
                .lock()
                .expect("no panics in these tests")
                .push((input.t, end.value));
            Ok((input.t >= self.from).then(|| self.command.clone()))
        }
    }

    /// Run a satellite with two thrusters and a 4 s wing for 12 s, sending `command` from t = 3 s.
    #[allow(clippy::type_complexity)]
    fn run_with_wing(
        command: Command,
        fault: Option<orts::spacecraft::OneShotFault>,
    ) -> (ControlledSatellite, Vec<(f64, bool)>, Result<(), String>) {
        use crate::sim::joint_devices::{WiredMechanism, WiredSwitch};
        use orts::spacecraft::{
            JointPosition, LimitDirection, LimitSwitch, OneShotRamp, OneShotRampSpec,
        };
        let (mut sat, _) = satellite_with(1.0, 0.0);
        sat.thruster_specs = vec![ThrusterSpec::new(1.0, 200.0, Vector3::x()); 2];
        let ramp = OneShotRamp::new(OneShotRampSpec {
            from_rad: 0.0,
            to_rad: 2.0,
            duration_s: 4.0,
            fault,
        });
        sat.joint_devices = JointDevices::new(
            vec![WiredMechanism {
                name: "wing".into(),
                trigger_output: "wing.release".into(),
                joint: "wing_hinge".into(),
                ramp: ramp.unwrap(),
            }],
            vec![WiredSwitch {
                joint: "wing_hinge".into(),
                input: "wing.end".into(),
                switch: LimitSwitch::new(
                    JointPosition::RotationRad(2.0),
                    LimitDirection::Increasing,
                )
                .unwrap(),
            }],
        )
        .unwrap();
        let switch = Arc::new(std::sync::Mutex::new(Vec::new()));
        sat.controller = Box::new(ReleaseFrom {
            from: 3.0,
            command,
            switch: Arc::clone(&switch),
        });
        let ran = advance_controlled(
            &mut sat,
            0.0,
            12.0,
            &params_with(crate::cli::IntegratorChoice::Rk4, 1.0, 1e-9),
        )
        .map(|_| ());
        let seen = switch.lock().expect("no panics in these tests").clone();
        (sat, seen, ran)
    }

    fn release(line: &str) -> Command {
        Command::discrete(vec![orts::plugin::DiscreteLine::new(line, true)])
    }

    #[test]
    fn a_controller_sets_off_a_mechanism_and_sees_the_switch_close() {
        let (sat, switch, ran) = run_with_wing(release("wing.release"), None);
        ran.unwrap();
        // High at 3 s and at every tick after it; only the first one counts.
        let wing = &sat.joint_devices.mechanisms()[0].ramp;
        assert_eq!(wing.triggered_at(), Some(3.0));
        // The joint is there at 7 s, and the tick at that instant sees it.
        let closed: Vec<f64> = switch.iter().filter(|s| s.1).map(|s| s.0).collect();
        assert_eq!(closed, [7.0, 8.0, 9.0, 10.0, 11.0, 12.0]);
    }

    #[test]
    fn a_controller_sees_a_faulted_mechanism_as_a_switch_that_stays_open() {
        use orts::spacecraft::OneShotFault;
        for fault in [OneShotFault::NoRelease, OneShotFault::StuckAtRad(1.0)] {
            let (sat, switch, ran) = run_with_wing(release("wing.release"), Some(fault.clone()));
            ran.unwrap();
            assert_eq!(switch.len(), 12);
            assert!(switch.iter().all(|s| !s.1), "{fault:?}: {switch:?}");
            assert!(
                sat.joint_devices.mechanisms()[0].ramp.is_faulted_at(12.0),
                "{fault:?}"
            );
        }
    }

    #[test]
    fn a_line_that_is_wired_to_nothing_stops_the_run_and_takes_no_command() {
        let command = Command {
            mtq: Some(orts::plugin::MtqCommand::Moments(vec![1.0])),
            ..release("wing.relaese")
        };
        let (sat, _, ran) = run_with_wing(command, None);
        let error = ran.unwrap_err();
        assert!(
            error.contains("t=3.000") && error.contains("\"wing.relaese\""),
            "{error}"
        );
        assert!(!sat.actuators.has_mtq_command());
    }

    /// One throttle for two thrusters is refused.
    #[test]
    fn a_command_an_actuator_refuses_sets_off_no_mechanism() {
        let command = Command {
            thruster: Some(orts::plugin::ThrusterCommand::Throttles(vec![1.0])),
            ..release("wing.release")
        };
        let (sat, _, ran) = run_with_wing(command, None);
        let error = ran.unwrap_err();
        assert!(error.contains("thruster count (2)"), "{error}");
        assert_eq!(sat.joint_devices.mechanisms()[0].ramp.triggered_at(), None);
    }

    /// The satellite from `satellite_with`, moved to 110 km and dropped
    /// straight down at 1 km/s: it crosses Earth's `atmosphere_altitude`
    /// (100 km, the Kármán line) about ten seconds later.
    fn falling_satellite(period: f64) -> (ControlledSatellite, Arc<std::sync::Mutex<Vec<f64>>>) {
        let (mut sat, ticks) = satellite_with(period, 0.0);
        let r = KnownBody::Earth.properties().radius + 110.0;
        sat.state.plant.orbit = orts::orbital::OrbitalState::new(
            Vector3::new(r, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
        );
        (sat, ticks)
    }

    /// The search the caller chose reaches this path.
    ///
    /// Not through the state it ends on: the total is conserved, so the body's
    /// rate follows from the wheel's momentum whenever the bound was located,
    /// and the wheel is on its bound by the end of the span either way. What
    /// the tolerance decides is the instant in between, which this path
    /// reports to nobody. So the forwarding is shown the other way round —
    /// with a search no walk accepts, which fails only if it arrives.
    #[test]
    fn the_search_the_caller_chose_reaches_the_controlled_path() {
        use orts::spacecraft::{ReactionWheelAssembly, RwCommand};

        let saturating = || {
            let (mut sat, _ticks) = satellite_with(1000.0, 0.0);
            let mut rw = ReactionWheelAssembly::three_axis(0.01, 0.53, 0.1);
            rw.command = RwCommand::Torques(rw.core().allocate(&Vector3::new(0.0, 0.0, 0.1)));
            sat.dynamics = std::mem::replace(
                &mut sat.dynamics,
                orts::spacecraft::SpacecraftDynamics::new(
                    arika::body::KnownBody::Earth.properties().mu,
                    Box::new(orts::orbital::gravity::PointMass) as Box<dyn GravityField>,
                    nalgebra::Matrix3::identity(),
                ),
            )
            .with_effector(rw);
            sat.state = sat
                .dynamics
                .initial_augmented_state(sat.state.plant.clone());
            sat
        };
        let walk = |search: RootSearch| {
            propagate_controlled(
                &mut saturating(),
                0.0,
                20.0,
                &IntegratorConfig::Rk4 { dt: 0.25 },
                search,
                &|_: f64, _: &AugmentedState<SpacecraftState>| ControlFlow::Continue(()),
            )
        };

        assert!(walk(RootSearch::default()).is_ok(), "the default walks");

        // A width no bisection reaches. `validate_root_t_tolerance` refuses it
        // at config time; a state assembled by hand can still carry it, and
        // the walk is where it stops.
        let err = walk(RootSearch {
            t_tolerance: 0.0,
            ..RootSearch::default()
        })
        .expect_err("a search no walk accepts is refused where the walk starts");
        assert!(
            err.contains("tolerance"),
            "the error names what it could not use: {err}"
        );
    }

    /// The controlled path walks with the boundaries the effectors declare, so
    /// a wheel that saturates inside a span is held at its limit and what it
    /// stops taking stays with the spacecraft. Stepping without that handling
    /// would carry the wheel past its limit for the rest of the span, and the
    /// body would keep the reaction.
    #[test]
    fn a_saturating_wheel_is_held_on_the_controlled_path() {
        use orts::spacecraft::{ReactionWheelAssembly, RwCommand};

        const MAX_MOMENTUM: f64 = 0.53;
        const MAX_TORQUE: f64 = 0.1;
        const BODY_INERTIA: f64 = 10.0;

        // The z wheel takes a torque about z alone, and reaches its limit at
        // t = 5.3 s: between the ticks of the 0.25 s grid below.
        let (mut sat, _ticks) = satellite_with(1000.0, 0.0);
        let mut rw = ReactionWheelAssembly::three_axis(0.01, MAX_MOMENTUM, MAX_TORQUE);
        rw.command = RwCommand::Torques(rw.core().allocate(&Vector3::new(0.0, 0.0, MAX_TORQUE)));
        sat.dynamics = std::mem::replace(
            &mut sat.dynamics,
            orts::spacecraft::SpacecraftDynamics::new(
                arika::body::KnownBody::Earth.properties().mu,
                Box::new(orts::orbital::gravity::PointMass) as Box<dyn GravityField>,
                nalgebra::Matrix3::identity(),
            ),
        )
        .with_effector(rw);
        sat.state = sat
            .dynamics
            .initial_augmented_state(sat.state.plant.clone());

        // Body-frame total: the body's own plus the three wheels', which spin
        // about x, y and z. With an isotropic inertia and one axis driven, the
        // vector itself is constant.
        let total = |state: &AugmentedState<SpacecraftState>| {
            BODY_INERTIA * state.plant.attitude.angular_velocity
                + Vector3::new(state.aux[0], state.aux[1], state.aux[2])
        };
        let started_with = total(&sat.state);

        propagate_controlled(
            &mut sat,
            0.0,
            20.0,
            &IntegratorConfig::Rk4 { dt: 0.25 },
            RootSearch::default(),
            &|_: f64, _: &AugmentedState<SpacecraftState>| ControlFlow::Continue(()),
        )
        .expect("the span is finite");

        assert!(
            (sat.state.aux[2] + MAX_MOMENTUM).abs() < 1e-6,
            "the z wheel ends held at its lower bound, not at {}",
            sat.state.aux[2]
        );
        let lost = (total(&sat.state) - started_with).magnitude();
        assert!(
            lost < 1e-9,
            "{lost:.3e} N·m·s of the body-frame total went missing"
        );
    }

    #[test]
    fn every_integrator_stops_a_falling_satellite() {
        // The line is crossed after 9 s. Rk4 is asked at each step of 1 s, and
        // the adaptive pair at the multiples of `EVENT_SAMPLE_INTERVAL_S`.
        let expected_t = 10.0;
        for integrator in [
            crate::cli::IntegratorChoice::Rk4,
            crate::cli::IntegratorChoice::Dp45,
            crate::cli::IntegratorChoice::Dop853,
        ] {
            let params = params_with(integrator, 1.0, 1e-9);
            let (mut sat, ticks) = falling_satellite(5.0);
            let term = advance_controlled(&mut sat, 0.0, 60.0, &params)
                .expect("the span is finite everywhere")
                .unwrap_or_else(|| panic!("{integrator:?} propagated past the Kármán line"));

            assert!(
                term.reason.contains("atmospheric entry"),
                "{integrator:?}: {}",
                term.reason
            );
            assert!(
                (term.t - expected_t).abs() < 1e-9,
                "{integrator:?} stopped at {} s, expected {expected_t}",
                term.t
            );
            assert_eq!(sat.state_t, term.t, "{integrator:?}: state and time agree");
            let alt =
                sat.state.plant.orbit.position().magnitude() - KnownBody::Earth.properties().radius;
            assert!(
                (0.0..100.0).contains(&alt),
                "{integrator:?} committed the state from {alt} km, which is not inside the atmosphere"
            );

            // A tick lands on 10 s, which is where all three stop: the
            // controller must not be called at an instant the satellite did not
            // reach.
            let ticks = ticks.lock().expect("no panics in these tests").clone();
            assert!(
                ticks.iter().all(|&tick| tick < term.t),
                "{integrator:?} ticked at or past the termination: {ticks:?}"
            );
        }
    }

    /// A controller that ticks once a day leaves the span to the integrator,
    /// whose steps are wider than the time spent below the Kármán line.
    #[test]
    fn an_entry_between_two_ticks_stops_the_satellite() {
        for integrator in [
            crate::cli::IntegratorChoice::Dp45,
            crate::cli::IntegratorChoice::Dop853,
        ] {
            let params = params_with(integrator, 10.0, 1e-9);
            let (mut sat, _) = falling_satellite(86_400.0);
            // Apoapsis of an orbit with its periapsis 97 km up.
            let props = KnownBody::Earth.properties();
            let (periapsis, e) = (props.radius + 97.0, 0.1);
            let apoapsis = periapsis * (1.0 + e) / (1.0 - e);
            let speed = (props.mu * (1.0 - e) / apoapsis).sqrt();
            sat.state.plant.orbit = orts::orbital::OrbitalState::new(
                Vector3::new(-apoapsis, 0.0, 0.0),
                Vector3::new(0.0, -speed, 0.0),
            );

            let term = advance_controlled(&mut sat, 0.0, 80_000.0, &params)
                .expect("the orbit is finite")
                .unwrap_or_else(|| panic!("{integrator:?} flew through the atmosphere"));
            assert!(
                term.t < 3_200.0,
                "{integrator:?} stopped at {} s, past the first periapsis",
                term.t
            );
            let alt = sat.state.plant.orbit.position().magnitude() - props.radius;
            assert!((97.0..100.0).contains(&alt), "{integrator:?}: {alt} km");
        }
    }

    #[test]
    fn an_event_in_a_middle_segment_leaves_the_later_ones_unrun() {
        use orts::spacecraft::{BurnWindow, ScheduledBurn, Thruster};

        // A burn window at [1, 3) cuts the span into [0,1), [1,3), [3,30].
        let (mut sat, _) = falling_satellite(100.0);
        sat.state.plant.orbit = orts::orbital::OrbitalState::new(
            Vector3::new(KnownBody::Earth.properties().radius + 110.0, 0.0, 0.0),
            Vector3::new(-6.0, 0.0, 0.0),
        );
        sat.dynamics = std::mem::replace(
            &mut sat.dynamics,
            orts::spacecraft::SpacecraftDynamics::new(
                arika::earth::MU,
                Box::new(orts::orbital::gravity::PointMass),
                nalgebra::Matrix3::identity(),
            ),
        )
        .with_model(
            Thruster::new(10.0, 300.0, Vector3::x()).with_profile(Box::new(ScheduledBurn {
                windows: vec![BurnWindow::full(1.0, 3.0)],
            })),
        );

        let params = params_with(crate::cli::IntegratorChoice::Rk4, 1.0, 1e-9);
        let term = advance_controlled(&mut sat, 0.0, 30.0, &params)
            .expect("the burn and the fall are finite")
            .expect("6 km/s down from 110 km crosses the line inside [1, 3)");

        assert!(term.t > 1.0 && term.t < 3.0, "stopped at {} s", term.t);
        assert_eq!(sat.state_t, term.t, "the committed time is the crossing's");
        let alt =
            sat.state.plant.orbit.position().magnitude() - KnownBody::Earth.properties().radius;
        assert!(
            (0.0..100.0).contains(&alt),
            "the state came from {alt} km, so a later segment ran"
        );
    }

    #[test]
    fn a_satellite_below_the_surface_stops_before_integrating() {
        let params = params_with(crate::cli::IntegratorChoice::Rk4, 1.0, 1e-9);
        let (mut sat, ticks) = falling_satellite(4.0);
        let inside = KnownBody::Earth.properties().radius * 0.5;
        sat.state.plant.orbit = orts::orbital::OrbitalState::new(
            Vector3::new(inside, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        );

        let term = advance_controlled(&mut sat, 0.0, 60.0, &params)
            .expect("no integration to fail")
            .expect("a state below the surface has already terminated");
        assert!(term.reason.contains("collision"), "{}", term.reason);
        assert_eq!(term.t, 0.0, "it stopped where the span started");
        assert_eq!(sat.state_t, 0.0, "nothing was propagated");
        assert!(
            ticks.lock().expect("no panics in these tests").is_empty(),
            "the controller ran for a satellite that never flew"
        );
    }

    #[test]
    fn a_terminated_satellite_is_not_advanced_again() {
        let params = params_with(crate::cli::IntegratorChoice::Rk4, 1.0, 1e-9);
        let (mut sat, ticks) = falling_satellite(4.0);
        advance_controlled(&mut sat, 0.0, 60.0, &params)
            .expect("integrates")
            .expect("stops");
        let state_t = sat.state_t;
        let position = *sat.state.plant.orbit.position();
        let ticks_before = ticks.lock().expect("no panics in these tests").len();

        let again = advance_controlled(&mut sat, 60.0, 120.0, &params).expect("integrates");
        assert!(again.is_none(), "a termination must be reported once");
        assert_eq!(sat.state_t, state_t, "the state stayed where it stopped");
        assert_eq!(*sat.state.plant.orbit.position(), position);
        assert_eq!(
            ticks.lock().expect("no panics in these tests").len(),
            ticks_before,
            "the controller ran after the satellite stopped"
        );
    }

    #[test]
    fn the_fleet_clock_ignores_terminated_satellites() {
        let (mut dead, _) = satellite_with(1.0, 0.0);
        dead.terminated = Some(Termination {
            t: 0.5,
            reason: "atmospheric entry".to_string(),
        });
        let (alive, _) = satellite_with(7.0, 0.0);
        // The dead satellite's next tick is at 1 s, the live one's at 7 s.
        assert_eq!(next_fleet_event_t(&[dead, alive], 100.0), 7.0);
    }

    /// A predicate that lets every state through: these tests are about the
    /// integration, not about when a satellite stops.
    fn never_ends(_t: f64, _s: &AugmentedState<SpacecraftState>) -> ControlFlow<String> {
        ControlFlow::Continue(())
    }

    /// A `SimParams` carrying just the fields the controlled loop reads.
    ///
    /// Built from the CLI defaults so it is the same shape a run gets, then
    /// overridden field by field.
    fn params_with(integrator: crate::cli::IntegratorChoice, dt: f64, tol: f64) -> SimParams {
        use clap::Parser;
        let args = crate::cli::SimArgs::parse_from(["orts"]);
        let mut params = SimParams::from_sim_args(&args, false).expect("default args are valid");
        // Without `--epoch` the default is the wall clock, which moves the
        // geomagnetic field a test's controller reads from run to run.
        params.epoch = Some(Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0));
        params.integrator = integrator;
        params.dt = dt;
        params.tolerances = utsuroi::Tolerances {
            atol: tol,
            rtol: tol,
        };
        params
    }

    /// Step one satellite the way a caller does — through the same function
    /// `serve` and `run` call, so an error in that loop fails these tests.
    fn advance(sat: &mut ControlledSatellite, from: f64, to: f64, params_dt: f64) {
        let params = params_with(crate::cli::IntegratorChoice::Rk4, params_dt, 1e-9);
        advance_controlled(sat, from, to, &params).expect("integrates and ticks");
    }

    /// A span shorter than the sample period does not tick the controller.
    ///
    /// This is the serve case: `stream_interval` cuts the timeline every
    /// 0.01 s while the controller asks for 0.1 s. The old loop called the
    /// controller once per cut with `dt = 0.01`, so a 10 Hz controller ran at
    /// 100 Hz and held each command for a tenth of the time it asked for.
    #[test]
    fn spans_shorter_than_the_period_do_not_tick_the_controller() {
        let (mut sat, ticks) = satellite_with(0.1, 0.0);

        // 1 s of sim time, cut into 0.01 s spans.
        let mut t = 0.0;
        for _ in 0..100 {
            advance(&mut sat, t, t + 0.01, 0.01);
            t += 0.01;
        }

        let seen = ticks.lock().unwrap().clone();
        assert_eq!(
            seen.len(),
            10,
            "10 Hz over 1 s is 10 ticks, got {} at {seen:?}",
            seen.len()
        );
        for (i, tick_t) in seen.iter().enumerate() {
            let expected = 0.1 * (i + 1) as f64;
            assert!(
                (tick_t - expected).abs() < 1e-9,
                "tick {i} at {tick_t}, expected {expected}"
            );
        }
    }

    /// Ticks stay on the controller's own phase across spans that do not
    /// divide it.
    ///
    /// 0.03 s spans never land on a 0.1 s tick, so every tick falls inside a
    /// span. Truncating the remainder instead of carrying it would drift the
    /// schedule.
    #[test]
    fn a_span_that_does_not_divide_the_period_keeps_the_phase() {
        let (mut sat, ticks) = satellite_with(0.1, 0.0);

        let mut t = 0.0;
        for _ in 0..10 {
            advance(&mut sat, t, t + 0.03, 0.01);
            t += 0.03;
        }
        // 0.3 s of sim time: ticks at 0.1, 0.2, 0.3.
        let seen = ticks.lock().unwrap().clone();
        assert_eq!(seen.len(), 3, "expected 3 ticks in 0.3 s, got {seen:?}");
        assert!((seen[2] - 0.3).abs() < 1e-9, "third tick at {}", seen[2]);
    }

    /// A satellite added mid-run takes its first tick one period after it
    /// enters, not one period after `t = 0`.
    ///
    /// Pins the phase rule, not the wiring: the fixture below anchors the
    /// schedule the same way `build_controlled_satellite` does, so a caller
    /// passing the wrong `start_t` would still pass here. Reaching the real
    /// builder needs a WASM plugin to construct the controller from.
    #[test]
    fn a_satellite_starting_late_phases_its_ticks_from_its_start() {
        let (sat, _) = satellite_with(0.1, 5.0);
        assert!(
            (sat.next_tick_t() - 5.1).abs() < 1e-9,
            "first tick at {}, expected 5.1",
            sat.next_tick_t()
        );
    }

    /// A span that stops just short of the next tick does not run it.
    ///
    /// The end of a run, or a stream flush that lands a hair before a tick,
    /// must leave that tick for the next span. Comparing with a tolerance —
    /// which a drifting `next_tick_t += period` needs — would fire it here and
    /// integrate past the boundary the caller asked for.
    #[test]
    fn a_span_ending_just_before_a_tick_does_not_run_it() {
        let (mut sat, ticks) = satellite_with(0.1, 0.0);

        advance(&mut sat, 0.0, 0.1 - 1e-10, 0.01);
        assert!(
            ticks.lock().unwrap().is_empty(),
            "a tick 1e-10 s past the span's end was run: {:?}",
            ticks.lock().unwrap()
        );

        // And it is still there for the span that does contain it.
        advance(&mut sat, 0.1 - 1e-10, 0.15, 0.01);
        let seen = ticks.lock().unwrap().clone();
        assert_eq!(seen.len(), 1, "the deferred tick should run next: {seen:?}");
        assert!((seen[0] - 0.1).abs() < 1e-12, "at {}", seen[0]);
    }

    /// Repeated ticks do not drift off the period.
    ///
    /// `tick_base_t + n · period` is one multiply; summing `period` a thousand
    /// times is not, and the accumulated error is what a boundary tolerance
    /// would have had to cover.
    #[test]
    fn the_thousandth_tick_is_still_on_the_period() {
        let (mut sat, ticks) = satellite_with(0.1, 0.0);
        advance(&mut sat, 0.0, 100.0, 1.0);

        let seen = ticks.lock().unwrap().clone();
        assert_eq!(seen.len(), 1000, "100 s at 10 Hz is 1000 ticks");
        assert_eq!(
            seen[999], 100.0,
            "the last tick should be exactly 100.0, got {}",
            seen[999]
        );
    }

    /// A period the sim clock cannot resolve is refused, not spun on.
    ///
    /// `validate_sample_period` accepts any positive finite period, and
    /// `5.0 + 1e-16 == 5.0`: a schedule anchored there would never advance and
    /// every loop waiting on the next tick would run forever.
    #[test]
    fn a_period_below_the_clock_resolution_is_rejected() {
        validate_tick_advances(5.0, 1e-16)
            .expect_err("a period that cannot move the clock must be refused");
        // Separates the first tick from the start, but not the ticks from each
        // other: `5.0 + 1*5e-16` and `5.0 + 2*5e-16` both round to
        // 5.000000000000001, so accepting it would tick twice at one instant.
        assert_ne!(5.0 + 5e-16, 5.0, "precondition: the first tick does move");
        assert_eq!(
            5.0 + 5e-16,
            5.0 + 2.0 * 5e-16,
            "precondition: the first two ticks land on the same f64"
        );
        validate_tick_advances(5.0, 5e-16)
            .expect_err("a period that cannot separate two ticks must be refused");
        // 0.75 ULP at 5.0: the first two ticks advance, and the third rounds
        // back onto the second. Sampling a fixed number of ticks would accept
        // this; requiring one ULP refuses it.
        let three_eps = 3.0 * f64::EPSILON;
        assert_ne!(5.0 + three_eps, 5.0, "precondition: tick 1 moves");
        assert_ne!(
            5.0 + 2.0 * three_eps,
            5.0 + three_eps,
            "precondition: tick 2 moves"
        );
        assert_eq!(
            5.0 + 3.0 * three_eps,
            5.0 + 2.0 * three_eps,
            "precondition: tick 3 lands back on tick 2"
        );
        validate_tick_advances(5.0, three_eps).expect_err("a period below one ULP must be refused");
        // One ULP exactly is the smallest period that keeps the ticks apart.
        validate_tick_advances(5.0, 5.0f64.next_up() - 5.0)
            .expect("one ULP separates every consecutive pair");
        // Just below a binade boundary the ULP doubles on the way up, so a
        // period equal to the anchor's own ULP is half of one above it.
        let below_eight = 8.0f64.next_down();
        let one_ulp_there = 8.0 - below_eight;
        assert_eq!(
            below_eight + one_ulp_there,
            below_eight + 2.0 * one_ulp_there,
            "precondition: ticks 1 and 2 both land on 8.0"
        );
        let err = validate_tick_advances(below_eight, one_ulp_there)
            .expect_err("a period that collides across the binade must be refused");
        // The message has to name the bound that failed: here the anchor's own
        // resolution is met and the first tick's is not.
        assert!(
            err.contains(&format!("{}", 8.0f64.next_up() - 8.0)),
            "the message should report the first tick's resolution: {err}"
        );
        // The same period is fine from zero, where it is representable.
        validate_tick_advances(0.0, 1e-16).expect("representable at t=0");
        validate_tick_advances(5.0, 0.1).expect("an ordinary period is fine");
    }

    /// The configured integrator is the one that runs the controlled loop.
    ///
    /// Each arm propagates one orbit of the same satellite with a requested step
    /// of a whole period. For `Rk4` that is the step, and a single step cannot
    /// follow the orbit; for the adaptive pair it is only the first guess, which
    /// the error control then subdivides. The reference is the same span under
    /// `Rk4` at 0.5 s, a step 11,000 times finer.
    ///
    /// The propagation runs through `advance_controlled`, the function `run` and
    /// `serve` both call, so what this measures is the whole path from
    /// `SimParams` to the integrator — not `propagate_controlled` alone.
    /// `propagate_controlled` used to take a bare `dt` and hardcode `Rk4`, and
    /// the selection was the caller's to make: `[integrator]` reached the
    /// orbit-only and spacecraft groups while the controlled callers passed
    /// `params.dt` on its own. Every arm then returned the coarse `Rk4` answer.
    #[test]
    fn the_configured_integrator_reaches_the_controlled_loop() {
        use crate::cli::IntegratorChoice;

        let period = 2.0
            * std::f64::consts::PI
            * (6778.0f64.powi(3) / arika::body::KnownBody::Earth.properties().mu).sqrt();
        let after_one_orbit = |choice: IntegratorChoice, dt: f64| {
            // A controller period past the span, so no tick interrupts it and
            // the integrator is the only thing under test.
            let (mut sat, _) = satellite_with(period * 2.0, 0.0);
            let params = params_with(choice, dt, 1e-10);
            advance_controlled(&mut sat, 0.0, period, &params).expect("integrates");
            *sat.state.plant.orbit.position()
        };

        let reference = after_one_orbit(IntegratorChoice::Rk4, 0.5);
        let coarse_rk4 = (after_one_orbit(IntegratorChoice::Rk4, period) - reference).norm();
        let dop853_pos = after_one_orbit(IntegratorChoice::Dop853, period);
        let dp45_pos = after_one_orbit(IntegratorChoice::Dp45, period);
        let dop853 = (dop853_pos - reference).norm();
        let dp45 = (dp45_pos - reference).norm();

        // Measured: one RK4 step over the period lands 5.95e4 km from the
        // reference, while DOP853 lands ~1.5e-6 km from it and DP45 ~4.7e-6 km
        // (both targeting tol = 1e-10 over r ≈ 6778 km).
        // The bound is 1 km, which both sides clear by five orders or more.
        assert!(
            coarse_rk4 > 1.0,
            "one RK4 step over a whole period cannot follow the orbit, \
             got {coarse_rk4:.3e} km from the reference"
        );
        assert!(
            dop853 < 1.0,
            "DOP853 subdivides the span, got {dop853:.3e} km from the reference"
        );
        assert!(
            dp45 < 1.0,
            "DP45 subdivides the span, got {dp45:.3e} km from the reference"
        );
        // The two adaptive arms are told apart, so serving one where the config
        // asked for the other fails here. With Hairer's composite norm (#410),
        // both solvers target the requested tolerance (~1e-6 km) rather than
        // DOP853 over-solving, and DOP853 still lands ~3× closer than DP45
        // (measured: 1.52e-6 km vs 4.69e-6 km) at a distinct final position.
        assert!(
            (dop853_pos - dp45_pos).norm() > 1e-7 && dop853 < dp45,
            "DOP853 and DP45 should be distinct and DOP853 tighter than DP45: \
             {dop853:.3e} km against {dp45:.3e} km"
        );
    }

    /// Two controllers at different rates each run at their own.
    ///
    /// `orts run` used to drive the fleet on the shortest period, so the 1.0 s
    /// controller here was called every 0.1 s — the very case the streams path
    /// rejects outright rather than mis-simulate.
    #[test]
    fn a_mixed_rate_fleet_ticks_each_controller_at_its_own_period() {
        let (fast, fast_ticks) = satellite_with(0.1, 0.0);
        let (slow, slow_ticks) = satellite_with(1.0, 0.0);

        // The event times come from the same function the run loop calls, so
        // an error in that choice fails this test.
        let mut fleet = vec![fast, slow];
        let mut t = 0.0;
        while t < 1.0 - 1e-12 {
            let next_t = next_fleet_event_t(&fleet, 1.0);
            for sat in &mut fleet {
                propagate_controlled(
                    sat,
                    t,
                    next_t,
                    &IntegratorConfig::Rk4 { dt: 0.01 },
                    RootSearch::default(),
                    &never_ends,
                )
                .expect("integrates");
                if sat.tick_due_at(next_t) {
                    tick_controller(sat, next_t, None).expect("ticks");
                }
            }
            t = next_t;
        }

        assert_eq!(
            fast_ticks.lock().unwrap().len(),
            10,
            "the 0.1 s controller should tick 10 times in 1 s"
        );
        let slow_seen = slow_ticks.lock().unwrap().clone();
        assert_eq!(
            slow_seen.len(),
            1,
            "the 1.0 s controller should tick once in 1 s, got {slow_seen:?}"
        );
        assert!((slow_seen[0] - 1.0).abs() < 1e-9, "at {}", slow_seen[0]);
    }

    /// A satellite at `position`, its body axes aligned with the inertial ones.
    fn state_at(position: nalgebra::Vector3<f64>) -> orts::spacecraft::SpacecraftState {
        SpacecraftState {
            orbit: orts::orbital::OrbitalState::new(
                position,
                nalgebra::Vector3::new(0.0, 3.0, 0.0),
            ),
            attitude: orts::attitude::AttitudeState {
                quaternion: nalgebra::Vector4::new(1.0, 0.0, 0.0, 0.0),
                angular_velocity: nalgebra::Vector3::zeros(),
            },
            mass: 100.0,
        }
    }

    fn sun_direction_read_by(
        bundle: &mut SensorBundle,
        state: &orts::spacecraft::SpacecraftState,
        epoch: &Epoch,
    ) -> Option<nalgebra::Vector3<f64>> {
        match bundle.sun_sensors[0].measure(0.0, state, epoch) {
            orts::plugin::SunSensorOutput::Fine { direction, .. } => {
                direction.map(|d| d.into_inner().into_inner())
            }
            other => panic!("the CLI builds a fine sensor, got {other:?}"),
        }
    }

    fn angle_deg(a: &nalgebra::Vector3<f64>, b: &nalgebra::Vector3<f64>) -> f64 {
        a.normalize()
            .dot(&b.normalize())
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees()
    }

    /// The CLI's sun sensor reads the Sun from the central body.
    ///
    /// `SunSensor::for_body`'s own tests pass whichever way this line is
    /// wired, so a regression to `SunSensor::new()` — Earth's Sun, no shadow —
    /// would go unnoticed. Both halves are measured on 2026-03-20, when Mars'
    /// Sun direction is 152.8° from Earth's.
    #[test]
    fn the_cli_sun_sensor_reads_the_sun_from_the_central_body() {
        let epoch = Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0);
        let mars_sun = arika::sun::sun_position_from_body(KnownBody::Mars, &epoch.to_tdb())
            .expect("Mars has a Sun ephemeris")
            .into_inner();
        let earth_sun = arika::sun::sun_position_eci(&epoch.to_tdb()).into_inner();

        // 20 000 km sunward of Mars, so nothing eclipses the satellite and the
        // direction to Mars' Sun is parallel to `mars_sun`.
        let sunward_of_mars = state_at(mars_sun.normalize() * 20_000.0);
        let mut on_mars = build_sensor_bundle(
            Some(&[SensorConfig::Kind(SensorChoice::SunSensor)]),
            KnownBody::Mars,
            "sat-test",
        )
        .expect("Mars has a Sun ephemeris");
        let read = sun_direction_read_by(&mut on_mars, &sunward_of_mars, &epoch)
            .expect("sunward of Mars, so lit");
        assert!(
            angle_deg(&read, &mars_sun) < 1.0e-4,
            "the reading follows Mars' Sun: {:.6}° away",
            angle_deg(&read, &mars_sun)
        );
        // What the geocentric wiring would have read instead.
        assert!(
            angle_deg(&read, &earth_sun) > 150.0,
            "Earth's Sun is nowhere near it: {:.3}°",
            angle_deg(&read, &earth_sun)
        );

        // On Earth the same wiring carries Earth's conical shadow, so a
        // satellite directly behind the Earth reads no direction at all.
        let behind_earth = state_at(-earth_sun.normalize() * 7000.0);
        let mut on_earth = build_sensor_bundle(
            Some(&[SensorConfig::Kind(SensorChoice::SunSensor)]),
            KnownBody::Earth,
            "sat-test",
        )
        .expect("Earth has a Sun ephemeris");
        assert!(
            sun_direction_read_by(&mut on_earth, &behind_earth, &epoch).is_none(),
            "eclipsed, so the sensor reports no Sun direction"
        );
    }

    /// A magnetometer on a body with no field model reads zero.
    ///
    /// `Igrf` and `TiltedDipole` are Earth's, and they are the only field
    /// models there are. The device is still built — the same spacecraft
    /// definition can be pointed at any body — and reads zero there instead of
    /// reporting a field the body does not have.
    #[test]
    fn a_magnetometer_reads_zero_where_no_field_is_modelled() {
        let epoch = Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0);
        let state = state_at(nalgebra::Vector3::new(7000.0, 0.0, 0.0));

        for body in [KnownBody::Mars, KnownBody::Moon, KnownBody::Sun] {
            let mut bundle = build_sensor_bundle(
                Some(&[SensorConfig::Kind(SensorChoice::Magnetometer)]),
                body,
                "sat-test",
            )
            .unwrap_or_else(|e| panic!("{body:?} builds a magnetometer: {e}"));
            let reading = bundle.magnetometers[0]
                .measure(0.0, &state, &epoch, &OnboardMagneticSources::none())
                .into_inner()
                .into_inner();
            assert_eq!(
                reading,
                nalgebra::Vector3::zeros(),
                "{body:?} has no field model, so the reading is zero"
            );
        }

        let mut on_earth = build_sensor_bundle(
            Some(&[SensorConfig::Kind(SensorChoice::Magnetometer)]),
            KnownBody::Earth,
            "sat-test",
        )
        .expect("Earth's field is modelled");
        let earth_reading = on_earth.magnetometers[0]
            .measure(0.0, &state, &epoch, &OnboardMagneticSources::none())
            .into_inner()
            .into_inner();
        assert!(
            earth_reading.norm() > 0.0,
            "Earth's field is modelled, so the reading is not zero: {earth_reading:?}"
        );

        // A sensor that needs no field is unaffected whatever the body is.
        assert!(
            build_sensor_bundle(
                Some(&[SensorConfig::Kind(SensorChoice::Gyroscope)]),
                KnownBody::Mars,
                "sat-test"
            )
            .is_ok(),
            "a gyroscope needs no field"
        );
    }

    /// The field a magnetorquer gets is decided by its body, on both paths.
    ///
    /// `mtq_for_body` is what the initial build and the per-command rebuild
    /// both call, so this ties the body to the installed model rather than to a
    /// flag the test set itself. Measured through the torque the assembly
    /// reports for the same command: zero on Mars, non-zero on Earth.
    #[test]
    fn a_magnetorquer_takes_the_field_of_its_body_on_both_paths() {
        let command = MtqCommand::NormalizedMoments(vec![1.0, 0.0, 0.0]);

        // The state and dynamics are the same for both bodies; only the field
        // model differs, so the torque is what the choice decides.
        let torque_with = |model: Box<dyn orts::model::Model<SpacecraftState>>| -> f64 {
            let (mut sat, _ticks) = satellite_with(1.0, 0.0);
            sat.dynamics = sat
                .dynamics
                .with_epoch(Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0))
                .with_model(model);
            sat.dynamics
                .model_breakdown(0.0, &sat.state)
                .into_iter()
                .find(|(name, _)| *name == "mtq_assembly")
                .expect("the assembly is installed")
                .1
                .torque_body
                .inner()
                .norm()
        };

        assert_eq!(
            torque_with(mtq_for_body(
                KnownBody::Mars,
                &orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
                Some(&command),
                None
            )),
            0.0,
            "Mars has no field model, so a commanded magnetorquer makes no torque"
        );
        assert!(
            torque_with(mtq_for_body(
                KnownBody::Earth,
                &orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
                Some(&command),
                None
            )) > 0.0,
            "Earth's field is modelled, so the same command makes torque"
        );
    }

    /// The rebuild does not warn again.
    ///
    /// `apply_held_commands` rebuilds the assembly on every tick that carries a
    /// command, and a held command persists, so a warning inside that path
    /// would repeat for the whole run. Measured through the counter beside
    /// `warn_no_field_model`: ten rebuilds add nothing to it.
    #[test]
    fn rebuilding_a_commanded_magnetorquer_does_not_warn_again() {
        let (mut sat, _ticks) = satellite_with(1.0, 0.0);
        sat.body = KnownBody::Mars;
        sat.mtq = Some(orts::spacecraft::MtqMomentDrive::new(
            orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
            0.0,
        ));
        sat.dynamics = sat
            .dynamics
            .with_epoch(Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0))
            .with_model(mtq_for_body(
                sat.body,
                &orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
                None,
                None,
            ));
        sat.actuators
            .apply(&Command::mtq_normalized(vec![1.0, 0.0, 0.0]))
            .expect("three moments for three MTQs");

        let before = FIELD_WARNINGS.with(|n| n.get());
        for _ in 0..10 {
            apply_held_commands(&mut sat, 0.0).expect("the command length matches the MTQ count");
        }
        assert_eq!(
            FIELD_WARNINGS.with(|n| n.get()),
            before,
            "the rebuild is silent; the warning belongs where the device is built"
        );
    }

    /// The telemetry at a tick is what the controller received there: the
    /// sensors evaluated again give the same noisy reading. Between ticks it is
    /// a reading the controller never got, and the geomagnetic field beside it
    /// is the one without the noise.
    #[test]
    fn telemetry_at_a_tick_is_what_the_controller_received() {
        use orts::sensor::noise::GaussianNoise;

        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (mut sat, _ticks) = satellite_with(1.0, 0.0);
        sat.controller = Box::new(MagnetometerRecorder {
            script: Default::default(),
            readings: Arc::clone(&readings),
            period: 1.0,
        });
        let field = orts::magnetic::igrf_field_for_body(sat.body);
        sat.sensors.magnetometers = vec![
            Magnetometer::new(Arc::clone(&field)).with_noise(GaussianNoise::isotropic(1e-7, 42)),
        ];
        sat.geomagnetic_truth = Some(Magnetometer::new(field));

        // The epoch the ticks were taken at, which the telemetry has to use too.
        let params = params_with(crate::cli::IntegratorChoice::Rk4, 0.1, 1e-9);
        advance_controlled(&mut sat, 0.0, 3.0, &params).expect("integrates and ticks");
        let epoch = params.epoch.as_ref();

        let seen = readings.lock().unwrap().clone();
        assert_eq!(seen.len(), 3);
        let at_tick = sat
            .magnetometer_telemetry(3.0, epoch)
            .expect("a magnetometer is mounted");
        assert_eq!(at_tick.readings, vec![seen[2]]);
        let noise = (at_tick.readings[0]
            - at_tick
                .geomagnetic_field_body
                .expect("Earth's field is modelled"))
        .norm();
        assert!(noise > 0.0 && noise < 1e-6, "the noise alone: {noise:e}");
        assert_eq!(sat.magnetometer_telemetry(3.0, epoch), Some(at_tick));
    }

    /// The geomagnetic field is recorded with or without a magnetometer,
    /// wherever there is a field model; with neither there is nothing.
    #[test]
    fn a_satellite_without_a_magnetometer_records_only_the_field() {
        let (mut sat, _ticks) = satellite_with(1.0, 0.0);
        sat.geomagnetic_truth = crate::sim::telemetry::geomagnetic_truth_for(KnownBody::Earth);
        let m = sat
            .magnetometer_telemetry(0.0, None)
            .expect("Earth's field is recorded");
        assert!(m.readings.is_empty());
        assert!(m.geomagnetic_field_body.is_some_and(|b| b.norm() > 1e-5));

        sat.geomagnetic_truth = crate::sim::telemetry::geomagnetic_truth_for(KnownBody::Mars);
        assert!(sat.geomagnetic_truth.is_none(), "Mars has no field model");
        assert_eq!(sat.magnetometer_telemetry(0.0, None), None);
    }

    /// The configured residual field reaches the magnetometer: on Mars, with
    /// no ambient field, it is the whole reading.
    #[test]
    fn the_magnetometer_reads_its_configured_residual_field() {
        let b_res = [1e-7, -2e-7, 3e-7];
        let mut bundle = build_sensor_bundle(
            Some(&[SensorConfig::Detailed(
                crate::config::DetailedSensorConfig::Magnetometer {
                    mtq_coupling: None,
                    residual_field: Some(b_res),
                },
            )]),
            KnownBody::Mars,
            "sat-test",
        )
        .expect("a magnetometer builds on Mars");
        let reading = bundle.magnetometers[0]
            .measure(
                0.0,
                &state_at(nalgebra::Vector3::new(7000.0, 0.0, 0.0)),
                &Epoch::j2000(),
                &OnboardMagneticSources::none(),
            )
            .into_inner()
            .into_inner();
        assert_eq!(reading, Vector3::from(b_res));
    }

    /// A controller that records the first magnetometer's reading at every
    /// tick and returns the next MTQ command from a script.
    struct MagnetometerRecorder {
        script: std::collections::VecDeque<Command>,
        readings: Arc<std::sync::Mutex<Vec<Vector3<f64>>>>,
        /// Controller period [s].
        period: f64,
    }

    impl PluginController for MagnetometerRecorder {
        fn name(&self) -> &str {
            "magnetometer-recorder"
        }
        fn sample_period(&self) -> f64 {
            self.period
        }
        fn update(&mut self, input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
            self.readings
                .lock()
                .expect("no panics in these tests")
                .push(input.sensors.magnetometers[0].into_inner().into_inner());
            Ok(self.script.pop_front())
        }
    }

    /// The magnetometer reads the rods' field from the command held over the
    /// interval that ends at the tick: the command a tick returns shows up at
    /// the next one, and before any command the rods are off.
    ///
    /// On Mars, where no ambient field is modelled, so the reading is the
    /// rods' field alone.
    #[test]
    fn the_magnetometer_reads_the_mtq_command_held_up_to_the_tick() {
        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (mut sat, _ticks) = satellite_with(1.0, 0.0);
        sat.controller = Box::new(MagnetometerRecorder {
            script: [
                Command::mtq_normalized(vec![1.0, 0.0, 0.0]),
                Command::mtq_normalized(vec![0.0, -0.5, 0.0]),
            ]
            .into(),
            readings: Arc::clone(&readings),
            period: 1.0,
        });
        sat.body = KnownBody::Mars;
        sat.mtq = Some(orts::spacecraft::MtqMomentDrive::new(
            orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
            0.0,
        ));
        sat.dynamics = sat.dynamics.with_model(mtq_for_body(
            sat.body,
            &orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
            None,
            None,
        ));
        let rows = [[1e-6, 0.0, 0.0], [0.0, 2e-6, 0.0], [0.0, 0.0, 3e-6]];
        sat.sensors = build_sensor_bundle(
            Some(&[SensorConfig::Detailed(
                crate::config::DetailedSensorConfig::Magnetometer {
                    mtq_coupling: Some(rows.to_vec()),
                    residual_field: None,
                },
            )]),
            sat.body,
            "sat-test",
        )
        .expect("a magnetometer builds on Mars");

        advance(&mut sat, 0.0, 3.0, 0.1);

        let seen = readings.lock().unwrap().clone();
        assert_eq!(
            seen,
            vec![
                Vector3::zeros(),
                Vector3::new(1e-6 * 10.0, 0.0, 0.0),
                Vector3::new(0.0, 2e-6 * -5.0, 0.0),
            ],
            "tick 1 has no command yet; ticks 2 and 3 read the previous tick's"
        );
    }

    /// A satellite whose three 10 A·m² rods keep `remanence` after a full
    /// drive, with a magnetometer coupled to the x rod by 1 µT/(A·m²), driven
    /// by `script` about `body`.
    fn remanent_satellite(
        body: KnownBody,
        remanence: Option<f64>,
        script: Vec<Command>,
        readings: &Arc<std::sync::Mutex<Vec<Vector3<f64>>>>,
    ) -> ControlledSatellite {
        responding_satellite(body, remanence, 0.0, 1.0, script, readings)
    }

    /// As [`remanent_satellite`], with the rods responding with time constant
    /// `time_constant` [s] and the controller ticking every `period` [s].
    fn responding_satellite(
        body: KnownBody,
        remanence: Option<f64>,
        time_constant: f64,
        period: f64,
        script: Vec<Command>,
        readings: &Arc<std::sync::Mutex<Vec<Vector3<f64>>>>,
    ) -> ControlledSatellite {
        let (mut sat, _ticks) = satellite_with(period, 0.0);
        sat.controller = Box::new(MagnetometerRecorder {
            script: script.into(),
            readings: Arc::clone(readings),
            period,
        });
        sat.body = body;
        let core = orts::spacecraft::MtqAssemblyCore::three_axis(10.0);
        // The MTQ model makes no torque without an epoch to evaluate the field at.
        sat.dynamics = sat
            .dynamics
            .with_epoch(Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0))
            .with_model(mtq_for_body(sat.body, &core, None, None));
        let mut drive = orts::spacecraft::MtqMomentDrive::new(core.clone(), 0.0)
            .with_time_constant(time_constant);
        if let Some(m_r) = remanence {
            drive = drive.with_remanence_plays(vec![
                orts::spacecraft::RemanencePlay::from_residual_moment(m_r);
                3
            ]);
        }
        sat.mtq = Some(drive);
        sat.sensors = build_sensor_bundle(
            Some(&[SensorConfig::Detailed(
                crate::config::DetailedSensorConfig::Magnetometer {
                    mtq_coupling: Some(vec![[1e-6, 0.0, 0.0], [0.0; 3], [0.0; 3]]),
                    residual_field: None,
                },
            )]),
            sat.body,
            "sat-test",
        )
        .expect("a magnetometer builds");
        sat
    }

    /// After a full drive the x rod is switched off: from the next tick on,
    /// the magnetometer reads the remanence the core keeps, and keeps reading
    /// it while the rod stays off.
    ///
    /// On Mars, so the reading is the rod's field alone.
    #[test]
    fn the_magnetometer_reads_the_remanence_a_switched_off_rod_keeps() {
        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut sat = remanent_satellite(
            KnownBody::Mars,
            Some(0.06),
            vec![
                Command::mtq_normalized(vec![1.0, 0.0, 0.0]),
                Command::mtq_normalized(vec![0.0, 0.0, 0.0]),
            ],
            &readings,
        );

        advance(&mut sat, 0.0, 4.0, 0.1);

        let seen: Vec<f64> = readings.lock().unwrap().iter().map(|b| b.x).collect();
        let expected = [0.0, 1e-6 * 10.0, 1e-6 * 0.06, 1e-6 * 0.06];
        assert_eq!(seen.len(), expected.len());
        for (k, (got, want)) in seen.iter().zip(expected).enumerate() {
            assert!(
                (got - want).abs() < 1e-18,
                "tick {}: {got} vs {want}",
                k + 1
            );
        }
    }

    /// The switched-off rod's remanence also feels the geomagnetic field: the
    /// MTQ model's torque is r × B, perpendicular to the x rod, and is zero
    /// without a remanence.
    #[test]
    fn a_switched_off_rods_remanence_feels_a_torque() {
        let torque_after_off = |remanence| {
            let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
            let mut sat = remanent_satellite(
                KnownBody::Earth,
                remanence,
                vec![
                    Command::mtq_normalized(vec![1.0, 0.0, 0.0]),
                    Command::mtq_normalized(vec![0.0, 0.0, 0.0]),
                ],
                &readings,
            );
            advance(&mut sat, 0.0, 2.0, 0.1);
            let (_, loads) = sat
                .dynamics
                .model_breakdown(sat.state_t, &sat.state)
                .into_iter()
                .find(|(name, _)| *name == "mtq_assembly")
                .expect("the MTQ model is registered");
            loads.torque_body.into_inner()
        };
        let with = torque_after_off(Some(0.06));
        let without = torque_after_off(None);
        assert_eq!(without, Vector3::zeros(), "off without remanence");
        assert!(with.norm() > 0.0, "off with remanence: {with}");
        assert!(
            with.x.abs() <= 1e-12 * with.norm(),
            "r × B is perpendicular to the x rod: {with}"
        );
    }

    /// Time-shared reading: the x rod is commanded to full moment for 1 s, then
    /// switched off, and the controller reads every 0.1 s. With a 0.2 s time
    /// constant the drive reaches `d_off = 10 (1 - e^-5)` by the switch-off and
    /// then decays as `d = d_off e^{-(t - t_off) / τ}`; the core keeps
    /// `r = 0.06 (d_off / 10 - 1/2) / (1/2)` from it, and each reading is the
    /// moment at that tick, `d + r (1 - d / 10)`.
    ///
    /// On Mars, so the reading is the rod's field alone (1 µT per A·m²).
    #[test]
    fn after_switching_off_the_magnetometer_reads_the_rod_field_decay() {
        const TAU: f64 = 0.2;
        const PERIOD: f64 = 0.1;
        const REMANENCE: f64 = 0.06;
        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        // Ticks 1-10 return full x, tick 11 switches it off.
        let mut script = vec![Command::mtq_normalized(vec![1.0, 0.0, 0.0]); 10];
        script.push(Command::mtq_normalized(vec![0.0, 0.0, 0.0]));
        let mut sat = responding_satellite(
            KnownBody::Mars,
            Some(REMANENCE),
            TAU,
            PERIOD,
            script,
            &readings,
        );

        advance(&mut sat, 0.0, 2.05, 0.01);

        let seen: Vec<f64> = readings.lock().unwrap().iter().map(|b| b.x).collect();
        let tick_t = |k: usize| (k + 1) as f64 * PERIOD;
        // Switched on at tick 1, held through tick 10, off at tick 11.
        let (t_on, t_off) = (tick_t(0), tick_t(10));
        let d_off = 10.0 * (1.0 - (-(t_off - t_on) / TAU).exp());
        let r = REMANENCE * (d_off / 10.0 - 0.5) / 0.5;
        for (k, &got) in seen.iter().enumerate().skip(11) {
            let d = d_off * (-(tick_t(k) - t_off) / TAU).exp();
            let u = d + r * (1.0 - d / 10.0);
            assert!(
                (got - 1e-6 * u).abs() < 1e-15,
                "tick {}: {got} vs {}",
                k + 1,
                1e-6 * u
            );
        }
        assert!(seen.len() >= 20, "{} ticks", seen.len());
    }

    /// With a relaxation, the remanence the magnetometer reads after the
    /// switch-off falls tick by tick as `0.06 q(t - t_off)`, here
    /// `q = 1 - 0.5 (1 - e^{-Δt / 10 s})`, while the 0 command is reapplied at
    /// every tick.
    ///
    /// On Mars, so the reading is the rod's field alone (1 µT per A·m²).
    #[test]
    fn after_switching_off_the_magnetometer_reads_the_remanence_relax() {
        use orts::spacecraft::{MtqMomentDrive, RemanencePlay, RemanenceRelaxation};
        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut script = vec![Command::mtq_normalized(vec![1.0, 0.0, 0.0])];
        script.extend(vec![Command::mtq_normalized(vec![0.0, 0.0, 0.0]); 30]);
        let mut sat = remanent_satellite(KnownBody::Mars, None, script, &readings);
        let core = orts::spacecraft::MtqAssemblyCore::three_axis(10.0);
        sat.mtq = Some(
            MtqMomentDrive::new(core, 0.0)
                .with_remanence_plays(vec![RemanencePlay::from_residual_moment(0.06); 3])
                .with_relaxations(vec![
                    RemanenceRelaxation::new(vec![(0.5, 10.0)]),
                    RemanenceRelaxation::none(),
                    RemanenceRelaxation::none(),
                ]),
        );

        advance(&mut sat, 0.0, 30.0, 0.1);

        let seen: Vec<f64> = readings.lock().unwrap().iter().map(|b| b.x).collect();
        // Tick 1 (t = 1) drives full; tick 2 (t = 2) applies the 0 command.
        let t_off = 2.0;
        for (k, &got) in seen.iter().enumerate().skip(2) {
            let t = (k + 1) as f64;
            let q = 1.0 - 0.5 * (1.0 - (-(t - t_off) / 10.0).exp());
            assert!(
                (got - 1e-6 * 0.06 * q).abs() < 1e-15,
                "tick {}: {got} vs {}",
                k + 1,
                1e-6 * 0.06 * q
            );
        }
        assert!(seen.len() >= 25, "{} ticks", seen.len());
    }

    /// Telemetry between ticks reads the decaying field at its own time, not
    /// the field at the last tick: 0.05 s after the switch-off, e^-0.25 of
    /// the drive is left.
    #[test]
    fn telemetry_between_ticks_reads_the_decay_at_its_time() {
        const TAU: f64 = 0.2;
        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut script = vec![Command::mtq_normalized(vec![1.0, 0.0, 0.0]); 10];
        script.push(Command::mtq_normalized(vec![0.0, 0.0, 0.0]));
        let mut sat =
            responding_satellite(KnownBody::Mars, Some(0.06), TAU, 0.1, script, &readings);
        advance(&mut sat, 0.0, 1.15, 0.01);
        let drive = sat.mtq.as_ref().unwrap();
        let t_off = drive.profile().start_t();
        let d_off = drive.profile().drive_at(t_off)[0];
        let r = 0.06 * (d_off / 10.0 - 0.5) / 0.5;
        let t = sat.state_t;
        let d = d_off * (-(t - t_off) / TAU).exp();
        let expected = d + r * (1.0 - d / 10.0);
        let got = sat
            .magnetometer_telemetry(t, None)
            .expect("a magnetometer is mounted")
            .readings[0]
            .x;
        assert!(
            (got - 1e-6 * expected).abs() < 1e-15,
            "{got} vs {}",
            1e-6 * expected
        );
    }

    /// The MTQ torque follows the same decay: one time constant after the
    /// switch-off, e^-1 of the torque at it is left.
    #[test]
    fn after_switching_off_the_mtq_torque_decays_with_the_time_constant() {
        const TAU: f64 = 0.2;
        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut script = vec![Command::mtq_normalized(vec![1.0, 0.0, 0.0]); 10];
        script.push(Command::mtq_normalized(vec![0.0, 0.0, 0.0]));
        let mut sat = responding_satellite(KnownBody::Earth, None, TAU, 0.1, script, &readings);
        advance(&mut sat, 0.0, 1.15, 0.01);
        let t_off = sat.mtq.as_ref().unwrap().profile().start_t();
        let torque_at = |t: f64| {
            sat.dynamics
                .model_breakdown(t, &sat.state)
                .into_iter()
                .find(|(name, _)| *name == "mtq_assembly")
                .expect("the MTQ model is registered")
                .1
                .torque_body
                .inner()
                .norm()
        };
        let ratio = torque_at(t_off + TAU) / torque_at(t_off);
        // The field moves with the epoch over the 0.2 s too, by about 1e-6.
        assert!((ratio - (-1.0_f64).exp()).abs() < 1e-5, "{ratio}");
    }

    /// The drive a config builds carries every rod's settings: after a full
    /// drive and the 0 command, rod x (time constant 0.1 s, remanence 0.06,
    /// relaxing by half over 10 s) and rod y (no time constant, remanence
    /// 0.03, no relaxation) each follow their own.
    #[test]
    fn the_mtq_drive_takes_each_rods_settings_from_the_config() {
        let config: crate::config::SimConfig = toml::from_str(
            "[[satellites]]\n[satellites.orbit]\ntype = \"circular\"\naltitude = 500\n\
             [satellites.magnetorquers]\ntype = \"three_axis\"\nmax_moment = 10.0\n\
             rods = [\
               { time_constant = 0.1, remanence = 0.06, remanence_relaxation = [[10.0, 0.6], [1000.0, 0.5]] },\
               { remanence = 0.03 }, {}]\n",
        )
        .expect("parses");
        let mtq = config.satellites[0].mtq.as_ref().unwrap();
        let mut drive = mtq_drive_for(
            mtq,
            orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
            0.0,
        )
        .expect("builds");
        assert_eq!(drive.time_constants(), &[0.1, 0.0, 0.0]);
        drive.apply(0.0, &MtqCommand::Moments(vec![10.0; 3]));
        drive.apply(10.0, &MtqCommand::Moments(vec![0.0; 3]));
        let late = drive.moments_at(1e6);
        assert!(
            (late[0] - 0.06 * 0.5).abs() < 0.06 * 0.05,
            "x relaxed: {late:?}"
        );
        assert!((late[1] - 0.03).abs() < 1e-12, "y keeps its own: {late:?}");
        assert_eq!(late[2], 0.0, "z has none");
    }

    /// The warning goes by the rod with the shortest time constant, skipping
    /// rods with none: of 0, 0.1 s and 0.05 s it is rod 2 at 0.05 s.
    #[test]
    fn the_mtq_response_warning_picks_the_shortest_positive_time_constant() {
        assert_eq!(shortest_mtq_response(&[0.0, 0.1, 0.05]), Some((2, 0.05)));
        assert_eq!(
            shortest_mtq_response(&[0.2, 0.0, 0.2]),
            Some((0, 0.2)),
            "first of equals"
        );
        assert_eq!(shortest_mtq_response(&[0.0; 3]), None);
    }

    /// The relaxation warning fires for a rod whose shortest relaxation time
    /// constant is under 10 response time constants, not at 10 exactly, and
    /// never for a rod with no response or no relaxation.
    #[test]
    fn the_mtq_relaxation_warning_goes_by_the_shortest_term_of_each_rod() {
        use orts::spacecraft::RemanenceRelaxation;
        let relax = |terms: Vec<(f64, f64)>| RemanenceRelaxation::new(terms);
        let rods = [
            relax(vec![(0.2, 1000.0), (0.2, 0.99)]),
            relax(vec![(0.2, 0.01)]),
            RemanenceRelaxation::none(),
        ];
        assert_eq!(
            relaxation_within_mtq_response(&[0.1, 0.0, 0.1], &rods),
            Some((0, 0.1, 0.99))
        );
        let at_bound = [relax(vec![(0.2, 1.0)]), rods[1].clone(), rods[2].clone()];
        assert_eq!(
            relaxation_within_mtq_response(&[0.1, 0.0, 0.1], &at_bound),
            None
        );
    }

    /// The RK4 warning fires for a step longer than a fifth of the time
    /// constant, not at a fifth exactly, never with no response, and never for
    /// an adaptive integrator, whatever its initial step. The step is bounded
    /// by the controller period too: a long `--dt` cut every 1 ms is fine.
    #[test]
    fn the_mtq_response_warning_covers_only_coarse_rk4_steps() {
        let tau = 0.1;
        let rk4 = |dt| IntegratorConfig::Rk4 { dt };
        let slow = 10.0;
        assert_eq!(
            unresolved_mtq_response_step(&rk4(tau / 5.0), slow, tau),
            None
        );
        assert_eq!(
            unresolved_mtq_response_step(&rk4(0.021), slow, tau),
            Some(0.021)
        );
        assert_eq!(
            unresolved_mtq_response_step(&rk4(1.0), 0.001, tau),
            None,
            "1 ms ticks"
        );
        assert_eq!(
            unresolved_mtq_response_step(&rk4(1.0), 0.05, tau),
            Some(0.05)
        );
        assert_eq!(
            unresolved_mtq_response_step(&rk4(10.0), slow, 0.0),
            None,
            "no response"
        );
        let adaptive = IntegratorConfig::Dop853 {
            dt: 10.0,
            tolerances: utsuroi::Tolerances {
                atol: 1e-9,
                rtol: 1e-9,
            },
        };
        assert_eq!(unresolved_mtq_response_step(&adaptive, slow, tau), None);
    }

    /// A finite-difference B-dot controller that also records, at each tick,
    /// the command it returned and the one the true field alone would give.
    struct BdotWithTruth {
        gain: f64,
        max_moment: f64,
        truth: Magnetometer,
        prev: Option<(Vector3<f64>, Vector3<f64>)>,
        log: Arc<std::sync::Mutex<Vec<(Vector3<f64>, Vector3<f64>)>>>,
    }

    impl PluginController for BdotWithTruth {
        fn name(&self) -> &str {
            "bdot-with-truth"
        }
        fn sample_period(&self) -> f64 {
            1.0
        }
        fn update(&mut self, input: &TickInput<'_>) -> Result<Option<Command>, PluginError> {
            let read = input.sensors.magnetometers[0].into_inner().into_inner();
            let epoch = crate::sim::telemetry::sample_epoch(input.epoch, 0.0);
            let truth = self
                .truth
                .measure(
                    input.t,
                    input.spacecraft,
                    &epoch,
                    &OnboardMagneticSources::none(),
                )
                .into_inner()
                .into_inner();
            let Some((prev_read, prev_truth)) = self.prev.replace((read, truth)) else {
                return Ok(Some(Command::mtq(vec![0.0; 3])));
            };
            let clamp = |v: f64| v.clamp(-self.max_moment, self.max_moment);
            // The sample period is 1 s, so the difference is the rate.
            let command = (read - prev_read).map(|d| clamp(-self.gain * d));
            let ideal = -self.gain * (truth - prev_truth);
            self.log.lock().expect("no panics").push((command, ideal));
            Ok(Some(Command::mtq(command.iter().copied().collect())))
        }
    }

    /// B-dot on a magnetometer coupled to its own MTQ settles where the
    /// closed-form analysis of `u_k = sat(c_k - a (u_{k-1} - u_{k-2}))` says,
    /// with `c_k` the command the true field alone gives and `a = gain · K`
    /// the loop gain of the rod's own field:
    ///
    /// - on the x rod's axis (`a = +7.41`) the command locks to ±10 A·m², the
    ///   sign flipping every tick, so it averages to zero whatever `c_k` is;
    /// - beside the y and z rods (`a = -3.70`) it runs `+10, +10, c, -10, -10,
    ///   c`: two equal saturated ticks cancel in the difference, so the next
    ///   command is `c_k` itself, and a six-tick mean keeps `c / 3`.
    ///
    /// The geometry and gain of the bdot-finite-diff example, magnetometer
    /// 0.3 m along x from the rods.
    #[test]
    fn bdot_on_a_coupled_magnetometer_settles_into_the_analytic_cycles() {
        // Two epochs, a field apart: how long the commands take to lock into
        // the cycles depends on the field, the cycles themselves do not.
        for epoch in [
            Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0),
            Epoch::from_gregorian(2026, 10, 8, 7, 0, 0.0),
        ] {
            check_bdot_cycles_at(epoch);
        }
    }

    fn check_bdot_cycles_at(epoch: Epoch) {
        const GAIN: f64 = 1e6;
        const MAX_MOMENT: f64 = 10.0;
        // Ticks run past the latest lock-in, leaving at least this many to check.
        const RUN_TICKS: f64 = 90.0;
        const MIN_CHECKED_TICKS: usize = 40;
        // Point-dipole coupling 0.3 m away: on the axis 2 μ0/4π / d³, beside
        // it -μ0/4π / d³ [T per A·m²].
        let on_axis = 2.0 * 1e-7 / 0.3_f64.powi(3);
        let beside = -1e-7 / 0.3_f64.powi(3);

        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (mut sat, _ticks) = satellite_with(1.0, 0.0);
        let field = orts::magnetic::igrf_field_for_body(sat.body);
        sat.controller = Box::new(BdotWithTruth {
            gain: GAIN,
            max_moment: MAX_MOMENT,
            truth: Magnetometer::new(Arc::clone(&field)),
            prev: None,
            log: Arc::clone(&log),
        });
        let core = orts::spacecraft::MtqAssemblyCore::three_axis(MAX_MOMENT);
        sat.dynamics = sat
            .dynamics
            .with_model(mtq_for_body(sat.body, &core, None, None));
        sat.mtq = Some(orts::spacecraft::MtqMomentDrive::new(core, 0.0));
        sat.sensors.magnetometers =
            vec![
                Magnetometer::new(field).with_mtq_coupling(MtqCoupling::from_columns(vec![
                    Vector3::new(on_axis, 0.0, 0.0),
                    Vector3::new(0.0, beside, 0.0),
                    Vector3::new(0.0, 0.0, beside),
                ])),
            ];

        let mut params = params_with(crate::cli::IntegratorChoice::Rk4, 0.1, 1e-9);
        params.epoch = Some(epoch);
        advance_controlled(&mut sat, 0.0, RUN_TICKS, &params).expect("integrates and ticks");

        let log = log.lock().unwrap().clone();
        let ideal_max = log.iter().map(|(_, c)| c.amax()).fold(0.0, f64::max);
        assert!(
            ideal_max < 2.0,
            "{epoch:?}: the analysis needs |c| well inside the limit: {ideal_max}"
        );
        let series = |axis: usize| -> (Vec<f64>, Vec<f64>) {
            log.iter().map(|(m, c)| (m[axis], c[axis])).unzip()
        };

        // x: from the first saturated tick its successor flips, ±10 with the
        // sign flipping every tick to the end of the run.
        let (u, _) = series(0);
        let lock = (0..u.len() - 1)
            .find(|&k| u[k].abs() == MAX_MOMENT && u[k + 1] == -u[k])
            .expect("x locks into the ±10 cycle");
        assert!(
            u.len() - lock >= MIN_CHECKED_TICKS,
            "{epoch:?}: x locks at {lock}"
        );
        for k in lock..u.len() - 1 {
            assert_eq!(u[k].abs(), MAX_MOMENT, "{epoch:?}: x tick {k} is saturated");
            assert_eq!(u[k], -u[k + 1], "{epoch:?}: x flips at tick {k}");
        }

        // y and z: from the first pair of equal saturated ticks on, every
        // command off the limit is c_k itself, right after two equal saturated
        // ticks, every third tick.
        for axis in [1, 2] {
            let (u, c) = series(axis);
            let lock = (0..u.len() - 1)
                .find(|&k| u[k].abs() == MAX_MOMENT && u[k + 1] == u[k])
                .expect("the rod locks into the six-tick cycle");
            assert!(
                u.len() - lock >= MIN_CHECKED_TICKS,
                "{epoch:?}: axis {axis} locks at {lock}"
            );
            let mut unsaturated = Vec::new();
            for k in lock + 2..u.len() {
                if u[k].abs() < MAX_MOMENT {
                    unsaturated.push(k);
                    assert!(
                        (u[k] - c[k]).abs() < 1e-9,
                        "{epoch:?}: axis {axis} tick {k}: {} is not c = {}",
                        u[k],
                        c[k]
                    );
                    assert!(
                        u[k - 1] == u[k - 2] && u[k - 1].abs() == MAX_MOMENT,
                        "{epoch:?}: axis {axis} tick {k}: c follows two equal saturated ticks"
                    );
                }
            }
            assert!(
                unsaturated.len() > 10,
                "{epoch:?}: axis {axis}: {unsaturated:?}"
            );
            for gap in unsaturated.windows(2) {
                assert_eq!(
                    gap[1] - gap[0],
                    3,
                    "{epoch:?}: axis {axis}: c every third tick, {unsaturated:?}"
                );
            }
            // Six-tick means keep a third of the ideal command.
            for w in (lock..u.len() - 6).step_by(6) {
                let mean_u: f64 = u[w..w + 6].iter().sum::<f64>() / 6.0;
                let mean_c: f64 = c[w..w + 6].iter().sum::<f64>() / 6.0;
                assert!(
                    (mean_u - mean_c / 3.0).abs() < 0.05 * mean_c.abs().max(0.05),
                    "{epoch:?}: axis {axis} window {w}: mean {mean_u} vs c/3 = {}",
                    mean_c / 3.0
                );
            }
        }
    }

    /// Telemetry at a tick reads the rods' field from the command held up to
    /// it, as the controller did, though the tick has already applied the
    /// next one; between ticks it reads the command held then.
    ///
    /// On Mars, so the reading is the rods' field alone.
    #[test]
    fn telemetry_at_a_tick_reads_the_command_held_up_to_it() {
        let readings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (mut sat, _ticks) = satellite_with(1.0, 0.0);
        sat.controller = Box::new(MagnetometerRecorder {
            script: [
                Command::mtq_normalized(vec![1.0, 0.0, 0.0]),
                Command::mtq_normalized(vec![0.0, -0.5, 0.0]),
                Command::mtq_normalized(vec![0.0, 0.0, 1.0]),
            ]
            .into(),
            readings: Arc::clone(&readings),
            period: 1.0,
        });
        sat.body = KnownBody::Mars;
        let core = orts::spacecraft::MtqAssemblyCore::three_axis(10.0);
        sat.dynamics = sat
            .dynamics
            .with_model(mtq_for_body(sat.body, &core, None, None));
        sat.mtq = Some(orts::spacecraft::MtqMomentDrive::new(core, 0.0));
        let k = MtqCoupling::from_columns(vec![
            Vector3::new(1e-6, 0.0, 0.0),
            Vector3::new(0.0, 2e-6, 0.0),
            Vector3::new(0.0, 0.0, 3e-6),
        ]);
        let field = orts::magnetic::igrf_field_for_body(sat.body);
        sat.sensors.magnetometers =
            vec![Magnetometer::new(Arc::clone(&field)).with_mtq_coupling(k)];
        sat.geomagnetic_truth = Some(Magnetometer::new(field));

        advance(&mut sat, 0.0, 3.0, 0.1);
        let seen = readings.lock().unwrap().clone();
        let at_tick = sat
            .magnetometer_telemetry(3.0, None)
            .expect("a magnetometer");
        assert_eq!(at_tick.readings, vec![seen[2]], "what tick 3 read");
        assert_eq!(seen[2], Vector3::new(0.0, 2e-6 * -5.0, 0.0));

        advance(&mut sat, 3.0, 3.5, 0.1);
        let between = sat
            .magnetometer_telemetry(3.5, None)
            .expect("a magnetometer");
        assert_eq!(
            between.readings,
            vec![Vector3::new(0.0, 0.0, 3e-6 * 10.0)],
            "after tick 3, the command it returned"
        );
    }

    /// The rebuild after a command goes through the same factory.
    ///
    /// Measured: a satellite whose body has no field model keeps zero torque
    /// after `apply_held_commands` installs the command. Pointing the rebuild
    /// at Earth's field fails this.
    #[test]
    fn a_commanded_magnetorquer_keeps_the_field_of_its_body() {
        let (mut sat, _ticks) = satellite_with(1.0, 0.0);
        sat.body = KnownBody::Mars;
        sat.mtq = Some(orts::spacecraft::MtqMomentDrive::new(
            orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
            0.0,
        ));
        sat.dynamics = sat
            .dynamics
            .with_epoch(Epoch::from_gregorian(2026, 3, 20, 12, 0, 0.0))
            .with_model(mtq_for_body(
                sat.body,
                &orts::spacecraft::MtqAssemblyCore::three_axis(10.0),
                None,
                None,
            ));

        sat.actuators
            .apply(&Command::mtq_normalized(vec![1.0, 0.0, 0.0]))
            .expect("three moments for three MTQs");
        apply_held_commands(&mut sat, 0.0).expect("the command length matches the MTQ count");

        let torque = sat
            .dynamics
            .model_breakdown(0.0, &sat.state)
            .into_iter()
            .find(|(name, _)| *name == "mtq_assembly")
            .expect("the assembly is installed")
            .1
            .torque_body
            .inner()
            .norm();
        assert_eq!(
            torque, 0.0,
            "Mars has no field model, so the rebuilt assembly makes no torque"
        );
    }

    /// A magnetorquer on a body with no field model does not block the build.
    ///
    /// The assembly is built with `NoField` there, so its torque is `m × 0`.
    /// Built from a config, the way a user reaches it: the controller points at
    /// a path that does not exist and actuators are built first, so reaching
    /// the plugin error is what says the magnetorquer let the build through.
    #[test]
    fn a_magnetorquer_is_inert_where_no_field_is_modelled() {
        let config_for = |body: &str| -> crate::config::SimConfig {
            toml::from_str(&format!(
                r#"
dt = 1.0
body = "{body}"

[[satellites]]
[satellites.orbit]
type = "circular"
altitude = 400.0

[satellites.attitude]
inertia_diag = [10.0, 10.0, 10.0]
mass = 100.0

[satellites.magnetorquers]
type = "three_axis"
max_moment = 0.2

[satellites.controller]
type = "wasm"
path = "does-not-exist.wasm"
"#
            ))
            .expect("the config parses")
        };

        let build = |body: &str| {
            let config = config_for(body);
            let params = SimParams::from_config(&config).expect("valid test config");
            let spec = params.satellites[0].clone();
            #[cfg(feature = "plugin-wasm")]
            let mut cache =
                orts::plugin::wasm::WasmPluginCache::new().expect("a cache needs no plugin file");
            let mut ctx = ControlledBuildContext {
                params: &params,
                #[cfg(feature = "plugin-wasm")]
                wasm_cache: &mut cache,
                #[cfg(feature = "plugin-wasm")]
                plugin_backend: params.resolve_plugin_backend(),
            };
            build_controlled_satellite(&spec, None, 0.0, &mut ctx).map(|_| ())
        };

        // Every body reaches the plugin path, so no body is stopped by its
        // magnetorquer.
        for body in ["mars", "moon", "earth"] {
            let err = build(body).expect_err("the plugin path does not exist");
            assert!(
                !err.contains("magnetorquer"),
                "{body}: the magnetorquer should not stop the build: {err}"
            );
        }
    }

    /// The controlled loop stops a burn at the propellant floor, and the record
    /// says so.
    ///
    /// The wiring is the run's own: `install_thrusters` is what
    /// `build_controlled_satellite` calls, and this case calls it too, so a
    /// change there cannot leave the case green. (The builder itself needs a
    /// plugin guest, which a unit test cannot load — hence the seam.) The burn
    /// case above installs its thruster with `with_model` and has no pool at
    /// all, so nothing held this.
    ///
    /// 0.1 kg of propellant at 10 N and Isp 300 s lasts 29.4 s. The walk is
    /// given 60 s in 10 s steps, so the crossing falls inside a step.
    #[test]
    fn the_controlled_loop_stops_a_burn_at_the_propellant_floor() {
        use orts::spacecraft::G0;

        const THRUST_N: f64 = 10.0;
        const ISP_S: f64 = 300.0;
        const DRY_MASS: f64 = 500.0;
        const PROPELLANT: f64 = 0.1;

        let (mut sat, _) = satellite_with(1.0, 0.0);
        let bare = std::mem::replace(
            &mut sat.dynamics,
            orts::spacecraft::SpacecraftDynamics::new(
                arika::earth::MU,
                Box::new(orts::orbital::gravity::PointMass),
                nalgebra::Matrix3::identity(),
            ),
        );
        let specs = vec![ThrusterSpec::new(THRUST_N, ISP_S, Vector3::x())];
        sat.dynamics = install_thrusters(bare, specs.clone(), DRY_MASS);
        // An assembly fires what it is commanded to, and the loop takes that
        // from the actuators, replacing the model on every tick — so this is
        // also what holds `replace_model` putting the new assembly back in the
        // propulsion set rather than among the ordinary models.
        sat.thruster_specs = specs;
        sat.actuators
            .apply(&Command::thruster(vec![1.0]))
            .expect("one throttle for one thruster");
        // What a tick does with a held command; `propagate_controlled` on its
        // own only walks the span.
        apply_held_commands(&mut sat, 0.0).expect("one throttle for one thruster");
        // The fixture's state was built before the pool was registered, so it
        // carries no mode for it.
        sat.state = sat
            .dynamics
            .initial_augmented_state(orts::spacecraft::SpacecraftState {
                mass: DRY_MASS + PROPELLANT,
                ..sat.state.plant.clone()
            });

        propagate_controlled(
            &mut sat,
            0.0,
            60.0,
            &IntegratorConfig::Rk4 { dt: 10.0 },
            RootSearch::default(),
            &never_ends,
        )
        .expect("the burn and the orbit are finite everywhere");

        assert!(
            (sat.state.plant.mass - DRY_MASS).abs() < 1e-6,
            "the mass ends on the floor, not at {}",
            sat.state.plant.mass
        );
        // 29.4 s of burning is what 0.1 kg at this thrust buys, so the floor is
        // crossed inside the third step rather than on its edge.
        let burn_time = PROPELLANT / (THRUST_N / (ISP_S * G0));
        assert!(
            (29.0..30.0).contains(&burn_time),
            "the burn lasts {burn_time} s, inside the 20..30 s step"
        );

        // And nothing burns after that: another minute leaves the mass where it
        // is. The ΔV against Tsiolkovsky is `propellant_floor.rs`'s case, in
        // free space — here the orbit turns under the thrust, so a velocity
        // difference is mostly the orbit.
        let on_the_floor = sat.state.plant.mass;
        propagate_controlled(
            &mut sat,
            60.0,
            120.0,
            &IntegratorConfig::Rk4 { dt: 10.0 },
            RootSearch::default(),
            &never_ends,
        )
        .expect("the walk succeeds");
        assert_eq!(
            sat.state.plant.mass, on_the_floor,
            "an empty tank spends nothing"
        );

        // The record keeps a column for the thruster and reports no thrust in
        // it, which is what a reader watching the burn end sees.
        let breakdown = sat.dynamics.model_breakdown(60.0, &sat.state);
        let (_, thruster) = breakdown
            .iter()
            .find(|(name, _)| *name == "thruster_assembly")
            .expect("the assembly keeps its entry after depletion");
        assert_eq!(thruster.mass_rate, 0.0);
        assert_eq!(
            thruster.acceleration_inertial,
            arika::frame::Vec3::zeros(),
            "no thrust once the tank is empty"
        );
    }

    /// The controlled path refuses a state below the floor rather than walking
    /// it, and says which constraint refused it.
    ///
    /// `serve` can replace a satellite's state while a run is going, so the
    /// check belongs where a boundary walk starts rather than only where a
    /// satellite is added. Measured before the check existed: the walk's own
    /// reconciliation settled the boundary and the mass rose to the dry mass,
    /// which is propellant the caller never gave it.
    #[test]
    fn the_controlled_loop_refuses_a_state_below_the_propellant_floor() {
        const THRUST_N: f64 = 10.0;
        const ISP_S: f64 = 300.0;
        const DRY_MASS: f64 = 500.0;
        const MISSING_KG: f64 = 0.5;

        let (mut sat, _) = satellite_with(1.0, 0.0);
        let bare = std::mem::replace(
            &mut sat.dynamics,
            orts::spacecraft::SpacecraftDynamics::new(
                arika::earth::MU,
                Box::new(orts::orbital::gravity::PointMass),
                nalgebra::Matrix3::identity(),
            ),
        );
        let specs = vec![ThrusterSpec::new(THRUST_N, ISP_S, Vector3::x())];
        sat.dynamics = install_thrusters(bare, specs.clone(), DRY_MASS);
        sat.thruster_specs = specs;
        // Built by hand, the way a restored or externally written state is: the
        // constructor would have refused this mass.
        sat.state = orts::effector::AugmentedState {
            plant: orts::spacecraft::SpacecraftState {
                mass: DRY_MASS - MISSING_KG,
                ..sat.state.plant.clone()
            },
            aux: sat.state.aux.clone(),
            aux_bounds: sat.state.aux_bounds.clone(),
            modes: vec![orts::effector::ConstraintMode::Free],
        };

        let err = propagate_controlled(
            &mut sat,
            0.0,
            60.0,
            &IntegratorConfig::Rk4 { dt: 10.0 },
            RootSearch::default(),
            &never_ends,
        )
        .expect_err("the state cannot start a boundary walk");

        assert!(
            err.contains("propellant_pool") && err.contains("below the dry mass"),
            "the error names the constraint that refused the state, not {err}"
        );
        assert_eq!(
            sat.state.plant.mass,
            DRY_MASS - MISSING_KG,
            "and the mass is left as it was: settling it would add {MISSING_KG} kg"
        );
    }

    /// A burn shorter than an integration step is flown by the controlled loop.
    ///
    /// `propagate_controlled` used to run the integrator from `t0` straight to
    /// `t1`, so a `ScheduledBurn` narrower than the largest gap between
    /// adjacent stage times fell between them and spent nothing. The oracle is
    /// the analytic propellant, `thrust / (Isp * g0)` times the burn's length,
    /// which the trajectory cannot change: the mass flow of a thruster at full
    /// throttle does not depend on the state.
    ///
    /// The window sits at `[0.15, 0.25)` so the segment before it is longer
    /// than the burn. With both 0.1 s long, the `h/6` a stage-time reading
    /// leaks into the earlier segment and the `h/6` it drops from the burn's
    /// last stage cancel exactly under RK4.
    ///
    /// The second case gives the burn's own segment several RK4 steps — a
    /// 0.4 s window at `dt = 0.1` — so the propellant also pins the multi-step
    /// path, where `try_integrate` accumulates its clock and covers the
    /// residual with one more step.
    #[test]
    fn a_burn_shorter_than_a_step_is_flown_by_the_controlled_loop() {
        use orts::spacecraft::G0;

        const THRUST_N: f64 = 10.0;
        const ISP_S: f64 = 300.0;

        for (window, dt) in
            [(0.15, 0.25, 1.0), (0.15, 0.55, 0.1)].map(|(start, end, dt)| ((start, end), dt))
        {
            let expected = THRUST_N / (ISP_S * G0) * (window.1 - window.0);
            run_burn_case(window, dt, expected);
        }
    }

    /// Fly one burn window with each integrator and check the propellant.
    fn run_burn_case(window: (f64, f64), dt: f64, expected: f64) {
        use orts::spacecraft::{BurnWindow, ScheduledBurn, Thruster};
        use utsuroi::Tolerances;

        const THRUST_N: f64 = 10.0;
        const ISP_S: f64 = 300.0;

        for (name, integrator) in [
            ("RK4", IntegratorConfig::Rk4 { dt }),
            (
                "DP45",
                IntegratorConfig::Dp45 {
                    dt,
                    tolerances: Tolerances::default(),
                },
            ),
            (
                "DOP853",
                IntegratorConfig::Dop853 {
                    dt,
                    tolerances: Tolerances::default(),
                },
            ),
        ] {
            let (mut sat, _) = satellite_with(1.0, 0.0);
            sat.dynamics = std::mem::replace(
                &mut sat.dynamics,
                orts::spacecraft::SpacecraftDynamics::new(
                    arika::earth::MU,
                    Box::new(orts::orbital::gravity::PointMass),
                    nalgebra::Matrix3::identity(),
                ),
            )
            .with_model(
                Thruster::new(THRUST_N, ISP_S, Vector3::x()).with_profile(Box::new(
                    ScheduledBurn {
                        windows: vec![BurnWindow::full(window.0, window.1)],
                    },
                )),
            );
            let mass_before = sat.state.plant.mass;

            propagate_controlled(
                &mut sat,
                0.0,
                10.0,
                &integrator,
                RootSearch::default(),
                &never_ends,
            )
            .expect("the burn and the orbit are finite everywhere");

            let spent = mass_before - sat.state.plant.mass;
            // The propellant is the difference of two masses near 500 kg, so it
            // carries the resolution of f64 there however exactly the mass flow
            // was integrated.
            let tol = 4.0 * mass_before * f64::EPSILON;
            assert!(
                (spent - expected).abs() < tol,
                "{name} at dt={dt} spent {spent} kg over [{}, {}), expected {expected} kg",
                window.0,
                window.1
            );
        }
    }

    /// A span the loop cannot walk is rejected rather than reported as done.
    ///
    /// The segment loop tests `t < t1` before it builds a stepper, so a
    /// non-finite bound takes no step and the solvers — which validate the span
    /// themselves — never see it.
    #[test]
    fn a_non_finite_span_is_rejected_by_the_controlled_loop() {
        for bound in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let (mut sat, _) = satellite_with(1.0, 0.0);
            assert!(
                propagate_controlled(
                    &mut sat,
                    0.0,
                    bound,
                    &IntegratorConfig::Rk4 { dt: 1.0 },
                    RootSearch::default(),
                    &never_ends
                )
                .is_err(),
                "a target of {bound} was accepted"
            );
            let (mut sat, _) = satellite_with(1.0, 0.0);
            assert!(
                propagate_controlled(
                    &mut sat,
                    bound,
                    10.0,
                    &IntegratorConfig::Rk4 { dt: 1.0 },
                    RootSearch::default(),
                    &never_ends
                )
                .is_err(),
                "a start of {bound} was accepted"
            );
        }
    }

    /// A span that fails partway leaves the satellite where it started.
    ///
    /// A `ControlledSatellite` carries no integration time of its own, so a
    /// state committed at a segment boundary belongs to an instant the caller
    /// has no record of: serve pauses on the error and can resume, propagating
    /// a state from the wrong time. The state has to move only when the whole
    /// span succeeds.
    #[test]
    fn a_span_that_fails_partway_leaves_the_state_untouched() {
        use arika::epoch::Epoch;
        use orts::model::{ExternalLoads, Model};
        use orts::spacecraft::SpacecraftState;

        /// Finite up to and including `breaks_at`, not after it — with the
        /// boundary declared, so the loop splits the span there and it is the
        /// *second* segment that fails. The stage on the first segment's end
        /// has to stay finite: this model keeps the default stage-time
        /// evaluation, so that stage reads `breaks_at` itself.
        struct BreaksAfter {
            breaks_at: f64,
        }

        impl Model<SpacecraftState> for BreaksAfter {
            fn name(&self) -> &str {
                "breaks_after"
            }

            fn eval(
                &self,
                t: f64,
                _state: &SpacecraftState,
                _epoch: Option<&Epoch>,
            ) -> ExternalLoads {
                let mut loads = ExternalLoads::zeros();
                if t > self.breaks_at {
                    loads.acceleration_inertial =
                        arika::frame::Vec3::from_raw(Vector3::new(f64::NAN, 0.0, 0.0));
                }
                loads
            }

            fn next_discontinuity_after(&self, t: f64, _epoch: Option<&Epoch>) -> Option<f64> {
                (self.breaks_at > t).then_some(self.breaks_at)
            }
        }

        let (mut sat, _) = satellite_with(1.0, 0.0);
        sat.dynamics = std::mem::replace(
            &mut sat.dynamics,
            orts::spacecraft::SpacecraftDynamics::new(
                arika::earth::MU,
                Box::new(orts::orbital::gravity::PointMass),
                nalgebra::Matrix3::identity(),
            ),
        )
        .with_model(BreaksAfter { breaks_at: 0.2 });
        let before = sat.state.clone();

        let err = propagate_controlled(
            &mut sat,
            0.0,
            1.0,
            &IntegratorConfig::Rk4 { dt: 1.0 },
            RootSearch::default(),
            &never_ends,
        )
        .expect_err("the second segment is not finite");
        assert!(err.contains("non-finite state"), "unexpected error: {err}");
        assert_eq!(
            sat.state.plant.orbit.position(),
            before.plant.orbit.position(),
            "the failed span moved the satellite"
        );
        assert_eq!(
            sat.state.plant.mass, before.plant.mass,
            "the failed span changed the mass"
        );
    }
}
