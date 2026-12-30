use arika::body::KnownBody;
use arika::frame::{SimpleEci, Vec3};
use orts::OrbitalState;
use orts::boundary::HasBoundaries;
use orts::group::{HasPosition, IndependentGroup};
use orts::orbital::kepler::KeplerianElements;
use orts::record::archetypes::OrbitalState as RecordOrbitalState;
use orts::record::component::{Component, ComponentName};
use orts::record::components::{
    AngularVelocity3D, BodyRadius, GravitationalParameter, JointRotation, MechanismFault,
    MtqCommand3D, Quaternion4D, RwMomentum3D, RwTorqueCommand3D, ThrusterThrottle3D, joint_columns,
    mechanism_columns,
};
use orts::record::entity_path::EntityPath;
use orts::record::recording::Recording;
use orts::record::timeline::TimePoint;
use orts::visibility::{StationContact, VisibilityMonitor};

use crate::cli::FrameChoice;
use crate::cli::{IntegratorChoice, OutputFormat, SimArgs};
use crate::commands::CmdError;
use crate::config::GravityFieldNames;
use crate::satellite::OrbitSpec;
use crate::sim::frame::RunFrame;
use crate::sim::mode::{
    SimMode, ensure_commands_deliverable, ensure_streams_unused, select_sim_mode,
    unhonored_config_warnings,
};
use crate::sim::params::SimParams;
use utsuroi::DynamicalSystem;

/// Apply the config-file validation rules to the direct-CLI argument path.
///
/// `SimParams::from_sim_args` builds the same `SimParams` as
/// `SimParams::from_config` but skips `SimConfig::validate`, so without this
/// `--dt 0` hangs, `--dt nan` panics in step-size control, and
/// `--dt 10 --output-interval 1` panics inside `clamp`.
pub(crate) fn validate_sim_args(sim: &SimArgs) -> Result<(), String> {
    crate::config::validate_time_params(
        sim.dt,
        sim.output_interval,
        sim.stream_interval,
        sim.duration,
    )?;
    crate::config::validate_tolerances(sim.integrator, sim.atol, sim.rtol)?;
    crate::config::validate_root_t_tolerance(sim.root_t_tolerance)?;
    // The frame rules need the fleet's attitude configs, which the direct-CLI
    // path cannot express at all (`--sat` has no attitude), so an empty slice
    // states exactly that.
    crate::config::validate_frame(sim.frame(), sim.eop.as_deref(), &sim.body, &[])?;
    validate_gravity_args(sim)
}

/// The `[gravity_field]` rules for the flag spelling: the same structural
/// checks `GravityFieldConfig::validate` runs for a config (Earth only,
/// degree ≥ 2, order ≤ degree), rendered with the flag names. A truncation
/// without a field never reaches here — `SimArgs` declares that
/// `--gravity-degree` and `--gravity-order` require `--gravity-field`.
fn validate_gravity_args(sim: &SimArgs) -> Result<(), String> {
    match &sim.gravity_field {
        Some(path) => crate::config::GravityFieldConfig {
            path: path.clone(),
            degree: sim.gravity_degree,
            order: sim.gravity_order,
        }
        .validate(&sim.body)
        .map_err(|e| e.render(&GravityFieldNames::CLI_FLAGS)),
        None => Ok(()),
    }
}

pub fn run_simulation_cmd(
    sim: &SimArgs,
    output: Option<&str>,
    format: OutputFormat,
    json: bool,
) -> Result<(), CmdError> {
    let mut params = if let Some(config_path) = &sim.config {
        let config =
            crate::config::load_config_reporting_unread_keys(std::path::Path::new(config_path))?;
        SimParams::from_config(&config).map_err(CmdError::failure)?
    } else if sim.has_orbit_args() {
        // The direct-CLI path bypasses `SimConfig::validate`, so apply the
        // same time/tolerance checks here rather than letting a bad `--dt`
        // hang the propagation loop or panic inside step-size control.
        validate_sim_args(sim)?;
        SimParams::from_sim_args(sim, false).map_err(CmdError::failure)?
    } else {
        // Auto-detect orts.toml in the current directory
        let config_path = std::path::Path::new("orts.toml");
        if config_path.exists() {
            let config = crate::config::load_config_reporting_unread_keys(config_path)?;
            SimParams::from_config(&config).map_err(CmdError::failure)?
        } else {
            return Err(CmdError::usage(
                "no simulation configuration found.\n\
                 Provide --config <path>, place orts.toml in the current directory,\n\
                 or specify an orbit with --sat / --tle / --norad-id.",
            ));
        }
    };
    // With real EOP the run has to stay inside the table: past its end the
    // transform would clamp to the last row and lose accuracy silently, which
    // only `--eop zero` may opt into.
    params.ensure_eop_covers_run().map_err(CmdError::failure)?;
    // Every path above, config included. A config's own `validate` reaches this
    // first and can name the offending `[[satellites]]` index; a `--sat` fleet has
    // no per-entry validation at all, and here is where it gets one.
    crate::satellite::ensure_unique_ids(&params.satellites)?;
    // Resolve and validate the stdout/output contract before running the
    // (potentially long) simulation, so usage errors fail fast.
    let sink = resolve_data_sink(output, format);
    validate_output_contract(&sink, format, json)?;

    // CLI backend flags always override config-file defaults so
    // `orts run --config … --plugin-backend=sync|async` works.
    params.plugin_backend_choice = sim.plugin_backend;
    params.plugin_backend_threshold = sim.plugin_backend_threshold;
    params.plugin_backend_async_mode = sim
        .plugin_backend_async_mode
        .unwrap_or_else(|| crate::cli::PluginAsyncModeChoice::unspecified(false));

    // どのダイナミクスで回すかは serve と共有の規則で決める。`run` だけが
    // orbit-only に落ちて姿勢・アクチュエータ設定を黙って捨てることがないように。
    let mode = select_sim_mode(&params.satellites).map_err(CmdError::usage)?;
    // 時刻指定コマンドは制御ループがなければ届かず、stream-io ストリームは
    // `orts run` にそもそも pump する transport がない。
    ensure_commands_deliverable(mode, params.commands.len()).map_err(CmdError::usage)?;
    ensure_streams_unused(&params.satellites).map_err(CmdError::usage)?;
    // 選択したモードで効かない設定は、無視する前に知らせる。
    let warnings = unhonored_config_warnings(&params.satellites, mode, true);
    for w in &warnings {
        eprintln!("Warning: {w}");
    }

    // Before the dispatch, so every mode gets the same check: an attitude
    // config that cannot be integrated is rejected here rather than failing
    // partway through the run (or in the controlled path, inside
    // `build_controlled_satellite`).
    for sat in &params.satellites {
        crate::sim::mode::validate_satellite_spec(sat).map_err(CmdError::usage)?;
    }

    let rec = match mode {
        SimMode::Controlled => run_controlled_simulation(&params, sim)?,
        SimMode::Spacecraft => run_spacecraft_simulation(&params)?,
        SimMode::OrbitOnly => run_simulation(&params)?,
    };

    let artifact = write_simulation_output(&rec, &sink, format)?;

    if json {
        let summary = build_run_summary(&params, &rec, artifact, warnings);
        use std::io::Write;
        let mut stdout = std::io::stdout().lock();
        serde_json::to_writer_pretty(&mut stdout, &summary)
            .map_err(|e| CmdError::failure(format!("serializing run summary: {e}")))?;
        // Trailing newline so the JSON document is its own line on stdout.
        // Written through the same locked writer so a failure is reported
        // instead of being swallowed by `println!`.
        stdout
            .write_all(b"\n")
            .map_err(|e| CmdError::failure(format!("writing run summary: {e}")))?;
    }
    Ok(())
}

/// stdout/output contract for `orts run`: stdout carries exactly one of the
/// simulation data or (with `--json`) the run summary; everything else
/// (progress, errors) goes to stderr.
enum DataSink<'a> {
    Stdout,
    File(&'a str),
}

/// `-` is the canonical stdout sentinel; `stdout` is kept as a legacy alias.
fn is_stdout_sentinel(s: &str) -> bool {
    s == "-" || s == "stdout"
}

/// How far to propagate one satellite [s].
///
/// `duration` is the run's end time and applies to the whole fleet; with none
/// given, each satellite is propagated for one of its own orbits. The two used
/// to be folded together by writing `duration` into
/// [`SatelliteSpec::period`](crate::satellite::SatelliteSpec::period), which
/// left every reader of the period — the CSV header, the RRD `meta/sim/period`,
/// the WebSocket `SatelliteInfo` — reporting the end time as the orbital
/// period.
///
/// Used by the orbit-only and spacecraft paths, which end each satellite
/// separately. `run_controlled_simulation` steps the whole fleet on one clock,
/// so it takes `duration` or the longest period in the fleet for all of them —
/// see [`fleet_duration`].
fn end_time_of(params: &SimParams, sat: &crate::satellite::SatelliteSpec) -> f64 {
    params.duration.unwrap_or(sat.period)
}

/// The run's epoch as ISO 8601 UTC, to the millisecond, for the CSV header, the
/// `.rrd` metadata and the `--json` summary.
///
/// A TLE epoch carries a fraction of a second, which whole seconds dropped (the
/// ISS epoch 21:12:48.699 read 21:12:49, #574). Trailing zeros are trimmed, so a
/// whole-second epoch reads as before. Milliseconds rather than finer:
/// `Epoch::to_datetime` goes through a single f64 Julian date, which resolves
/// about 40 µs at present-day dates, so further digits would be noise.
fn epoch_text(epoch: &arika::epoch::Epoch) -> String {
    let text = format!("{:.3}", epoch.to_datetime());
    let seconds = text
        .strip_suffix('Z')
        .expect("DateTime renders a trailing Z");
    // `{:.3}` always writes a `.`, so trimming stops at it before any digit of
    // the whole seconds.
    format!("{}Z", seconds.trim_end_matches('0').trim_end_matches('.'))
}

/// Decide where the simulation data goes. With no `--output`, CSV defaults to
/// stdout (text) while RRD defaults to `output.rrd` (binary should not land on
/// a terminal).
fn resolve_data_sink(output: Option<&str>, format: OutputFormat) -> DataSink<'_> {
    match output {
        Some(s) if is_stdout_sentinel(s) => DataSink::Stdout,
        Some(path) => DataSink::File(path),
        None => match format {
            OutputFormat::Csv => DataSink::Stdout,
            OutputFormat::Rrd => DataSink::File("output.rrd"),
        },
    }
}

/// Reject contradictory stdout requests before the simulation runs.
fn validate_output_contract(
    sink: &DataSink,
    format: OutputFormat,
    json: bool,
) -> Result<(), CmdError> {
    if matches!(sink, DataSink::Stdout) && matches!(format, OutputFormat::Rrd) {
        return Err(CmdError::usage(
            "cannot write .rrd data to stdout. Use --format csv or pass --output <path>.",
        ));
    }
    if json && matches!(sink, DataSink::Stdout) {
        return Err(CmdError::usage(
            "--json writes the run summary to stdout, so simulation data cannot also go \
             to stdout. Pass --output <path> for the data (e.g. --output result.csv).",
        ));
    }
    Ok(())
}

/// Write the recording to the resolved sink and return the file artifact (if
/// any) for inclusion in the JSON summary.
fn write_simulation_output(
    rec: &Recording,
    sink: &DataSink,
    format: OutputFormat,
) -> Result<Option<Artifact>, CmdError> {
    match (sink, format) {
        (DataSink::Stdout, OutputFormat::Csv) => {
            // A reader that closes the pipe early (`orts run | head`) is an
            // I/O error, not a reason to panic out of the writer.
            print_recording_as_csv(rec)
                .map_err(|e| CmdError::failure(format!("writing CSV to stdout: {e}")))?;
            Ok(None)
        }
        // Rejected earlier by validate_output_contract.
        (DataSink::Stdout, OutputFormat::Rrd) => {
            unreachable!("rrd-to-stdout is rejected by validate_output_contract")
        }
        (DataSink::File(path), OutputFormat::Csv) => {
            let mut file = std::fs::File::create(path)
                .map_err(|e| CmdError::failure(format!("creating {path}: {e}")))?;
            write_recording_as_csv(&mut file, rec)
                .map_err(|e| CmdError::failure(format!("writing {path}: {e}")))?;
            eprintln!("Saved to {path}");
            Ok(Some(Artifact {
                kind: "recording",
                format: "csv",
                path: (*path).to_string(),
            }))
        }
        (DataSink::File(path), OutputFormat::Rrd) => {
            orts::record::rerun_export::save_as_rrd(rec, "orts", path)
                .map_err(|e| CmdError::failure(format!("saving .rrd: {e}")))?;
            eprintln!("Saved to {path}");
            Ok(Some(Artifact {
                kind: "recording",
                format: "rrd",
                path: (*path).to_string(),
            }))
        }
    }
}

// --- Machine-readable run summary (`orts run --json`) ----------------------
//
// Stable, versioned JSON contract for coding agents and scripts: status,
// the resolved simulation parameters, each satellite's final state, and the
// output artifact. The `schema` field is a version tag, not a fetched URL.

#[derive(serde::Serialize)]
struct RunSummary {
    schema: &'static str,
    status: &'static str,
    command: &'static str,
    simulation: SimSummary,
    satellites: Vec<SatSummary>,
    artifacts: Vec<Artifact>,
    warnings: Vec<String>,
}

#[derive(serde::Serialize)]
struct SimSummary {
    body: String,
    epoch: Option<String>,
    dt_s: f64,
    output_interval_s: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_s: Option<f64>,
    integrator: IntegratorSummary,
}

#[derive(serde::Serialize)]
struct IntegratorSummary {
    #[serde(rename = "type")]
    kind: &'static str,
    /// Adaptive integrators only (dp45, dop853).
    #[serde(skip_serializing_if = "Option::is_none")]
    atol: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rtol: Option<f64>,
}

#[derive(serde::Serialize)]
struct SatSummary {
    id: String,
    samples: usize,
    #[serde(rename = "final")]
    final_state: Option<FinalState>,
    // NOTE: early-termination reporting (e.g. atmospheric reentry detected by
    // the event checker) is logged to stderr but not yet threaded into this
    // summary. Rather than emit an always-null `termination` field that would
    // let consumers mistake an early stop for normal completion, it is omitted
    // from v1 and will be added once the reason is carried through accurately.
}

#[derive(serde::Serialize)]
struct FinalState {
    t_s: f64,
    position_km: [f64; 3],
    velocity_km_s: [f64; 3],
}

#[derive(serde::Serialize)]
struct Artifact {
    kind: &'static str,
    format: &'static str,
    path: String,
}

/// Assemble the JSON run summary from the resolved parameters and recording.
fn build_run_summary(
    params: &SimParams,
    rec: &Recording,
    artifact: Option<Artifact>,
    warnings: Vec<String>,
) -> RunSummary {
    let satellites = params
        .satellites
        .iter()
        .map(|s| {
            let (samples, final_state) = satellite_final_state(rec, &s.entity_path());
            SatSummary {
                id: s.id.clone(),
                samples,
                final_state,
            }
        })
        .collect();

    let (integrator_type, adaptive) = match params.integrator {
        IntegratorChoice::Rk4 => ("rk4", false),
        IntegratorChoice::Dp45 => ("dp45", true),
        IntegratorChoice::Dop853 => ("dop853", true),
    };

    RunSummary {
        schema: "orts.run-summary/v1",
        status: "ok",
        command: "run",
        simulation: SimSummary {
            body: params.body.properties().name.to_lowercase(),
            epoch: params.epoch.as_ref().map(epoch_text),
            dt_s: params.dt,
            output_interval_s: params.output_interval,
            duration_s: params.duration,
            integrator: IntegratorSummary {
                kind: integrator_type,
                atol: adaptive.then_some(params.tolerances.atol),
                rtol: adaptive.then_some(params.tolerances.rtol),
            },
        },
        satellites,
        artifacts: artifact.into_iter().collect(),
        warnings,
    }
}

/// Read a satellite's sample count and final position/velocity out of the
/// recording. Returns `(0, None)` when the satellite has no recorded samples.
fn satellite_final_state(rec: &Recording, sat_path: &EntityPath) -> (usize, Option<FinalState>) {
    use orts::record::component::Component;
    use orts::record::components::{Position3D, Velocity3D};
    use orts::record::timeline::{TimeIndex, TimelineName};

    let Some(store) = rec.entity(sat_path) else {
        return (0, None);
    };
    let Some(pos_col) = store.columns.get(&Position3D::component_name()) else {
        return (0, None);
    };
    let samples = pos_col.num_rows();
    if samples == 0 {
        return (0, None);
    }
    let i = samples - 1;
    // `i` indexes the position column's stored rows; the timeline and the other
    // columns are addressed by the entity's logical row.
    let logical = pos_col.logical_row_of(i);

    // An axis need not cover every row, so this row may carry no time. The
    // summary's `final_state` is optional; reporting the state at 0 s would put a
    // time in it that the recording does not have.
    let Some(t_s) = store
        .timelines
        .get(&TimelineName::SimTime)
        .and_then(|tl| tl.at_logical_row(logical))
        .and_then(|ti| match ti {
            TimeIndex::Seconds(s) => Some(s),
            TimeIndex::Sequence(_) => None,
        })
    else {
        return (samples, None);
    };

    let vel_row = store
        .columns
        .get(&Velocity3D::component_name())
        .and_then(|c| c.at_logical_row(logical));
    let final_state = match (pos_col.get_row(i), vel_row) {
        (Some(pos), Some(vel)) => Some(FinalState {
            t_s,
            position_km: [pos[0], pos[1], pos[2]],
            velocity_km_s: [vel[0], vel[1], vel[2]],
        }),
        _ => None,
    };

    (samples, final_state)
}

/// Build one visibility monitor per satellite, or `None` when ground
/// stations are not configured / not applicable (non-Earth body, no epoch).
fn build_visibility_monitors<F: RunFrame>(params: &SimParams) -> Option<Vec<VisibilityMonitor<F>>> {
    if params.ground_stations.is_empty() {
        return None;
    }
    if params.body != KnownBody::Earth {
        eprintln!(
            "Warning: ground stations require Earth as the central body (got {}); \
             contact window detection disabled",
            params.body.properties().name
        );
        return None;
    }
    let Some(epoch) = params.epoch else {
        eprintln!("Warning: ground stations require an epoch; contact window detection disabled");
        return None;
    };
    Some(
        params
            .satellites
            .iter()
            .map(|_| {
                VisibilityMonitor::new(
                    epoch,
                    params.eop_storage::<F>(),
                    params.ground_stations.clone(),
                )
            })
            .collect(),
    )
}

/// Feed per-satellite `(t, ECI position)` samples to the monitors.
///
/// `last_t` guards against re-feeding a satellite whose time did not advance
/// (finished or terminated), so call sites can pass every satellite each time.
fn feed_visibility<F: RunFrame>(
    monitors: &mut [VisibilityMonitor<F>],
    last_t: &mut [f64],
    states: impl Iterator<Item = (f64, nalgebra::Vector3<f64>)>,
) {
    for (i, (t, pos)) in states.enumerate() {
        if t > last_t[i] {
            monitors[i].update(t, &Vec3::from_raw(pos));
            last_t[i] = t;
        }
    }
}

/// Print all detected contact windows to stderr, chronologically by AOS.
///
/// AOS/LOS are linear interpolations between visibility samples. On the
/// uncontrolled path those are the accepted integrator steps and, inside the
/// adaptive ones, every [`EVENT_SAMPLE_INTERVAL_S`](crate::sim::core::EVENT_SAMPLE_INTERVAL_S);
/// on the controlled path, the control ticks. Passes shorter than one sample gap
/// can still be missed.
fn report_contact_windows<F: RunFrame>(params: &SimParams, monitors: Vec<VisibilityMonitor<F>>) {
    let Some(epoch) = params.epoch else { return };
    let mut rows: Vec<(&str, StationContact)> = monitors
        .into_iter()
        .zip(&params.satellites)
        .flat_map(|(monitor, spec)| {
            monitor
                .finish()
                .into_iter()
                .map(move |contact| (spec.id.as_str(), contact))
        })
        .collect();
    if rows.is_empty() {
        eprintln!("Contact windows: none detected");
        return;
    }
    rows.sort_by(|a, b| a.1.window.aos.total_cmp(&b.1.window.aos));

    eprintln!("Contact windows ({}):", rows.len());
    let mut clipped = false;
    for (sat, contact) in &rows {
        let w = &contact.window;
        clipped |= w.open_start || w.open_end;
        eprintln!(
            "  {sat} × {}  AOS{} {} (t={:.1}s)  LOS{} {} (t={:.1}s)  max el {:.1}° @ t={:.1}s",
            contact.station,
            if w.open_start { "*" } else { "" },
            epoch.add_si_seconds(w.aos).to_datetime_normalized(),
            w.aos,
            if w.open_end { "*" } else { "" },
            epoch.add_si_seconds(w.los).to_datetime_normalized(),
            w.los,
            w.max_elevation.to_degrees(),
            w.max_elevation_time,
        );
    }
    if clipped {
        eprintln!("  (* = clipped by the simulation span)");
    }
}

/// Run the orbit-only simulation and return a Recording.
///
/// The propagation frame is a type parameter of every model and state, and a
/// value on the command line, so it is resolved into
/// [`run_simulation_in_frame`] here — the one place the two meet.
pub fn run_simulation(params: &SimParams) -> Result<Recording, CmdError> {
    match params.frame {
        FrameChoice::SimpleEci => run_simulation_in_frame::<arika::frame::SimpleEci>(params),
        FrameChoice::Gcrs => run_simulation_in_frame::<arika::frame::Gcrs>(params),
    }
}

/// [`run_simulation`] with the frame already chosen.
fn run_simulation_in_frame<F: RunFrame>(params: &SimParams) -> Result<Recording, CmdError> {
    use crate::sim::core::sat_params;
    use orts::setup::{build_orbital_system_in_frame, default_third_bodies};

    let mut group = IndependentGroup::new(params.integrator_config())
        .with_root_search(params.root_search)
        .with_sample_interval(crate::sim::core::EVENT_SAMPLE_INTERVAL_S)
        .with_event_checker(crate::sim::core::body_event_checker::<OrbitalState<F>>(
            params,
        ));

    let third_bodies = default_third_bodies(&params.body).map_err(|e| {
        CmdError::failure(format!(
            "central body {}: {e}",
            params.body.properties().name
        ))
    })?;
    for sat in &params.satellites {
        let system = build_orbital_system_in_frame::<F>(
            &params.body,
            params.central_gravity(),
            params.epoch,
            &sat_params(sat),
            &third_bodies,
            params.build_atmosphere_model(),
            || params.eop_storage::<F>(),
        )
        .map_err(|e| CmdError::failure(format!("solar force models: {e}")))?;
        let initial = sat
            .initial_state_in_frame::<F>(params.mu, params.epoch)
            .map_err(|e| CmdError::failure(format!("satellite '{}': {e}", sat.id)))?;

        group =
            group.add_satellite_until(sat.id.as_str(), initial, end_time_of(params, sat), system);
    }

    propagate_and_record::<F, _>(params, group, |rec, entity, tp, _t, state, _dynamics| {
        let os = RecordOrbitalState::new(*state.position(), *state.velocity());
        rec.log_orbital_state(entity, tp, &os);
    })
}

/// Run the orbit + attitude simulation (`[satellites.attitude]` without a
/// plugin controller) and return a Recording.
///
/// Builds its dynamics through `spacecraft_dynamics_for`, the same seam
/// `orts serve` uses, so the same config is propagated identically by both
/// entry points rather than by each repeating the model set. The recording
/// carries the attitude quaternion and body-frame angular velocity in
/// addition to the orbital state.
pub fn run_spacecraft_simulation(params: &SimParams) -> Result<Recording, CmdError> {
    use crate::sim::core::spacecraft_dynamics_for;
    use orts::setup::default_third_bodies;
    use orts::spacecraft::SpacecraftState;

    let mut group = IndependentGroup::new(params.integrator_config())
        .with_root_search(params.root_search)
        .with_sample_interval(crate::sim::core::EVENT_SAMPLE_INTERVAL_S)
        .with_event_checker(crate::sim::core::body_event_checker::<
            orts::effector::AugmentedState<SpacecraftState>,
        >(params));

    let third_bodies = default_third_bodies(&params.body).map_err(|e| {
        CmdError::failure(format!(
            "central body {}: {e}",
            params.body.properties().name
        ))
    })?;
    // Each satellite's configured magnetometers, read only for the recording:
    // no controller reads them. Behind a `RefCell` because the logger is `Fn`.
    let mut probes: std::collections::HashMap<
        EntityPath,
        crate::sim::telemetry::MagnetometerProbe,
    > = std::collections::HashMap::new();
    for sat in &params.satellites {
        // `run_simulation_cmd` validated every satellite before dispatching
        // here, so `build_spacecraft_dynamics` cannot be reached with an
        // inertia tensor it would fail to invert.
        let att = sat
            .attitude_config
            .as_ref()
            .expect("spacecraft mode requires attitude config on every satellite");
        let dynamics =
            spacecraft_dynamics_for(sat, att, params, &third_bodies).map_err(CmdError::failure)?;

        let orbit = sat
            .initial_state(params.mu, params.epoch)
            .map_err(|e| CmdError::failure(format!("satellite '{}': {e}", sat.id)))?;
        let plant = SpacecraftState {
            orbit,
            attitude: orts::attitude::AttitudeState {
                quaternion: att.normalized_initial_quaternion(),
                angular_velocity: nalgebra::Vector3::from_row_slice(&att.initial_angular_velocity),
            },
            mass: att.mass,
        };
        let initial = dynamics.initial_augmented_state(plant);
        group =
            group.add_satellite_until(sat.id.as_str(), initial, end_time_of(params, sat), dynamics);
        if let Some(probe) = crate::sim::telemetry::MagnetometerProbe::for_spec(sat, params.body)
            .map_err(|e| CmdError::failure(format!("satellite '{}': {e}", sat.id)))?
        {
            probes.insert(sat.entity_path(), probe);
        }
    }
    let probes = std::cell::RefCell::new(probes);

    propagate_and_record::<SimpleEci, _>(params, group, |rec, entity, tp, t, state, dynamics| {
        let sc = &state.plant;
        let os = RecordOrbitalState::new(*sc.orbit.position(), *sc.orbit.velocity());
        let q = Quaternion4D(sc.attitude.quaternion);
        let w = AngularVelocity3D(sc.attitude.angular_velocity);
        rec.log_orbital_state_with_attitude(entity, tp, &os, Some(&q), Some(&w));
        log_model_loads(
            rec,
            entity,
            tp,
            t,
            state,
            dynamics,
            params.record_panel_forces,
        );
        let mut probes = probes.borrow_mut();
        if let Some(probe) = probes.get_mut(entity) {
            let m = probe.read(t, sc, params.epoch.as_ref());
            log_magnetometer_telemetry(rec, entity, tp, &m);
        }
    })
}

/// Propagate an already-populated group in `output_interval` chunks and
/// record each satellite's state through `log_state`.
///
/// Shared by the orbit-only and spacecraft paths: everything except the
/// dynamics and what a sample contains is identical, so termination
/// reporting, ground-station visibility and the recording metadata have one
/// implementation instead of one per mode.
/// `F` is the frame the states are expressed in — the ground-station
/// monitors rotate them into ECEF, so handing them another frame's vectors
/// would compute contact windows against the wrong Earth orientation.
fn propagate_and_record<F: RunFrame, D>(
    params: &SimParams,
    mut group: IndependentGroup<D>,
    log_state: impl Fn(&mut Recording, &EntityPath, &TimePoint, f64, &D::State, &D),
) -> Result<Recording, CmdError>
where
    D: DynamicalSystem + HasBoundaries,
    D::State: HasPosition,
{
    let mut rec = Recording::new();
    let body_path = EntityPath::celestial_body(params.body.properties().name);

    rec.log_static(&body_path, &GravitationalParameter(params.mu));
    rec.log_static(&body_path, &BodyRadius(params.body.properties().radius));

    // Track entity paths per satellite for recording
    let sat_paths: Vec<EntityPath> = params.satellites.iter().map(|s| s.entity_path()).collect();

    // Ground-station visibility monitors, fed through the propagation observer
    // from the accepted steps and the samples inside them (independent of
    // output_interval).
    let mut visibility = build_visibility_monitors::<F>(params);
    let mut vis_last_t: Vec<f64> = vec![f64::NEG_INFINITY; params.satellites.len()];
    let sat_index: std::collections::HashMap<&str, usize> = params
        .satellites
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();

    // Record initial states
    let mut steps: Vec<u64> = vec![0; params.satellites.len()];
    let mut last_output_t: Vec<f64> = vec![0.0; params.satellites.len()];
    for (i, (entry, dynamics)) in group.satellites_with_dynamics().enumerate() {
        let tp = TimePoint::new().with_sim_time(0.0).with_step(0);
        log_state(
            &mut rec,
            &sat_paths[i],
            &tp,
            entry.t,
            &entry.state,
            dynamics,
        );
        steps[i] = 1;
    }
    if let Some(monitors) = visibility.as_mut() {
        feed_visibility(
            monitors,
            &mut vis_last_t,
            group
                .satellites_with_dynamics()
                .map(|(e, _)| (e.t, e.state.position())),
        );
    }

    // Propagate in output_interval steps. The output times come from
    // `OutputSchedule` as `n * interval` (#562): a running sum fell 1.001e-9
    // short of a 2305 s end after 23050 additions of 0.1, outside the 1e-9 in
    // which the group counts itself finished, and the run recorded that time
    // and then the end.
    let last_end_time = params
        .satellites
        .iter()
        .map(|s| end_time_of(params, s))
        .fold(0.0_f64, f64::max);
    let mut output = OutputSchedule::new(params.output_interval, last_end_time);

    while !group.all_finished() {
        let t = output.at().min(last_end_time);
        output.taken();

        // Propagation errors are reported, not unwrapped: an invalid step size
        // or a stalled clock is a diagnosable condition, and panicking here
        // discards the `IntegrationError` that says which.
        let outcome = if let Some(monitors) = visibility.as_mut() {
            group
                .propagate_to_with(t, |id, ts, state| {
                    let Some(&i) = sat_index.get(AsRef::<str>::as_ref(id)) else {
                        return;
                    };
                    if ts > vis_last_t[i] {
                        monitors[i].update(ts, &Vec3::from_raw(state.position()));
                        vis_last_t[i] = ts;
                    }
                })
                .map_err(|e| format!("integration failed while advancing to t={t:.3}: {e}"))?
        } else {
            group
                .propagate_to(t)
                .map_err(|e| format!("integration failed while advancing to t={t:.3}: {e}"))?
        };

        // Record states for satellites that reached this output time
        for (i, (entry, dynamics)) in group.satellites_with_dynamics().enumerate() {
            if !entry.terminated && entry.t >= t - 1e-9 {
                let tp = TimePoint::new().with_sim_time(entry.t).with_step(steps[i]);
                log_state(
                    &mut rec,
                    &sat_paths[i],
                    &tp,
                    entry.t,
                    &entry.state,
                    dynamics,
                );
                steps[i] += 1;
                last_output_t[i] = entry.t;
            }
        }

        // Report terminations
        for term in &outcome.terminations {
            eprintln!(
                "Simulation terminated at t={:.2}s for {}: {}",
                term.t, term.satellite_id, term.reason
            );
            // Record final state for terminated satellites, unless that
            // state is already recorded: an event that holds at t0 terminates
            // there, where the initial sample sits. `last_output_t` carries
            // the exact time of the last sample written for this satellite,
            // and a t0 termination carries that same value, so the comparison
            // is strict — a tolerance here would also drop a termination that
            // lands a fraction of a nanosecond after a sample, which is a
            // different state.
            if let Some(i) = params
                .satellites
                .iter()
                .position(|s| s.id.as_str() == AsRef::<str>::as_ref(&term.satellite_id))
                && let Some((entry, dynamics)) = group.satellites_with_dynamics().nth(i)
                && entry.t > last_output_t[i]
            {
                let tp = TimePoint::new().with_sim_time(entry.t).with_step(steps[i]);
                log_state(
                    &mut rec,
                    &sat_paths[i],
                    &tp,
                    entry.t,
                    &entry.state,
                    dynamics,
                );
                steps[i] += 1;
                last_output_t[i] = entry.t;
            }
        }
    }

    // Record final states for satellites that finished at end_time
    // (covers the case where period doesn't align with output_interval)
    // TODO: a satellite whose end lies within 1e-9 above an output time is
    // recorded at that time and counts as finished there; a later output time
    // carries it to its end, but the gap is under the 1e-9 below, so the end
    // is not recorded and its last sample is a fraction of a nanosecond early.
    // Only the run's last end is snapped (above); snapping each satellite's
    // would need the group to stop at every satellite's end.
    for (i, (entry, dynamics)) in group.satellites_with_dynamics().enumerate() {
        if !entry.terminated && (entry.t - last_output_t[i]) > 1e-9 {
            let tp = TimePoint::new().with_sim_time(entry.t).with_step(steps[i]);
            log_state(
                &mut rec,
                &sat_paths[i],
                &tp,
                entry.t,
                &entry.state,
                dynamics,
            );
        }
    }

    if let Some(monitors) = visibility.take() {
        report_contact_windows(params, monitors);
    }

    rec.metadata = sim_metadata(params);

    Ok(rec)
}

/// Recording metadata describing the run's central body, epoch and the first
/// satellite's orbit (kept for backward compatibility with single-satellite
/// consumers).
fn sim_metadata(params: &SimParams) -> orts::record::recording::SimMetadata {
    let first_sat = params.satellites.first();
    let orbit_desc = first_sat.map(|s| match &s.orbit {
        OrbitSpec::Circular { altitude, r0, .. } => {
            format!(
                "Initial orbit: circular at {} km altitude (r = {} km)",
                altitude, r0
            )
        }
        OrbitSpec::ElementSet { elements } => {
            format!(
                "Initial orbit: from TLE/OMM (a = {:.1} km, e = {:.6}, i = {:.2}°)",
                elements.semi_major_axis(params.mu),
                elements.fields().eccentricity,
                elements.fields().inclination.to_degrees()
            )
        }
    });
    orts::record::recording::SimMetadata {
        epoch_jd: params.epoch.map(|e| e.jd()),
        epoch_iso: params.epoch.as_ref().map(epoch_text),
        frame: Some(params.frame.as_str().to_string()),
        mu: Some(params.mu),
        body_radius: Some(params.body.properties().radius),
        body_name: Some(params.body.properties().name.to_string()),
        altitude: first_sat.map(|s| s.altitude(&params.body, params.mu)),
        period: first_sat.map(|s| s.period),
        orbit_description: orbit_desc,
        panels: params
            .satellites
            .iter()
            .map(|sat| orts::record::recording::SatellitePanels {
                entity: sat.entity_path().to_string(),
                panels: sat.panel_geometry(),
            })
            .filter(|sat| !sat.panels.is_empty())
            .collect(),
    }
}

/// Print a Recording as CSV to stdout.
pub fn print_recording_as_csv(rec: &Recording) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    write_recording_as_csv(&mut stdout, rec)
}

/// Write a Recording as CSV to any writer.
///
/// Every entity that has a time series is written, in the order of its path:
/// satellites, celestial bodies and anything else the recording holds. This is
/// the single source of truth for CSV output format, which DESIGN.md describes.
pub fn write_recording_as_csv(w: &mut dyn std::io::Write, rec: &Recording) -> std::io::Result<()> {
    rec.metadata.write_csv_header(w)?;

    let mut paths: Vec<&EntityPath> = rec
        .entity_paths()
        .filter(|path| rec.entity(path).is_some_and(|store| store.num_rows > 0))
        .collect();
    paths.sort_by_key(|path| path.to_string());

    // One column list for the whole file. Entities need not carry the same
    // components — a magnetorquer command or a panel model belongs to the
    // satellite that has one — and every row has to line up with the single
    // header, so the columns are the union over the recording and an entity
    // without one writes its fields empty.
    let columns = csv_columns(rec, &paths);

    if !paths.is_empty() {
        writeln!(w, "{}", build_csv_header(&columns))?;
    }
    for path in paths {
        write_entity_csv(w, rec, path, &columns)?;
    }

    Ok(())
}

/// A text cell, quoted where it holds a character CSV gives a meaning to
/// ([RFC 4180, section 2](https://www.rfc-editor.org/rfc/rfc4180#section-2)).
fn csv_text_cell(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\"")).into()
    } else {
        text.into()
    }
}

/// A component's value, under the column `field`.
///
/// A force or a torque has as many digits however small it is: the drag on a
/// CubeSat is a few nN, which ten decimals would cut to two digits and turn.
fn csv_value(field: &str, value: f64) -> String {
    if field.ends_with("_N") || field.ends_with("_Nm") {
        format!("{value:.9e}")
    } else {
        format!("{value:.10}")
    }
}

/// Write one entity's rows: every logical row that holds a value.
pub fn write_entity_csv(
    w: &mut dyn std::io::Write,
    rec: &Recording,
    path: &EntityPath,
    columns: &[CsvColumn],
) -> std::io::Result<()> {
    use orts::record::component::Component;
    use orts::record::components::{Position3D, Velocity3D};
    use orts::record::timeline::{TimeIndex, TimelineName};

    let Some(store) = rec.entity(path) else {
        return Ok(());
    };
    let pos_col = store.columns.get(&Position3D::component_name());
    let vel_col = store.columns.get(&Velocity3D::component_name());
    let sim_times = store.timelines.get(&TimelineName::SimTime);
    let mu = rec.metadata.mu.unwrap_or(398600.4418);
    let is_satellite = path.is_satellite();
    let path_text = path.to_string();
    let entity = csv_text_cell(&path_text);

    for logical in 0..store.num_rows {
        let mut line = entity.to_string();

        // Empty rather than 0 when the row carries no time, as an optional
        // component's cells are: `sim_time` need not cover every row.
        line.push(',');
        if let Some(TimeIndex::Seconds(s)) = sim_times.and_then(|t| t.at_logical_row(logical)) {
            line.push_str(&format!("{s:.3}"));
        }

        let pos = pos_col.and_then(|col| col.at_logical_row(logical));
        let vel = vel_col.and_then(|col| col.at_logical_row(logical));
        for vector in [pos, vel] {
            match vector {
                Some(v) => line.push_str(&format!(",{:.6},{:.6},{:.6}", v[0], v[1], v[2])),
                None => line.push_str(",,,"),
            }
        }

        // The elements are about the central body, which is what a satellite
        // orbits; the Moon or a reference trajectory leaves them empty.
        match (pos, vel) {
            (Some(pos), Some(vel)) if is_satellite => {
                let elements = KeplerianElements::from_state_vector(
                    &nalgebra::Vector3::new(pos[0], pos[1], pos[2]),
                    &nalgebra::Vector3::new(vel[0], vel[1], vel[2]),
                    mu,
                );
                line.push_str(&format!(
                    ",{:.3},{:.10},{:.10},{:.10},{:.10},{:.10}",
                    elements.semi_major_axis,
                    elements.eccentricity,
                    elements.inclination,
                    elements.raan,
                    elements.argument_of_periapsis,
                    elements.true_anomaly,
                ));
            }
            _ => line.push_str(",,,,,,"),
        }

        for column in columns {
            // The header names every extra column, so a component with no value
            // at this step — or none on this entity at all — contributes empty
            // fields rather than none: a short line would put the remaining
            // values under the wrong headings.
            match store
                .columns
                .get(&column.name)
                .and_then(|col| col.at_logical_row(logical))
            {
                Some(row) => {
                    for (field, val) in column.fields.iter().zip(row) {
                        line.push(',');
                        line.push_str(&csv_value(field, *val));
                    }
                }
                None => line.push_str(&",".repeat(column.fields.len())),
            }
        }

        writeln!(w, "{line}")?;
    }
    Ok(())
}

/// One group of CSV columns: a component and the field name of each of its
/// scalars.
///
/// The header and every entity's rows walk the same list, which is what keeps a
/// recording whose entities carry different components readable: the entities
/// without one write its fields empty rather than shortening their rows.
#[derive(Debug, Clone)]
pub struct CsvColumn {
    /// Component name, as the entity stores it.
    pub name: orts::record::component::ComponentName,
    /// Column heading for each scalar the component contributes.
    pub fields: Vec<String>,
}

/// The extra columns of a file: every component any of `paths` records,
/// apart from position and velocity, which the fixed leading columns carry.
///
/// Field names come from the recording's component registry, which both
/// logging and loading an `.rrd` populate. A component the registry does not
/// know falls back to the built-in table, and then to one field per scalar.
pub fn csv_columns(rec: &Recording, paths: &[&EntityPath]) -> Vec<CsvColumn> {
    use orts::record::component::Component;
    use orts::record::components::{Position3D, Velocity3D};

    let skip = [Position3D::component_name(), Velocity3D::component_name()];
    let mut widths: std::collections::BTreeMap<orts::record::component::ComponentName, usize> =
        std::collections::BTreeMap::new();
    for path in paths {
        let Some(store) = rec.entity(path) else {
            continue;
        };
        for (name, col) in &store.columns {
            if skip.contains(name) {
                continue;
            }
            widths.insert(name.clone(), col.scalars_per_row());
        }
    }

    widths
        .into_iter()
        .map(|(name, width)| {
            let registered = rec
                .component_registry
                .get(&name)
                .map(|info| info.field_names.clone())
                .filter(|fields| fields.len() == width);
            let fields = registered.unwrap_or_else(|| lookup_field_names(&name, width));
            CsvColumn { name, fields }
        })
        .collect()
}

/// Build the CSV header line.
pub fn build_csv_header(columns: &[CsvColumn]) -> String {
    let mut header = String::from(
        "# entity,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s],a[km],e[-],i[rad],raan[rad],omega[rad],nu[rad]",
    );

    for column in columns {
        for field in &column.fields {
            header.push_str(&format!(",{field}"));
        }
    }

    header
}

fn lookup_field_names(component_name: &str, n: usize) -> Vec<String> {
    use orts::record::component::Component;

    // Known component types — return their field_names
    macro_rules! try_component {
        ($ty:ty) => {
            if <$ty>::component_name() == component_name {
                return <$ty>::field_names().iter().map(|s| s.to_string()).collect();
            }
        };
    }
    try_component!(Quaternion4D);
    try_component!(AngularVelocity3D);
    try_component!(MtqCommand3D);
    try_component!(RwTorqueCommand3D);
    try_component!(RwMomentum3D);
    try_component!(ThrusterThrottle3D);
    try_component!(orts::record::components::GeomagneticFieldBody3D);

    // Fallback: generate numbered names
    let short = component_name
        .strip_prefix("orts.")
        .unwrap_or(component_name);
    (0..n).map(|i| format!("{short}_{i}")).collect()
}

/// The output times of a run: `interval`, `2 * interval`, … up to `duration`.
///
/// `propagate_and_record` samples at each of them. A controlled run also ends
/// its spans there: its spans used to end only at controller ticks, which left
/// `output_interval` with no effect on the samples, since the fleet clock is
/// the one that moves and an output boundary has to be one of its stops.
///
/// `at()` is `n * interval` rather than a running sum: adding the interval each
/// time falls below the multiple (measured on the tick schedule in #369), so
/// the samples of a long run drift off the times the config asked for, and an
/// orbit-only run recorded its end twice (#562).
#[derive(Debug)]
struct OutputSchedule {
    interval: f64,
    duration: f64,
    done: u64,
}

impl OutputSchedule {
    fn new(interval: f64, duration: f64) -> Self {
        Self {
            interval,
            duration,
            done: 0,
        }
    }

    /// The next boundary to sample at: `n * interval`, or `duration` itself
    /// when that lands a rounding below it.
    ///
    /// `3 * 0.3` is `0.8999999999999999` and `6 * 0.3` is `1.7999999999999998`.
    /// Sampling a rounding below the end left the run short of it
    /// (`propagate_and_record` stops within 1e-9 of the end) or wrote two rows
    /// the CSV prints alike, one there and one at the end (the controlled
    /// run's tail), #562.
    fn at(&self) -> f64 {
        let at = (self.done + 1) as f64 * self.interval;
        if at < self.duration && self.duration - at <= end_snap(self.duration) {
            self.duration
        } else {
            at
        }
    }

    /// End of a span that starts at the current time: the earliest of the next
    /// fleet event, the next output boundary, and the run's end.
    fn span_end(&self, next_event_t: f64) -> f64 {
        next_event_t.min(self.at()).min(self.duration)
    }

    /// Whether `t` has reached the boundary.
    ///
    /// Strict: a span that ends at a boundary is given that `f64` itself, so
    /// there is no arithmetic to absorb — and a tolerance would let a fleet
    /// event just before the boundary consume it. With `interval = 0.1` the
    /// third boundary is 0.30000000000000004, and a tick at 0.3 is not it.
    fn due(&self, t: f64) -> bool {
        t >= self.at()
    }

    fn taken(&mut self) {
        self.done += 1;
    }
}

/// How far below the end a boundary still counts as the end.
///
/// 1e-9 is the tolerance within which `IndependentGroup::all_finished` counts a
/// satellite finished, so a boundary closer than that would end an orbit-only
/// run short of its end. A few ulps of `duration` cover the one rounding of
/// `n * interval` at any magnitude: at 8390463.3 s, `27968211 * 0.3` is
/// 1.9e-9 below it.
fn end_snap(duration: f64) -> f64 {
    1e-9_f64.max(4.0 * f64::EPSILON * duration.abs())
}

/// Whether the ground-station monitors have to see the span that ended at
/// `span_end_t`.
///
/// They sample on the controller's cadence, so an output boundary is not by
/// itself an event: feeding them there would tie the AOS/LOS interpolation and
/// the detection of short passes to `output_interval`, which is a sampling
/// setting. A step that stopped a satellite is an event — the run may end right
/// after it, and the terminal state is what closes an open contact.
///
/// This keeps the cadence off `output_interval`; it does not make the numbers
/// independent of it. Ending spans at the boundaries changes the steps the
/// integrator takes — Rk4 gets a shortened last step per span, the adaptive
/// pair restarts — so the states themselves still differ between two output
/// settings.
fn monitors_want(span_end_t: f64, fleet_event_t: f64, duration: f64, stopped_any: bool) -> bool {
    span_end_t >= fleet_event_t || span_end_t >= duration || stopped_any
}

/// How long a controlled run lasts: `--duration` if given, else one orbit of
/// the slowest satellite.
///
/// The fleet shares one clock, so "one orbit" is one number: the longest period
/// is the smallest horizon that gives every satellite at least one initial
/// orbital period. Taking the first satellite's made the run's length depend on
/// the order the config listed them in. The orbit-only and spacecraft paths end
/// each satellite at its own period instead, which is what a per-satellite
/// clock buys them.
///
/// The satellites of a short orbit keep flying — and controlling, burning and
/// recording — until the longest one is done, which is what a shared horizon
/// means. `--duration` is there for a run that should stop earlier.
///
/// A period that is not a positive finite number is skipped, and with nothing
/// usable left the answer is the historical 3600 s. Neither is a horizon that
/// covers such a satellite — it is a guard against a number no run can use.
///
/// Nothing that gets here carries such a period any more:
/// [`validate_derived_periods`](crate::sim::params::validate_derived_periods)
/// refuses it when the simulation parameters are built, and the config's own
/// validation derives the circular case and refuses it too (#492). The filter
/// stays as the defence of a function that answers an end time.
fn fleet_duration(explicit: Option<f64>, periods: impl Iterator<Item = f64>) -> f64 {
    if let Some(duration) = explicit {
        return duration;
    }
    // `f64::max` answers the other argument when one is NaN, so the fold picks
    // the largest usable period and stays NaN only when there is none.
    let longest = periods
        .filter(|p| p.is_finite() && *p > 0.0)
        .fold(f64::NAN, f64::max);
    if longest.is_finite() { longest } else { 3600.0 }
}

/// 制御付きシミュレーション（プラグインコントローラ + RW + センサ）。
fn run_controlled_simulation(params: &SimParams, sim: &SimArgs) -> Result<Recording, CmdError> {
    use crate::sim::controlled::{ControlledBuildContext, build_controlled_satellite};
    let _ = sim; // Plugin backend is now stored in SimParams directly.

    let duration = fleet_duration(params.duration, params.satellites.iter().map(|s| s.period));

    let mut rec = Recording::new();
    let body_path = EntityPath::celestial_body(params.body.properties().name);
    rec.log_static(&body_path, &GravitationalParameter(params.mu));
    rec.log_static(&body_path, &BodyRadius(params.body.properties().radius));

    let sat_paths: Vec<EntityPath> = params.satellites.iter().map(|s| s.entity_path()).collect();

    // WASM plugin cache（複数衛星で共有する engine + compiled component）。
    #[cfg(feature = "plugin-wasm")]
    let plugin_backend = params.resolve_plugin_backend();
    #[cfg(feature = "plugin-wasm-async")]
    let async_mode = params.resolve_async_mode();
    #[cfg(feature = "plugin-wasm")]
    let mut wasm_cache = {
        #[cfg(feature = "plugin-wasm-async")]
        {
            orts::plugin::wasm::WasmPluginCache::new_with_async_mode(async_mode)
                .map_err(|e| CmdError::failure(format!("initializing WASM plugin cache: {e}")))?
        }
        #[cfg(not(feature = "plugin-wasm-async"))]
        {
            orts::plugin::wasm::WasmPluginCache::new()
                .map_err(|e| CmdError::failure(format!("initializing WASM plugin cache: {e}")))?
        }
    };
    // Only use rayon parallelism for the sim loop when the user
    // explicitly asked for the throughput async backend. Deterministic
    // mode (and the sync backend) stay on the sequential `for` loop so
    // that oracle tests keep their bit-exact guarantees.
    #[cfg(feature = "plugin-wasm-async")]
    let parallel_step = matches!(
        plugin_backend,
        crate::sim::params::ResolvedPluginBackend::Async
    ) && async_mode == orts::plugin::wasm::AsyncMode::Throughput;
    #[cfg(not(feature = "plugin-wasm-async"))]
    let parallel_step = false;

    // 制御付き衛星を構築。
    let mut satellites = Vec::new();
    {
        let mut ctx = ControlledBuildContext {
            params,
            #[cfg(feature = "plugin-wasm")]
            wasm_cache: &mut wasm_cache,
            #[cfg(feature = "plugin-wasm")]
            plugin_backend,
        };
        for spec in &params.satellites {
            let sat =
                build_controlled_satellite(spec, params.epoch, 0.0, &mut ctx).map_err(|e| {
                    CmdError::failure(format!("building controlled satellite '{}': {e}", spec.id))
                })?;
            satellites.push(sat);
        }
    }

    // 各コントローラのノード identity を設定（msg-io outbound の src として
    // stamp される）。衛星はベクタ内の位置でアドレス付けする。
    for (i, sat) in satellites.iter_mut().enumerate() {
        sat.controller
            .set_node_id(orts::plugin::NodeId::Satellite(i as u32));
    }

    // config の時刻指定コマンド (`[[command]]`) を時刻順キューに積む。
    // host が tick ごとに due なものを配送する決定論的 transport adapter。
    let mut command_schedule = {
        use std::collections::HashMap;
        let id_to_index: HashMap<&str, usize> = params
            .satellites
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.as_str(), i))
            .collect();
        let mut scheduled = Vec::new();
        for cmd in &params.commands {
            let Some(&idx) = id_to_index.get(cmd.sat.as_str()) else {
                return Err(CmdError::usage(format!(
                    "command targets unknown satellite '{}'",
                    cmd.sat
                )));
            };
            let message = cmd
                .to_message(idx)
                .map_err(|e| CmdError::usage(format!("invalid command: {e}")))?;
            scheduled.push(crate::sim::command_schedule::ScheduledCommand {
                t: cmd.t,
                sat_index: idx,
                message,
            });
        }
        crate::sim::command_schedule::CommandSchedule::new(scheduled)
    };

    // 初期状態を記録。
    for (i, sat) in satellites.iter_mut().enumerate() {
        let tp = TimePoint::new().with_sim_time(0.0).with_step(0);
        log_controlled_state(
            &mut rec,
            &sat_paths[i],
            &tp,
            0.0,
            sat,
            params.epoch.as_ref(),
            params.record_panel_forces,
        );
    }

    // 地上局可視性 monitor（制御 tick ごとにサンプリング）。
    let mut visibility = build_visibility_monitors::<SimpleEci>(params);
    let mut vis_last_t: Vec<f64> = vec![f64::NEG_INFINITY; params.satellites.len()];
    if let Some(monitors) = visibility.as_mut() {
        feed_visibility(
            monitors,
            &mut vis_last_t,
            satellites
                .iter()
                .map(|s| (0.0, *s.state.plant.orbit.position())),
        );
    }

    // Reject a period no control loop can advance on. The fold also catches
    // the empty fleet, which yields `INFINITY` and cannot be stepped either.
    //
    // Validate per satellite *before* folding: `f64::min` returns the other
    // argument when one side is NaN, so a NaN period would be silently
    // discarded by the fold and never rejected.
    for (i, sat) in satellites.iter().enumerate() {
        crate::config::validate_sample_period(sat.controller.sample_period())
            .map_err(|e| CmdError::failure(format!("satellites[{i}]: {e}")))?;
    }
    let dt_ctrl = satellites
        .iter()
        .map(|sat| sat.controller.sample_period())
        .fold(f64::INFINITY, f64::min);
    // `fold` also yields `INFINITY` for an empty fleet, which the loop below
    // cannot step with either.
    crate::config::validate_sample_period(dt_ctrl).map_err(CmdError::failure)?;

    let mut t = 0.0;
    let mut step: u64 = 1;
    let mut output = OutputSchedule::new(params.output_interval, duration);
    let mut last_output_t = 0.0;

    // Strict: the run ends at `duration` itself. `OutputSchedule::at` puts a
    // boundary that lands a rounding below it (3 × 0.3 is 0.8999999999999999)
    // on `duration`, so the last sample is there; a tolerance here would end
    // the run before it instead.
    while t < duration {
        // The span ends at whichever comes first: a controller tick, the next
        // output boundary, or the end of the run. `advance_controlled` still
        // runs the ticks that fall inside it, so a boundary that arrives first
        // only shortens the span.
        let fleet_event_t = crate::sim::controlled::next_fleet_event_t(&satellites, duration);
        let next_t = output.span_end(fleet_event_t);
        let dt = next_t - t;

        // 時刻指定コマンド: この区間の終端 (next_t) までに due なものを
        // 配送する。`src` は controller(host) が確定する。
        for sc in command_schedule.drain_due(next_t) {
            satellites[sc.sat_index]
                .controller
                .deliver(sc.message.clone());
        }

        // Every satellite is propagated to `next_t` under the command it
        // holds; only the ones whose tick lands there see their controller.
        // A span shorter than a period — the run's last one, or the gap
        // between two rates — therefore integrates without a tick.
        //
        // `next_t` is the earliest tick in the fleet, so no tick of this
        // satellite lies strictly inside the span and `advance_controlled`
        // reduces to propagate-then-tick here. Sharing it with `serve` is what
        // keeps one integrator selection across both.
        let step_one = |sat: &mut crate::sim::controlled::ControlledSatellite| {
            crate::sim::controlled::advance_controlled(sat, t, next_t, params)
        };

        // `map` + `collect::<Result<..>>` rather than `for_each` + exit: a
        // rayon worker calling `std::process::exit` tears the process down from
        // inside the pool, skipping every caller's cleanup. Collect the first
        // error instead, along with whichever satellites stopped in this step.
        let stopped: Vec<(usize, crate::sim::controlled::Termination)> = if parallel_step {
            use rayon::prelude::*;
            satellites
                .par_iter_mut()
                .enumerate()
                .map(|(i, sat)| step_one(sat).map(|term| term.map(|term| (i, term))))
                .collect::<Result<Vec<_>, String>>()
                .map_err(|e| CmdError::failure(format!("simulation error at t={t:.3}: {e}")))?
                .into_iter()
                .flatten()
                .collect()
        } else {
            let mut stopped = Vec::new();
            for (i, sat) in satellites.iter_mut().enumerate() {
                let term = step_one(sat)
                    .map_err(|e| CmdError::failure(format!("simulation error at t={t:.3}: {e}")))?;
                if let Some(term) = term {
                    stopped.push((i, term));
                }
            }
            stopped
        };

        // FSW からの downlink（テレメトリ / ISL）を回収してログに出す。
        // controller が msg-io 未対応なら default 実装で空。
        for (i, sat) in satellites.iter_mut().enumerate() {
            for m in sat.controller.take_outbound() {
                // Both below the default filter: this runs per satellite per
                // outbound message per control tick. Payloads can be large
                // (binary / file-transfer), so they sit one level lower again.
                log::debug!(
                    "downlink t={:.3} sat={} kind={}",
                    t + dt,
                    params.satellites[i].id,
                    m.kind
                );
                log::trace!(
                    "downlink payload sat={} kind={}: {:?}",
                    params.satellites[i].id,
                    m.kind,
                    m.payload
                );
            }
        }

        // A satellite that stopped is recorded at the time it stopped, which is
        // inside this step rather than at its end, and is left out of every
        // sample after that.
        //
        // The comparison with `last_output_t` is strict: a satellite that was
        // already below the surface terminates at t=0, where the initial
        // sample sits, and recording it again would put two rows on one entity
        // at one sim time.
        for (i, term) in &stopped {
            // stderr: stdout carries the CSV stream and the `--json` summary,
            // and the orbit-only path reports there for the same reason.
            eprintln!(
                "Simulation terminated at t={:.2}s for {}: {}",
                term.t, params.satellites[*i].id, term.reason
            );
            if term.t > last_output_t {
                let sat = &mut satellites[*i];
                let tp = TimePoint::new().with_sim_time(term.t).with_step(step);
                log_controlled_state(
                    &mut rec,
                    &sat_paths[*i],
                    &tp,
                    term.t,
                    sat,
                    params.epoch.as_ref(),
                    params.record_panel_forces,
                );
            }
        }

        // The event time itself, not `t + dt`. The subtraction that made `dt`
        // is exact at every magnitude measured (base 0 through 1e15, 0.1 s
        // period), so the two agree today — but the tick schedule is
        // `base + n × period` and this keeps the clock on it by construction
        // rather than by an argument about rounding.
        t = next_t;

        // 可視性は出力間引きと独立に、制御 tick ごとにサンプリングする。
        // したがって出力境界だけで終わった span では feed しない: そうしないと
        // `output_interval` を変えるだけで AOS/LOS の補間や短い pass の検出が
        // 変わってしまう。
        //
        // 衛星が停止した区間でも feed する。停止は monitor に渡すべき出来事で、
        // しかも全機終了ならこのあとループを抜けるので、渡さないと開いていた
        // contact window が 1 つ前の sample で閉じてしまう。
        //
        // 全機終了の判定より前に置く: そうしないと、最後の衛星が終了した区間
        // では終了状態が monitor に渡らず、同じ衛星の contact window の終端が
        // 「ほかに生存機がいるか」で変わってしまう。
        let monitor_event = monitors_want(next_t, fleet_event_t, duration, !stopped.is_empty());
        if let Some(monitors) = visibility.as_mut().filter(|_| monitor_event) {
            feed_visibility(
                monitors,
                &mut vis_last_t,
                satellites.iter().map(|s| {
                    // A satellite that stopped keeps its last position: the
                    // monitors take one sample per satellite per call, so it is
                    // its own state at its own last time, not an extrapolation.
                    (s.state_t.min(t), *s.state.plant.orbit.position())
                }),
            );
        }

        if output.due(t) {
            for (i, sat) in satellites
                .iter_mut()
                .enumerate()
                .filter(|(_, sat)| sat.terminated.is_none())
            {
                let tp = TimePoint::new().with_sim_time(t).with_step(step);
                log_controlled_state(
                    &mut rec,
                    &sat_paths[i],
                    &tp,
                    t,
                    sat,
                    params.epoch.as_ref(),
                    params.record_panel_forces,
                );
            }
            step += 1;
            last_output_t = t;
            output.taken();
        }

        if satellites.iter().all(|sat| sat.terminated.is_some()) {
            break;
        }
    }

    // 最終状態を記録（output_interval と duration が割り切れない場合）。
    // 終了した衛星は終了時刻で 1 度記録済みなので除く。
    //
    // 条件は「その時刻をまだ記録していないか」。差の閾値では、最後の出力境界が
    // duration の 1 ns 内に来たときに最終状態が落ちる。
    if t != last_output_t {
        for (i, sat) in satellites
            .iter_mut()
            .enumerate()
            .filter(|(_, sat)| sat.terminated.is_none())
        {
            let tp = TimePoint::new().with_sim_time(t).with_step(step);
            log_controlled_state(
                &mut rec,
                &sat_paths[i],
                &tp,
                t,
                sat,
                params.epoch.as_ref(),
                params.record_panel_forces,
            );
        }
    }

    if let Some(monitors) = visibility.take() {
        report_contact_windows(params, monitors);
    }

    rec.metadata = sim_metadata(params);

    Ok(rec)
}

/// Log what each model is doing to the spacecraft: its force [N] and its torque
/// [N·m], in the body frame.
///
/// The models are evaluated afresh at the sample's own `(t, state)`. The
/// integrator's evaluations are not observations of it: they sit at internal
/// stage times, on states an adaptive step may reject, and a model that reads
/// an `EvalSegment` deliberately answers something else there. `load_breakdown`
/// evaluates them without one, which is what "the load at this state" means.
///
/// The columns come from `force_columns` and `torque_columns`, so a model's own name reaches the
/// CSV header and two models sharing a name stay apart.
fn log_model_loads<G, F>(
    rec: &mut Recording,
    entity: &EntityPath,
    tp: &TimePoint,
    t: f64,
    state: &orts::effector::AugmentedState<orts::spacecraft::SpacecraftState<F>>,
    dynamics: &orts::spacecraft::SpacecraftDynamics<G, F>,
    panel_forces: bool,
) where
    G: orts::orbital::gravity::GravityField,
    F: arika::frame::Eci + 'static,
{
    use orts::record::component::Component;
    use orts::record::components::{
        PanelForceBody3D, force_columns, panel_force_columns, torque_columns,
    };
    let breakdown = dynamics.load_breakdown(t, state);
    let models = || breakdown.torques.iter().map(|(name, _)| *name);
    let columns = force_columns(models())
        .into_iter()
        .chain(torque_columns(models()));
    for ((name, fields), (_, load)) in
        columns.zip(breakdown.forces.iter().chain(&breakdown.torques))
    {
        let v = load.into_inner();
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        rec.log_temporal_scalars(entity, tp, name, &fields, &[v.x, v.y, v.z]);
    }

    if !panel_forces {
        return;
    }
    let pushed = breakdown
        .surface_loads
        .iter()
        .map(|(name, loads)| (*name, loads.iter().map(|load| load.panel)));
    let loads = breakdown.surface_loads.iter().flat_map(|(_, loads)| loads);
    for ((name, fields), load) in panel_force_columns(pushed).into_iter().zip(loads) {
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        let values = PanelForceBody3D {
            force: load.force_body.into_inner(),
            point: load.point_body.into_inner(),
        };
        rec.log_temporal_scalars(entity, tp, name, &fields, &values.to_scalars());
    }
}

/// Log the magnetometers' readings and the geomagnetic field beside them, one
/// column set per magnetometer (DESIGN.md "センサの読み値も出力サンプル時刻で
/// 評価し直す").
fn log_magnetometer_telemetry(
    rec: &mut Recording,
    entity: &EntityPath,
    tp: &TimePoint,
    m: &crate::sim::telemetry::MagnetometerTelemetry,
) {
    use orts::record::components::{GeomagneticFieldBody3D, magnetometer_columns};
    if let Some(b) = m.geomagnetic_field_body {
        rec.log_temporal(entity, tp, &GeomagneticFieldBody3D(b));
    }
    let columns = magnetometer_columns(m.readings.len());
    for ((name, fields), b) in columns.into_iter().zip(&m.readings) {
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        rec.log_temporal_scalars(entity, tp, name, &fields, &[b.x, b.y, b.z]);
    }
}

/// Log one value of a component under the column names that `columns` gives it.
fn log_column<C: Component>(
    rec: &mut Recording,
    entity: &EntityPath,
    tp: &TimePoint,
    (name, fields): (ComponentName, Vec<String>),
    value: &C,
) {
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    rec.log_temporal_scalars(entity, tp, name, &fields, &value.to_scalars());
}

/// Log controlled satellite state: orbit + attitude + commands + actuator telemetry.
fn log_controlled_state(
    rec: &mut Recording,
    entity: &EntityPath,
    tp: &TimePoint,
    t: f64,
    sat: &mut crate::sim::controlled::ControlledSatellite,
    epoch: Option<&arika::epoch::Epoch>,
    panel_forces: bool,
) {
    use orts::plugin::{
        MtqCommand as PluginMtqCommand, RwCommand as PluginRwCommand,
        ThrusterCommand as PluginThrusterCommand,
    };
    use orts::spacecraft::ReactionWheelAssembly;

    let orbit = &sat.state.plant.orbit;
    let os = RecordOrbitalState::new(*orbit.position(), *orbit.velocity());
    let att = &sat.state.plant.attitude;
    let q = Quaternion4D(att.quaternion);
    let w = AngularVelocity3D(att.angular_velocity);
    rec.log_orbital_state_with_attitude(entity, tp, &os, Some(&q), Some(&w));
    log_model_loads(rec, entity, tp, t, &sat.state, &sat.dynamics, panel_forces);

    // MTQ command (always log to keep row count aligned with orbital state).
    // TODO: distinguish Moments vs NormalizedMoments — currently both are
    // recorded as MtqCommand3D with A·m² labels. NormalizedMoments values
    // are [-1, 1] and should be scaled or use a separate component.
    if sat.mtq.is_some() {
        let mtq_vec = sat
            .actuators
            .mtq_command()
            .and_then(|cmd| {
                let v = match cmd {
                    PluginMtqCommand::Moments(v) | PluginMtqCommand::NormalizedMoments(v) => v,
                };
                (v.len() >= 3).then(|| nalgebra::Vector3::new(v[0], v[1], v[2]))
            })
            .unwrap_or(nalgebra::Vector3::zeros());
        rec.log_temporal(entity, tp, &MtqCommand3D(mtq_vec));
    }

    if let Some(m) = sat.magnetometer_telemetry(t, epoch) {
        log_magnetometer_telemetry(rec, entity, tp, &m);
    }

    // RW command (always log to keep row count aligned).
    // TODO: distinguish Torques vs Speeds — currently both are recorded
    // as RwTorqueCommand3D. Speeds (rad/s) should use a separate component.
    if sat.has_rw {
        let rw_vec = sat
            .actuators
            .rw_command()
            .and_then(|cmd| {
                let v = match cmd {
                    PluginRwCommand::Torques(v) | PluginRwCommand::Speeds(v) => v,
                };
                (v.len() >= 3).then(|| nalgebra::Vector3::new(v[0], v[1], v[2]))
            })
            .unwrap_or(nalgebra::Vector3::zeros());
        rec.log_temporal(entity, tp, &RwTorqueCommand3D(rw_vec));
    }

    // Thruster throttle per thruster (first 3 if >3). Always log when the
    // spacecraft has thrusters, so plotting tools can show burn intervals
    // without inferring them from orbit-element deltas.
    if !sat.thruster_specs.is_empty() {
        let throttle_vec = sat
            .actuators
            .thruster_command()
            .map(|cmd| {
                let PluginThrusterCommand::Throttles(v) = cmd;
                nalgebra::Vector3::new(
                    v.first().copied().unwrap_or(0.0),
                    v.get(1).copied().unwrap_or(0.0),
                    v.get(2).copied().unwrap_or(0.0),
                )
            })
            .unwrap_or_else(nalgebra::Vector3::zeros);
        rec.log_temporal(entity, tp, &ThrusterThrottle3D(throttle_vec));
    }

    // What the mechanisms really did, which the flight software is not told.
    for joint in sat.joint_devices.joints_at(t) {
        log_column(
            rec,
            entity,
            tp,
            joint_columns(&joint.name),
            &JointRotation(joint.rotation_rad),
        );
    }
    for mechanism in sat.joint_devices.mechanisms_at(t) {
        let fault = MechanismFault(mechanism.faulted);
        log_column(rec, entity, tp, mechanism_columns(&mechanism.name), &fault);
    }

    // RW momentum telemetry
    if sat.has_rw
        && let Some(rw) = sat
            .dynamics
            .effector_by_name::<ReactionWheelAssembly>("reaction_wheels")
    {
        let momentum = rw.core().momentum_slice(&sat.state.aux);
        if momentum.len() >= 3 {
            rec.log_temporal(
                entity,
                tp,
                &RwMomentum3D(nalgebra::Vector3::new(
                    momentum[0],
                    momentum[1],
                    momentum[2],
                )),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The epoch text keeps the millisecond a TLE epoch carries (#574) and
    /// reads as before for a whole second. 12:00:01 comes back from the f64
    /// Julian date as 12:00:00.999995; to the millisecond it is 12:00:01 again.
    #[test]
    fn epoch_text_keeps_the_milliseconds() {
        let iss = arika::epoch::Epoch::from_tle_epoch(26, 266.883_896_98);
        assert_eq!(epoch_text(&iss), "2026-09-23T21:12:48.699Z");
        for (iso, text) in [
            ("2024-03-20T12:00:00Z", "2024-03-20T12:00:00Z"),
            ("2024-03-20T12:00:01Z", "2024-03-20T12:00:01Z"),
            ("2024-03-20T12:00:00.5Z", "2024-03-20T12:00:00.5Z"),
            ("2024-12-31T23:59:59.9996Z", "2025-01-01T00:00:00Z"),
        ] {
            let epoch = arika::epoch::Epoch::from_iso8601(iso).unwrap();
            assert_eq!(epoch_text(&epoch), text, "{iso}");
        }
    }
    use clap::Parser;

    /// Build `SimArgs` the way the CLI does, so clap's defaults are exercised
    /// too. `validate_sim_args` returning `Result` is what makes this testable
    /// at all — it used to `process::exit(1)` at the point of detection.
    fn args(extra: &[&str]) -> SimArgs {
        let mut argv = vec!["orts", "--sat", "altitude=500"];
        argv.extend_from_slice(extra);
        SimArgs::try_parse_from(argv).expect("test argv should parse")
    }

    /// A row whose `TimePoint` named no `sim_time` has no time to report, so the
    /// CSV cell is empty and the summary's final state is left out. Reporting
    /// either at 0 s would put a time in the output the recording does not have.
    #[test]
    fn a_row_with_no_sim_time_reports_no_time() {
        use orts::record::archetypes::OrbitalState as RecOrbitalState;
        use orts::record::timeline::TimePoint;

        let mut rec = Recording::new();
        let sat = EntityPath::parse("/world/sat/untimed");
        let r0 = 6778.137;
        let v0 = (398600.4418_f64 / r0).sqrt();

        for i in 0..3u64 {
            // The middle row and the last one name only `step`.
            let tp = if i == 0 {
                TimePoint::new().with_sim_time(0.0).with_step(i)
            } else {
                TimePoint::new().with_step(i)
            };
            let os = RecOrbitalState::new(
                nalgebra::Vector3::new(r0, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v0, 0.0),
            );
            rec.log_orbital_state(&sat, &tp, &os);
        }

        let mut out = Vec::new();
        let columns = csv_columns(&rec, &[&sat]);
        write_entity_csv(&mut out, &rec, &sat, &columns).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");
        let lines: Vec<&str> = body.lines().filter(|l| !l.starts_with('#')).collect();

        assert_eq!(lines.len(), 3, "every row is still written");
        assert!(
            lines[0].starts_with("/world/sat/untimed,0.000,"),
            "the timed row carries its time: {}",
            lines[0]
        );
        for i in [1, 2] {
            assert!(
                lines[i].starts_with("/world/sat/untimed,,"),
                "row {i} named no sim_time, so its time cell is empty: {}",
                lines[i]
            );
        }

        // The last row has no time, so there is no final state to report.
        let (samples, final_state) = satellite_final_state(&rec, &sat);
        assert_eq!(samples, 3);
        assert!(
            final_state.is_none(),
            "a state with no time must not be reported at 0 s"
        );
    }

    /// The whole `orts convert` chain for a component logged at only some steps:
    /// written to .rrd at the times it was logged, read back covering those rows,
    /// and written to CSV with the other rows empty.
    ///
    /// The halves are covered separately; this is what composes them.
    #[test]
    fn a_sparse_component_reaches_the_csv_through_a_file() {
        use orts::record::archetypes::OrbitalState as RecOrbitalState;
        use orts::record::components::MtqCommand3D;
        use orts::record::rerun_export::{load_as_recording, save_as_rrd};
        use orts::record::timeline::TimePoint;

        let mut rec = Recording::new();
        let sat = EntityPath::parse("/world/sat/chain");
        let r0 = 6778.137;
        let v0 = (398600.4418_f64 / r0).sqrt();
        const N: u64 = 4;
        const FIRST: u64 = 2;

        for i in 0..N {
            let tp = TimePoint::new().with_sim_time(i as f64).with_step(i);
            let os = RecOrbitalState::new(
                nalgebra::Vector3::new(r0, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v0, 0.0),
            );
            rec.log_orbital_state(&sat, &tp, &os);
            if i >= FIRST {
                rec.log_temporal(
                    &sat,
                    &tp,
                    &MtqCommand3D(nalgebra::Vector3::new(i as f64, 0.0, 0.0)),
                );
            }
        }

        let path = std::env::temp_dir().join(format!(
            "orts_chain_{}_{:?}.rrd",
            std::process::id(),
            std::thread::current().id()
        ));
        let path_str = path.to_str().unwrap().to_string();
        save_as_rrd(&rec, "orts-chain-test", &path_str).expect("save");
        let loaded = load_as_recording(&path_str).expect("load");
        let _ = std::fs::remove_file(&path);

        let columns = csv_columns(&loaded, &[&sat]);
        let header = build_csv_header(&columns);
        assert!(
            header.contains("mtq_mx"),
            "the command column survives the file: {header}"
        );
        let want = header.trim_start_matches("# ").matches(',').count() + 1;

        let mut out = Vec::new();
        write_entity_csv(&mut out, &loaded, &sat, &columns).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");
        let lines: Vec<&str> = body.lines().filter(|l| !l.starts_with('#')).collect();

        assert_eq!(lines.len(), N as usize, "one line per step");
        for (i, line) in lines.iter().enumerate() {
            assert_eq!(
                line.matches(',').count() + 1,
                want,
                "line {i} column count: {line}"
            );
            // The steps before the first command leave those fields empty; the
            // rest carry the value logged at that step.
            if (i as u64) < FIRST {
                assert!(
                    line.ends_with(",,,"),
                    "line {i} should be empty there: {line}"
                );
            } else {
                assert!(
                    line.contains(&format!(",{:.10},", i as f64)),
                    "line {i} should carry {i}: {line}"
                );
            }
        }
    }

    /// `orts convert` writes every entity that has a time series, through a
    /// file: a celestial body, a position-only entity and one that holds neither
    /// position nor velocity, next to a satellite whose last path segment they
    /// share.
    #[test]
    fn every_entity_of_a_recording_reaches_the_csv() {
        use orts::record::archetypes::OrbitalState as RecOrbitalState;
        use orts::record::components::{MtqCommand3D, Position3D};
        use orts::record::rerun_export::{load_as_recording, save_as_rrd};
        use orts::record::timeline::TimePoint;

        let mut rec = Recording::new();
        rec.log_static(
            &EntityPath::celestial_body("earth"),
            &GravitationalParameter(398600.4418),
        );
        let sat = EntityPath::parse("/world/sat/orion/outbound");
        let reference = EntityPath::parse("/world/ref/orion/outbound");
        let moon = EntityPath::celestial_body("moon").join("outbound");
        let command = EntityPath::parse("/world/analysis/command/outbound");
        let position = nalgebra::Vector3::new(7000.0, 0.0, 0.0);
        let velocity = nalgebra::Vector3::new(0.0, 7.5, 0.0);
        for i in 0..2u64 {
            let tp = TimePoint::new().with_sim_time(i as f64).with_step(i);
            let state = RecOrbitalState::new(position, velocity);
            rec.log_orbital_state(&sat, &tp, &state);
            rec.log_orbital_state(&reference, &tp, &state);
            rec.log_temporal(
                &moon,
                &tp,
                &Position3D(nalgebra::Vector3::new(384400.0, 1.0, 2.0)),
            );
            rec.log_temporal(
                &command,
                &tp,
                &MtqCommand3D(nalgebra::Vector3::new(1.0, 2.0, 3.0)),
            );
        }

        let path = std::env::temp_dir().join(format!(
            "orts_all_entities_{}_{:?}.rrd",
            std::process::id(),
            std::thread::current().id()
        ));
        save_as_rrd(&rec, "orts-all-entities-test", path.to_str().unwrap()).expect("save");
        let loaded = load_as_recording(path.to_str().unwrap()).expect("load");
        let _ = std::fs::remove_file(&path);

        let mut out = Vec::new();
        write_recording_as_csv(&mut out, &loaded).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");
        let rows: Vec<&str> = body.lines().filter(|l| !l.starts_with('#')).collect();

        // Two rows each, in path order; the static-only Earth has none. The
        // elements are the satellite's alone, and what an entity does not hold
        // is empty rather than zero.
        let at_zero: Vec<&str> = rows.iter().copied().step_by(2).collect();
        assert_eq!(rows.len(), 8, "{body}");
        assert_eq!(
            at_zero[..3],
            [
                "/world/analysis/command/outbound,0.000,,,,,,,,,,,,,1.0000000000,2.0000000000,3.0000000000",
                "/world/celestial_body/moon/outbound,0.000,384400.000000,1.000000,2.000000,,,,,,,,,,,,",
                "/world/ref/orion/outbound,0.000,7000.000000,0.000000,0.000000,0.000000,7.500000,0.000000,,,,,,,,,",
            ]
        );
        assert!(
            at_zero[3].starts_with("/world/sat/orion/outbound,0.000,7000.000000,"),
            "{}",
            at_zero[3]
        );
        let elements: Vec<&str> = at_zero[3].split(',').skip(8).take(6).collect();
        assert!(elements.iter().all(|cell| !cell.is_empty()), "{elements:?}");
    }

    /// A comma in an id would otherwise start a new cell and move every value
    /// of the row one column to the right.
    #[test]
    fn an_entity_path_csv_gives_a_meaning_to_is_quoted() {
        assert_eq!(csv_text_cell("/world/sat/iss"), "/world/sat/iss");
        assert_eq!(
            csv_text_cell("/world/sat/alpha,beta"),
            "\"/world/sat/alpha,beta\""
        );
        assert_eq!(csv_text_cell("/world/sat/a\"b"), "\"/world/sat/a\"\"b\"");

        use orts::record::components::Position3D;
        use orts::record::timeline::TimePoint;
        let mut rec = Recording::new();
        rec.log_temporal(
            &EntityPath::parse("/world/sat/alpha,beta"),
            &TimePoint::new().with_sim_time(0.0).with_step(0),
            &Position3D(nalgebra::Vector3::new(7000.0, 0.0, 0.0)),
        );
        let mut out = Vec::new();
        write_recording_as_csv(&mut out, &rec).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");
        assert!(
            body.contains("\n\"/world/sat/alpha,beta\",0.000,7000.000000,"),
            "{body}"
        );
    }

    /// The header names every extra column, so a component with no value at a
    /// step contributes empty fields. A short line would put the remaining
    /// values under the wrong headings.
    #[test]
    fn a_component_missing_at_a_step_keeps_the_csv_column_count() {
        use orts::record::archetypes::OrbitalState as RecOrbitalState;
        use orts::record::components::MtqCommand3D;
        use orts::record::timeline::TimePoint;

        let mut rec = Recording::new();
        let sat = EntityPath::parse("/world/sat/sparse");
        let r0 = 6778.137;
        let v0 = (398600.4418_f64 / r0).sqrt();

        for i in 0..4u64 {
            let tp = TimePoint::new().with_sim_time(i as f64).with_step(i);
            let os = RecOrbitalState::new(
                nalgebra::Vector3::new(r0, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v0, 0.0),
            );
            rec.log_orbital_state(&sat, &tp, &os);
            // Only the later steps carry a command.
            if i >= 2 {
                rec.log_temporal(
                    &sat,
                    &tp,
                    &MtqCommand3D(nalgebra::Vector3::new(i as f64, 0.0, 0.0)),
                );
            }
        }

        let columns = csv_columns(&rec, &[&sat]);
        let header = build_csv_header(&columns);
        let want = header.trim_start_matches("# ").matches(',').count() + 1;

        let mut out = Vec::new();
        let columns = csv_columns(&rec, &[&sat]);
        write_entity_csv(&mut out, &rec, &sat, &columns).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");

        let lines: Vec<&str> = body.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(lines.len(), 4, "one line per step");
        for (i, line) in lines.iter().enumerate() {
            assert_eq!(
                line.matches(',').count() + 1,
                want,
                "line {i} has a different column count from the header: {line}"
            );
        }
        // The steps without a command leave those fields empty.
        assert!(lines[0].ends_with(",,,"), "line 0: {}", lines[0]);
        assert!(!lines[2].ends_with(",,,"), "line 2: {}", lines[2]);
    }

    #[test]
    fn default_args_are_valid() {
        assert!(validate_sim_args(&args(&[])).is_ok());
    }

    #[test]
    fn rejects_non_positive_dt() {
        // `--dt=-1` rather than `--dt -1`: clap treats a bare `-1` as an
        // unknown flag, so the negative value only reaches us through the
        // `=` form (or a config file).
        for dt in ["--dt=0", "--dt=-1", "--dt=nan", "--dt=inf"] {
            let e = validate_sim_args(&args(&[dt])).expect_err(&format!("{dt} should be rejected"));
            assert!(e.contains("dt"), "{dt} gave {e:?}");
        }
    }

    #[test]
    fn rejects_output_interval_below_dt() {
        let e = validate_sim_args(&args(&["--dt", "10", "--output-interval", "1"]))
            .expect_err("output_interval < dt");
        assert!(e.contains("output_interval"), "{e:?}");
    }

    #[test]
    fn rejects_unusable_tolerances_for_adaptive_integrators() {
        let e = validate_sim_args(&args(&[
            "--integrator",
            "dp45",
            "--atol",
            "0",
            "--rtol",
            "0",
        ]))
        .expect_err("both-zero tolerances with dp45");
        assert!(e.contains("atol") && e.contains("rtol"), "{e:?}");
    }

    #[test]
    fn accepts_unused_tolerances_for_rk4() {
        // RK4 never reads them, so zeros must not fail the run.
        assert!(
            validate_sim_args(&args(&[
                "--integrator",
                "rk4",
                "--atol",
                "0",
                "--rtol",
                "0"
            ]))
            .is_ok()
        );
    }

    #[test]
    fn rrd_to_stdout_is_a_usage_error() {
        let err = validate_output_contract(&DataSink::Stdout, OutputFormat::Rrd, false)
            .expect_err("rrd to stdout");
        assert_eq!(err.code, 2, "contradictory flags are a usage error");
        assert!(err.message.contains("stdout"), "{err:?}");
    }

    #[test]
    fn json_plus_stdout_data_is_a_usage_error() {
        let err = validate_output_contract(&DataSink::Stdout, OutputFormat::Csv, true)
            .expect_err("json + csv-to-stdout");
        assert_eq!(err.code, 2);
    }

    #[test]
    fn compatible_output_contracts_are_accepted() {
        assert!(validate_output_contract(&DataSink::Stdout, OutputFormat::Csv, false).is_ok());
        assert!(
            validate_output_contract(&DataSink::File("out.csv"), OutputFormat::Csv, true).is_ok()
        );
        assert!(
            validate_output_contract(&DataSink::File("out.rrd"), OutputFormat::Rrd, false).is_ok()
        );
    }

    /// **Reproduction**: the CSV header is built from the first satellite's
    /// columns, so a fleet whose satellites carry different components writes
    /// rows that disagree with it. Here one satellite has a magnetorquer
    /// command and the other does not: the header names its three fields and
    /// the plain satellite's rows stop three columns short, which no CSV reader
    /// can parse back.
    #[test]
    fn every_satellite_writes_the_columns_the_header_names() {
        use orts::record::archetypes::OrbitalState as RecOrbitalState;
        use orts::record::components::MtqCommand3D;
        use orts::record::timeline::TimePoint;

        let mut rec = Recording::new();
        let with_mtq = EntityPath::parse("/world/sat/a_has_mtq");
        let plain = EntityPath::parse("/world/sat/b_plain");
        let r0 = 6778.137;
        let v0 = (398600.4418_f64 / r0).sqrt();
        for i in 0..3u64 {
            let tp = TimePoint::new().with_sim_time(i as f64).with_step(i);
            let os = RecOrbitalState::new(
                nalgebra::Vector3::new(r0, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v0, 0.0),
            );
            rec.log_orbital_state(&with_mtq, &tp, &os);
            rec.log_orbital_state(&plain, &tp, &os);
            rec.log_temporal(
                &with_mtq,
                &tp,
                &MtqCommand3D(nalgebra::Vector3::new(1.0, 0.0, 0.0)),
            );
        }

        let mut out = Vec::new();
        write_recording_as_csv(&mut out, &rec).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");

        let header = body
            .lines()
            .find(|l| l.starts_with("# entity,"))
            .expect("header line");
        let want = header.matches(',').count() + 1;
        let rows: Vec<&str> = body.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(rows.len(), 6, "three rows for each of the two satellites");
        for row in &rows {
            assert_eq!(
                row.matches(',').count() + 1,
                want,
                "row disagrees with the header, which names {want} columns: {row}"
            );
        }
        // The satellite without the command leaves those fields empty.
        let plain_rows: Vec<&&str> = rows
            .iter()
            .filter(|r| r.starts_with("/world/sat/b_plain,"))
            .collect();
        assert_eq!(plain_rows.len(), 3);
        for row in plain_rows {
            assert!(row.ends_with(",,,"), "expected three empty fields: {row}");
        }
    }

    /// A per-model torque column survives an `.rrd` and reaches the CSV under
    /// the same name.
    ///
    /// The column name is built at run time from the model's own name, so it is
    /// in neither the component table the loader falls back to nor the CSV's
    /// static field-name table: the file has to carry the schema, and the
    /// recording that comes back has to register it.
    #[test]
    fn a_per_model_torque_column_survives_the_file() {
        use orts::record::archetypes::OrbitalState as RecOrbitalState;
        use orts::record::components::torque_columns;
        use orts::record::rerun_export::{load_as_recording, save_as_rrd};
        use orts::record::timeline::TimePoint;

        let mut rec = Recording::new();
        let sat = EntityPath::parse("/world/sat/torque_chain");
        let r0 = 6778.137;
        let v0 = (398600.4418_f64 / r0).sqrt();
        let columns = torque_columns(["panel_srp", "panel_drag", "panel_srp"]);
        let values = [
            [1.5e-6, -2.0e-7, 3.0e-8],
            [-4.0e-9, 5.0e-9, -6.0e-9],
            [7.0e-7, 0.0, 0.0],
        ];

        for i in 0..3u64 {
            let tp = TimePoint::new().with_sim_time(i as f64).with_step(i);
            let os = RecOrbitalState::new(
                nalgebra::Vector3::new(r0, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v0, 0.0),
            );
            rec.log_orbital_state(&sat, &tp, &os);
            for ((name, fields), value) in columns.iter().zip(&values) {
                let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
                rec.log_temporal_scalars(&sat, &tp, name.clone(), &fields, value);
            }
        }

        let path = std::env::temp_dir().join(format!(
            "orts_torque_{}_{:?}.rrd",
            std::process::id(),
            std::thread::current().id()
        ));
        let path_str = path.to_str().unwrap().to_string();
        save_as_rrd(&rec, "orts-torque-test", &path_str).expect("save");
        let loaded = load_as_recording(&path_str).expect("load");
        let _ = std::fs::remove_file(&path);

        let loaded_columns = csv_columns(&loaded, &[&sat]);
        let header = build_csv_header(&loaded_columns);
        let repeated = columns[2].1[0].clone();
        for field in [
            "panel_srp.torque_body_x_Nm",
            "panel_drag.torque_body_z_Nm",
            repeated.as_str(),
        ] {
            assert!(
                header.split(',').any(|c| c == field),
                "column '{field}' did not survive the file: {header}"
            );
        }

        let mut out = Vec::new();
        write_entity_csv(&mut out, &loaded, &sat, &loaded_columns).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");
        let cols: Vec<&str> = header.trim_start_matches("# ").split(',').collect();
        let idx = |name: &str| cols.iter().position(|c| *c == name).expect(name);
        let row = body
            .lines()
            .find(|l| !l.starts_with('#'))
            .expect("a data row");
        let field = |i: usize| -> f64 { row.split(',').nth(i).unwrap().trim().parse().unwrap() };
        assert!(
            (field(idx("panel_srp.torque_body_x_Nm")) - 1.5e-6).abs() < 1e-16,
            "the SRP value came back changed: {row}"
        );
        assert!(
            (field(idx("panel_drag.torque_body_y_Nm")) - 5.0e-9).abs() < 1e-16,
            "the drag value came back changed: {row}"
        );
    }

    /// A satellite whose models produce no torque column still lines up with
    /// one that has them: the columns are the union over the run, and the
    /// satellite without them writes empty fields.
    #[test]
    fn a_satellite_without_a_torque_model_keeps_the_columns_empty() {
        use orts::record::archetypes::OrbitalState as RecOrbitalState;
        use orts::record::components::torque_columns;
        use orts::record::timeline::TimePoint;

        let mut rec = Recording::new();
        let with_model = EntityPath::parse("/world/sat/a_has_torque");
        let plain = EntityPath::parse("/world/sat/b_plain");
        let r0 = 6778.137;
        let v0 = (398600.4418_f64 / r0).sqrt();
        let columns = torque_columns(["gravity_gradient"]);

        for i in 0..2u64 {
            let tp = TimePoint::new().with_sim_time(i as f64).with_step(i);
            let os = RecOrbitalState::new(
                nalgebra::Vector3::new(r0, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v0, 0.0),
            );
            rec.log_orbital_state(&with_model, &tp, &os);
            rec.log_orbital_state(&plain, &tp, &os);
            let (name, fields) = &columns[0];
            let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
            rec.log_temporal_scalars(&with_model, &tp, name.clone(), &fields, &[1e-5, 0.0, 0.0]);
        }

        let mut out = Vec::new();
        write_recording_as_csv(&mut out, &rec).expect("csv");
        let body = String::from_utf8(out).expect("utf-8");
        let header = body
            .lines()
            .find(|l| l.starts_with("# entity,"))
            .expect("header");
        let want = header.matches(',').count() + 1;
        for row in body.lines().filter(|l| !l.starts_with('#')) {
            assert_eq!(
                row.matches(',').count() + 1,
                want,
                "row disagrees with the header: {row}"
            );
        }
        for row in body
            .lines()
            .filter(|l| l.starts_with("/world/sat/b_plain,"))
        {
            assert!(
                row.ends_with(",,,"),
                "the satellite without the model should leave the three fields empty: {row}"
            );
        }
    }

    /// Walk the schedule the way the loop does: spans end where it says, and a
    /// sample is taken whenever one is due.
    ///
    /// `ticks` is the controller period of the one satellite in the fleet, so
    /// the next fleet event is the next multiple of it.
    fn walk_schedule(interval: f64, duration: f64, tick_period: f64) -> ScheduleWalk {
        let mut output = OutputSchedule::new(interval, duration);
        let mut taken: Vec<f64> = Vec::new();
        let mut t = 0.0;
        let mut last_output_t = 0.0;
        let mut ticks_done = 0u64;
        while t < duration {
            let next_tick = (ticks_done + 1) as f64 * tick_period;
            let next_t = output.span_end(next_tick.min(duration));
            assert!(next_t > t, "the clock stalled at {t}");
            t = next_t;
            if t >= next_tick {
                ticks_done += 1;
            }
            if output.due(t) {
                taken.push(t);
                last_output_t = t;
                output.taken();
            }
        }
        ScheduleWalk {
            // The loop's tail records the final state when the run's last
            // instant is not already a sample.
            tail_fires: t != last_output_t,
            end_t: t,
            taken,
        }
    }

    struct ScheduleWalk {
        taken: Vec<f64>,
        end_t: f64,
        tail_fires: bool,
    }

    fn sample_times(interval: f64, duration: f64, tick_period: f64) -> Vec<f64> {
        walk_schedule(interval, duration, tick_period).taken
    }

    #[test]
    fn a_controlled_fleet_runs_for_its_longest_orbit() {
        // 5500 s and 7000 s in either order: the run has to be 7000 s, or its
        // length depends on how the config was written.
        assert_eq!(fleet_duration(None, [5500.0, 7000.0].into_iter()), 7000.0);
        assert_eq!(fleet_duration(None, [7000.0, 5500.0].into_iter()), 7000.0);
    }

    #[test]
    fn an_explicit_duration_wins_over_every_period() {
        assert_eq!(
            fleet_duration(Some(60.0), [5500.0, 7000.0].into_iter()),
            60.0
        );
        // Even with no satellite to take a period from.
        assert_eq!(fleet_duration(Some(60.0), std::iter::empty()), 60.0);
    }

    #[test]
    fn a_fleet_with_no_usable_period_falls_back_to_an_hour() {
        assert_eq!(fleet_duration(None, std::iter::empty()), 3600.0);
        for bad in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert_eq!(
                fleet_duration(None, [bad].into_iter()),
                3600.0,
                "{bad} carries no orbit to cover"
            );
        }
        // A usable period among unusable ones is still the answer.
        assert_eq!(
            fleet_duration(None, [f64::NAN, 5500.0, f64::INFINITY].into_iter()),
            5500.0
        );
    }

    #[test]
    fn the_monitors_see_ticks_and_stops_but_not_output_boundaries() {
        // period 1 s, duration 10 s: the next fleet event is at 1.0.
        let tick = 1.0;
        let duration = 10.0;
        assert!(
            !monitors_want(0.1, tick, duration, false),
            "an output boundary would put the monitors on output_interval"
        );
        assert!(
            monitors_want(tick, tick, duration, false),
            "a controller tick is an event"
        );
        assert!(
            monitors_want(duration, tick, duration, false),
            "the run's end is an event"
        );
        assert!(
            monitors_want(0.1, tick, duration, true),
            "a satellite stopped: the terminal state has to reach the monitors"
        );
    }

    #[test]
    fn an_output_interval_below_the_controller_period_still_samples() {
        // The defect: with spans ending only at ticks, a 0.1 s interval under a
        // 1 s controller sampled once a second.
        let taken = sample_times(0.1, 1.0, 1.0);
        assert_eq!(taken.len(), 10, "got {taken:?}");
        for (i, t) in taken.iter().enumerate() {
            let expected = (i + 1) as f64 * 0.1;
            assert!(
                (t - expected).abs() < 1e-12,
                "sample {i} at {t}, want {expected}"
            );
        }
    }

    #[test]
    fn an_output_interval_above_the_controller_period_samples_at_its_own_rate() {
        let taken = sample_times(2.0, 6.0, 1.0);
        assert_eq!(taken, vec![2.0, 4.0, 6.0]);
    }

    #[test]
    fn an_interval_that_does_not_divide_the_period_keeps_its_own_boundaries() {
        let taken = sample_times(0.3, 1.2, 1.0);
        assert_eq!(taken.len(), 4, "got {taken:?}");
        for (i, t) in taken.iter().enumerate() {
            let expected = (i + 1) as f64 * 0.3;
            assert!(
                (t - expected).abs() < 1e-12,
                "sample {i} at {t}, want {expected}"
            );
        }
    }

    #[test]
    fn a_duration_that_is_not_a_multiple_ends_on_it_and_the_tail_records_it() {
        let walk = walk_schedule(0.4, 1.0, 1.0);
        // 0.4 and 0.8 are sampled; the boundary at 1.2 is past the run, so the
        // last span ends at 1.0 and the tail is what records it.
        assert_eq!(walk.taken.len(), 2, "got {:?}", walk.taken);
        assert!((walk.taken[1] - 0.8).abs() < 1e-12);
        assert_eq!(walk.end_t, 1.0, "the run has to reach its duration");
        assert!(walk.tail_fires, "the state at 1.0 would not be recorded");
    }

    #[test]
    fn a_boundary_just_below_the_duration_is_the_duration() {
        // 3 × 0.3 is 0.8999999999999999. The third boundary is 0.9 itself, so
        // the run reaches its duration and samples it once. Sampling at
        // 0.8999999999999999 and then recording 0.9 in the tail wrote two rows
        // the CSV prints as `0.900` (#562).
        let walk = walk_schedule(0.3, 0.9, 1.0);
        assert_eq!(walk.taken, vec![0.3, 0.6, 0.9]);
        assert_eq!(walk.end_t, 0.9, "the run has to reach its duration");
        assert!(
            !walk.tail_fires,
            "0.9 is sampled already; the tail would write it a second time"
        );
    }

    /// A boundary a rounding below a large duration is the duration too
    /// (#562).
    ///
    /// At 8390463.3 s, `27968211 * 0.3` is 1.9e-9 below the duration: outside
    /// a fixed 1e-9, inside the few ulps `end_snap` allows at that magnitude.
    #[test]
    fn a_boundary_a_rounding_below_a_large_duration_is_the_duration() {
        let duration = 8_390_463.3;
        let last = OutputSchedule {
            interval: 0.3,
            duration,
            done: 27_968_210,
        };
        // The gap, not `duration - 1e-9`: an ulp here is 1.9e-9, so that
        // subtraction cannot be represented.
        assert!(
            duration - 27_968_211.0 * 0.3 > 1e-9,
            "the example has to fall outside a fixed 1e-9"
        );
        assert_eq!(last.at(), duration);

        // The boundary an interval earlier is left where it is.
        let earlier = OutputSchedule {
            interval: 0.3,
            duration,
            done: 27_968_209,
        };
        assert_eq!(earlier.at(), 27_968_210.0 * 0.3);
    }

    #[test]
    fn the_boundaries_do_not_drift_over_a_long_run() {
        // A running sum falls below the multiple; the counter cannot.
        let mut output = OutputSchedule::new(0.1, 1e5);
        for n in 1..=100_000u64 {
            let expected = n as f64 * 0.1;
            assert_eq!(output.at(), expected, "boundary {n} drifted");
            output.taken();
        }
    }

    /// The times an orbit-only run records, in the order they were written.
    fn recorded_sim_times(rec: &Recording, sat_path: &EntityPath) -> Vec<f64> {
        use orts::record::component::Component;
        use orts::record::components::Position3D;
        use orts::record::timeline::{TimeIndex, TimelineName};
        let store = rec.entity(sat_path).expect("the satellite was recorded");
        let pos = store
            .columns
            .get(&Position3D::component_name())
            .expect("positions were recorded");
        let times = store
            .timelines
            .get(&TimelineName::SimTime)
            .expect("sim times were recorded");
        (0..pos.num_rows())
            .map(|i| match times.at_logical_row(pos.logical_row_of(i)) {
                Some(TimeIndex::Seconds(s)) => s,
                other => panic!("row {i} has no sim time: {other:?}"),
            })
            .collect()
    }

    /// An orbit-only run records one sample per output interval, counted from
    /// the start, and none twice at the end (#562).
    ///
    /// `propagate_and_record` used to add the interval to the previous output
    /// time. After 23050 additions of 0.1 the time is 1.001e-9 short of the
    /// 2305 s end, outside the 1e-9 in which the group counts itself finished,
    /// so the run recorded that time and then the end: two rows the CSV prints
    /// as `2305.000`. A duration off the interval grid ends on one extra sample
    /// at the end itself.
    #[test]
    fn orbit_only_output_times_are_counted_from_the_start() {
        for (duration, samples, last) in [("2305", 23_051, 2305.0), ("2305.05", 23_052, 2305.05)] {
            let params = SimParams::from_sim_args(
                &args(&[
                    "--epoch",
                    "2024-03-20T12:00:00Z",
                    "--integrator",
                    "rk4",
                    "--dt",
                    "0.1",
                    "--duration",
                    duration,
                ]),
                false,
            )
            .expect("valid args");
            let rec = run_simulation(&params).expect("the run succeeds");
            let times = recorded_sim_times(&rec, &params.satellites[0].entity_path());

            assert_eq!(times.len(), samples, "duration {duration}");
            assert_eq!(*times.last().unwrap(), last, "duration {duration}");
            for (n, t) in times.iter().take(23_051).enumerate() {
                let expected = n as f64 * 0.1;
                assert!(
                    (t - expected).abs() <= 1e-9,
                    "duration {duration}: sample {n} at {t}, not {expected}"
                );
            }
            // The CSV prints times to the millisecond, so a gap below half an
            // interval shows as a repeated row.
            for pair in times.windows(2) {
                assert!(
                    pair[1] - pair[0] >= 0.05 - 1e-9,
                    "duration {duration}: {} then {}",
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    /// An output time a rounding below the end is the end itself (#562).
    ///
    /// `6 * 0.3` is `1.7999999999999998`, and the group counts itself finished
    /// within 1e-9 of its end, so a run that sampled there would stop short of
    /// the 1.8 s it was given and record no sample at 1.8. The running sum the
    /// count replaced reached 1.8 exactly on this input.
    #[test]
    fn an_output_time_just_below_the_end_is_the_end() {
        let params = SimParams::from_sim_args(
            &args(&[
                "--epoch",
                "2024-03-20T12:00:00Z",
                "--integrator",
                "rk4",
                "--dt",
                "0.3",
                "--duration",
                "1.8",
            ]),
            false,
        )
        .expect("valid args");
        let rec = run_simulation(&params).expect("the run succeeds");
        let times = recorded_sim_times(&rec, &params.satellites[0].entity_path());
        assert_eq!(times.len(), 7, "{times:?}");
        assert_eq!(*times.last().unwrap(), 1.8, "{times:?}");
    }

    /// Satellites that end at different times each record their own end once
    /// (#562), here where neither end is within 1e-9 above an output time (see
    /// the TODO on the final-state loop of `propagate_and_record`).
    ///
    /// With no `--duration`, each satellite runs one orbit of its own, so the
    /// group's output times go past the shorter one's end; that satellite's
    /// last sample is its end time, written once.
    #[test]
    fn satellites_with_different_ends_each_end_once() {
        let params = SimParams::from_sim_args(
            &args(&["--sat", "altitude=800", "--epoch", "2024-03-20T12:00:00Z"]),
            false,
        )
        .expect("valid args");
        let rec = run_simulation(&params).expect("the run succeeds");
        for sat in &params.satellites {
            let times = recorded_sim_times(&rec, &sat.entity_path());
            assert_eq!(*times.last().unwrap(), sat.period, "{}", sat.id);
            for pair in times.windows(2) {
                assert!(pair[1] > pair[0] + 1e-9, "{}: {pair:?}", sat.id);
            }
        }
    }

    /// The controlled path logs the torque too.
    ///
    /// It records through `log_controlled_state` rather than the callback
    /// `propagate_and_record` drives, so the plain path's coverage says nothing
    /// about it: without this, deleting that call would leave the suite green.
    /// The end-to-end controlled test cannot stand in for it either — it needs
    /// the plugin guest built and steps over itself when that is absent.
    ///
    /// The satellite is assembled the way `controlled.rs`'s own tests assemble
    /// one, with a gravity-gradient torque to have something to report: the
    /// inertia is asymmetric and the attitude is turned out of the orbital
    /// frame, so the torque is not zero by symmetry.
    #[test]
    fn the_controlled_path_logs_each_model_disturbance_torque() {
        use crate::sim::controlled::ControlledSatellite;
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
        assert!(
            dynamics.model_names().contains(&"gravity_gradient"),
            "the satellite carries no torque model: {:?}",
            dynamics.model_names()
        );

        let r = body.properties().radius + 400.0;
        let v = (mu / r).sqrt();
        // 45 deg about y, where the difference between Ix and Iz makes the
        // gravity-gradient torque largest.
        let half = (std::f64::consts::FRAC_PI_8).cos();
        let plant = SpacecraftState {
            orbit: orts::orbital::OrbitalState::new(
                nalgebra::Vector3::new(r, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, v, 0.0),
            ),
            attitude: orts::attitude::AttitudeState {
                quaternion: nalgebra::Vector4::new(
                    half,
                    0.0,
                    (std::f64::consts::FRAC_PI_8).sin(),
                    0.0,
                ),
                angular_velocity: nalgebra::Vector3::zeros(),
            },
            mass: 500.0,
        };
        let state = dynamics.initial_augmented_state(plant);
        let mut sat = ControlledSatellite::for_test(dynamics, state, Box::new(Idle), body);

        let mut rec = Recording::new();
        let entity = EntityPath::parse("/world/sat/controlled");
        let tp = orts::record::timeline::TimePoint::new()
            .with_sim_time(0.0)
            .with_step(0);
        log_controlled_state(&mut rec, &entity, &tp, 0.0, &mut sat, None, false);

        let columns = csv_columns(&rec, &[&entity]);
        let header = build_csv_header(&columns);
        let column = "gravity_gradient.torque_body_y_Nm";
        let index = header
            .trim_start_matches("# ")
            .split(',')
            .position(|c| c == column)
            .unwrap_or_else(|| panic!("column '{column}' missing: {header}"));

        let mut out = Vec::new();
        write_entity_csv(&mut out, &rec, &entity, &columns).expect("csv");
        let body_text = String::from_utf8(out).expect("utf-8");
        let row = body_text
            .lines()
            .find(|l| !l.starts_with('#'))
            .expect("a data row");
        let value: f64 = row
            .split(',')
            .nth(index)
            .expect("the torque field")
            .trim()
            .parse()
            .expect("a number");
        assert!(
            value.abs() > 1e-9,
            "the gravity-gradient torque should reach the row, got {value:e}: {row}"
        );
    }

    /// The controlled path records each magnetometer's reading under its own
    /// column and the geomagnetic field beside them, at every output sample,
    /// the first included. Through an `.rrd`, since the magnetometer columns
    /// are named at run time.
    /// A satellite with attitude records the geomagnetic field even without a
    /// magnetometer, about a body with a field model; about one without, there
    /// is no field column.
    #[test]
    fn the_attitude_path_records_the_field_without_a_magnetometer() {
        let header_for = |body: &str| {
            let toml = format!(
                r#"
body = "{body}"
dt = 1.0
output_interval = 1.0
duration = 2.0
epoch = "2024-03-20T12:00:00Z"

[[satellites]]
id = "a"
orbit = {{ type = "circular", altitude = 500 }}
attitude = {{ inertia_diag = [10, 10, 10], mass = 50 }}
"#
            );
            let config: crate::config::SimConfig = toml::from_str(&toml).expect("parses");
            let params = SimParams::from_config(&config).expect("builds params");
            let rec = run_spacecraft_simulation(&params).expect("runs");
            let entity = params.satellites[0].entity_path();
            build_csv_header(&csv_columns(&rec, &[&entity]))
        };
        let earth = header_for("earth");
        assert!(earth.contains("geomag_body_x_T"), "{earth}");
        assert!(!earth.contains("magnetometer."), "{earth}");
        let mars = header_for("mars");
        assert!(!mars.contains("geomag_body"), "{mars}");
    }

    /// A satellite with attitude but no controller records its magnetometer
    /// too, from the first sample on. With no noise and no onboard field, the
    /// reading is the geomagnetic field it is recorded beside.
    #[test]
    fn the_attitude_path_records_the_magnetometer_readings() {
        let toml = r#"
body = "earth"
dt = 1.0
output_interval = 1.0
duration = 3.0
epoch = "2024-03-20T12:00:00Z"

[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [10, 10, 10], mass = 50, initial_angular_velocity = [0.01, 0.02, -0.01] }
sensors = ["magnetometer"]
"#;
        let config: crate::config::SimConfig = toml::from_str(toml).expect("parses");
        let params = SimParams::from_config(&config).expect("builds params");
        let rec = run_spacecraft_simulation(&params).expect("runs");

        let entity = params.satellites[0].entity_path();
        let columns = csv_columns(&rec, &[&entity]);
        let header = build_csv_header(&columns);
        let cols: Vec<&str> = header.trim_start_matches("# ").split(',').collect();
        let idx = |name: &str| {
            cols.iter()
                .position(|c| *c == name)
                .unwrap_or_else(|| panic!("column '{name}' missing: {header}"))
        };
        let mut out = Vec::new();
        write_entity_csv(&mut out, &rec, &entity, &columns).expect("csv");
        let text = String::from_utf8(out).expect("utf-8");
        let rows: Vec<Vec<f64>> = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            // The first cell is the entity; NaN stands in to keep the indices.
            .map(|l| {
                let (_, values) = l.split_once(',').expect("an entity cell");
                std::iter::once(f64::NAN)
                    .chain(values.split(',').map(|v| v.trim().parse().expect(v)))
                    .collect()
            })
            .collect();
        assert_eq!(rows.len(), 4, "t = 0, 1, 2, 3");
        for row in &rows {
            for axis in ["x", "y", "z"] {
                let read = row[idx(&format!("magnetometer.reading_body_{axis}_T"))];
                let geo = row[idx(&format!("geomag_body_{axis}_T"))];
                assert_eq!(read, geo, "an ideal magnetometer reads the field");
            }
            let b = row[idx("geomag_body_z_T")].abs() + row[idx("geomag_body_x_T")].abs();
            assert!(b > 1e-6, "a LEO field: {row:?}");
        }
    }

    /// What a file needs for the forces to be drawn on the satellite: each model's
    /// force and the panels it acts on, the same in both formats.
    #[test]
    fn a_recording_carries_the_forces_and_the_panels() {
        use orts::record::rerun_export::{load_rrd_data, save_as_rrd};
        let toml = r#"
body = "earth"
dt = 1.0
output_interval = 1.0
duration = 2.0
epoch = "2024-03-20T12:00:00Z"

[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 300 }
attitude = { inertia_diag = [10, 10, 10], mass = 50 }

[[satellites.panels]]
normal = [0, 1, 0]
area = 1.0
cd = 2.2
two_sided = true

[[satellites]]
id = "b"
orbit = { type = "circular", altitude = 300 }
attitude = { inertia_diag = [10, 10, 10], mass = 50 }
"#;
        let config: crate::config::SimConfig = toml::from_str(toml).expect("parses");
        let params = SimParams::from_config(&config).expect("builds params");
        let rec = run_spacecraft_simulation(&params).expect("runs");
        let served = params.satellites[0].info(&params.body, params.mu, vec![]);

        let mut csv = Vec::new();
        write_recording_as_csv(&mut csv, &rec).expect("csv");
        let csv = String::from_utf8(csv).expect("utf-8");
        let panels = csv
            .lines()
            .find_map(|line| line.strip_prefix("# panels = "))
            .expect("the panels are in the header");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(panels).expect("JSON"),
            serde_json::json!([{ "entity": "/world/sat/a", "panels": served.panels }]),
            "b has none"
        );
        assert_eq!(served.panels.len(), 2);

        let path = std::env::temp_dir().join(format!("orts_forces_{}.rrd", std::process::id()));
        let path = path.to_str().expect("utf-8");
        save_as_rrd(&rec, "test", path).expect("save");
        let data = load_rrd_data(path).expect("load");
        let _ = std::fs::remove_file(path);
        assert_eq!(data.metadata.panels, rec.metadata.panels);

        let header = csv.lines().find(|l| l.starts_with("# entity,")).unwrap();
        let column = header
            .split(',')
            .position(|c| c == "panel_drag.force_body_y_N")
            .expect("a force column");
        let rows = csv.lines().filter(|l| l.starts_with("/world/sat/a,"));
        let mut read = data
            .rows
            .iter()
            .filter(|row| row.entity_path.as_deref() == Some("/world/sat/a"));
        for line in rows {
            let row = read.next().expect("as many rows in the .rrd");
            let drag = row.model_loads.iter().find(|l| l.model == "panel_drag");
            let drag = drag.expect("the drag is there").force;
            let cell: f64 = line.split(',').nth(column).unwrap().trim().parse().unwrap();
            let error = (cell / drag[1] - 1.0).abs();
            assert!(error < 1e-9, "{cell} and {}", drag[1]);
            // The satellite moves along +Y, into the panel.
            assert!(cell < -1e-4, "{cell} N");
        }
        assert!(read.next().is_none());
    }

    /// With `record_panel_forces`, the force on each panel is recorded as `orts serve`
    /// sends it: together they are the model's force, and about the centre of mass its
    /// torque. Without it, none is.
    #[test]
    fn the_force_on_each_panel_is_recorded_when_asked_for() {
        use orts::record::rerun_export::{load_rrd_data, save_as_rrd};
        let run = |record: bool| {
            let toml = format!(
                r#"
body = "earth"
dt = 1.0
output_interval = 100.0
duration = 3000.0
epoch = "2024-03-20T12:00:00Z"
record_panel_forces = {record}

[[satellites]]
id = "a"
orbit = {{ type = "circular", altitude = 300 }}
attitude = {{ inertia_diag = [10, 10, 10], mass = 50, initial_angular_velocity = [0.0, 0.01, 0.0] }}

[[satellites.panels]]
normal = [0, 1, 0]
in_plane_x = [1, 0, 0]
half_extent = [0.5, 0.5]
cd = 2.2
two_sided = true
cp_offset = [0.3, 0.1, 0.0]

[[satellites.panels]]
normal = [1, 1, 0]
in_plane_x = [0, 0, 1]
half_extent = [0.5, 0.5]
cd = 2.2
two_sided = true
cp_offset = [0.0, 1.5, 0.2]
"#
            );
            let config: crate::config::SimConfig = toml::from_str(&toml).expect("parses");
            config.validate().expect("valid");
            let params = SimParams::from_config(&config).expect("builds params");
            let rec = run_spacecraft_simulation(&params).expect("runs");
            let path = std::env::temp_dir().join(format!(
                "orts_panel_forces_{record}_{}.rrd",
                std::process::id()
            ));
            let path = path.to_str().expect("utf-8");
            save_as_rrd(&rec, "test", path).expect("save");
            let data = load_rrd_data(path).expect("load");
            let _ = std::fs::remove_file(path);
            data
        };

        let mut most = 0;
        let mut moved = false;
        let data = run(true);
        assert_eq!(data.metadata.panels[0].panels.len(), 4);
        for row in &data.rows {
            for load in &row.model_loads {
                if !load.model.starts_with("panel_") {
                    assert_eq!(load.panels, [], "{} has no panels", load.model);
                    continue;
                }
                let vector = nalgebra::Vector3::from;
                let (mut force, mut torque) = (vector([0.0; 3]), vector([0.0; 3]));
                for on in &load.panels {
                    force += vector(on.force);
                    torque += vector(on.point).cross(&vector(on.force));
                    let centre = data.metadata.panels[0].panels[on.panel].center_m;
                    moved |= (vector(on.point) - vector(centre)).norm() > 1e-3;
                }
                assert!((force - vector(load.force)).norm() < 1e-15, "{load:?}");
                assert!((torque - vector(load.torque)).norm() < 1e-15);
                most = most.max(load.panels.len());
            }
        }
        assert_eq!(most, 2, "one side of each of the two");
        assert!(
            moved,
            "one shades the other, which moves where the force acts"
        );

        let without = run(false);
        assert!(without.rows.iter().any(|row| !row.model_loads.is_empty()));
        for load in without.rows.iter().flat_map(|row| &row.model_loads) {
            assert_eq!(load.panels, []);
        }
    }

    /// A CubeSat's drag is a few nN and its torque a thousandth of that.
    #[test]
    fn a_small_force_keeps_its_digits_in_the_csv() {
        for (field, value) in [
            ("panel_drag.force_body_x_N", 1.234_567_891e-9),
            ("panel_drag.torque_body_x_Nm", -1.234_567_891e-12),
            ("panel_drag.force_body_y_N", 0.0),
        ] {
            assert_eq!(csv_value(field, value).parse::<f64>(), Ok(value), "{field}");
        }
        assert_eq!(csv_value("q_w", 0.5), "0.5000000000");
    }

    /// Without a controller nothing commands the MTQ, so a magnetometer
    /// coupled to it reads the rods off: the geomagnetic field.
    #[test]
    fn the_attitude_path_reads_an_uncommanded_mtq_as_off() {
        let toml = r#"
body = "earth"
dt = 1.0
output_interval = 1.0
duration = 2.0
epoch = "2024-03-20T12:00:00Z"

[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 500 }
attitude = { inertia_diag = [10, 10, 10], mass = 50 }
sensors = [{ type = "magnetometer", mtq_coupling = [[1e-5, 0, 0], [0, 1e-5, 0], [0, 0, 1e-5]] }]
magnetorquers = { type = "three_axis", max_moment = 10.0 }
"#;
        let config: crate::config::SimConfig = toml::from_str(toml).expect("parses");
        config.validate().expect("valid");
        let params = SimParams::from_config(&config).expect("builds params");
        let rec = run_spacecraft_simulation(&params).expect("runs");

        let entity = params.satellites[0].entity_path();
        let columns = csv_columns(&rec, &[&entity]);
        let header = build_csv_header(&columns);
        let cols: Vec<&str> = header.trim_start_matches("# ").split(',').collect();
        let idx = |name: &str| cols.iter().position(|c| *c == name).expect(name);
        let mut out = Vec::new();
        write_entity_csv(&mut out, &rec, &entity, &columns).expect("csv");
        let text = String::from_utf8(out).expect("utf-8");
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let row: Vec<&str> = line.split(',').map(str::trim).collect();
            assert_eq!(
                row[idx("magnetometer.reading_body_x_T")],
                row[idx("geomag_body_x_T")],
                "the rods are off"
            );
        }
    }

    #[test]
    fn the_controlled_path_records_the_magnetometer_readings() {
        use crate::sim::controlled::ControlledSatellite;
        use orts::plugin::{Command, PluginController, PluginError, TickInput};
        use orts::record::rerun_export::{load_as_recording, save_as_rrd};
        use orts::record::timeline::TimePoint;
        use orts::sensor::Magnetometer;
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
            nalgebra::Matrix3::identity(),
            None,
        )
        .expect("Earth has a Sun ephemeris");
        let r = body.properties().radius + 400.0;
        let plant = SpacecraftState {
            orbit: orts::orbital::OrbitalState::new(
                nalgebra::Vector3::new(r, 0.0, 0.0),
                nalgebra::Vector3::new(0.0, (mu / r).sqrt(), 0.0),
            ),
            attitude: orts::attitude::AttitudeState::identity(),
            mass: 50.0,
        };
        let state = dynamics.initial_augmented_state(plant);
        let mut sat = ControlledSatellite::for_test(dynamics, state, Box::new(Idle), body);
        let field = orts::magnetic::igrf_field_for_body(body);
        sat.sensors.magnetometers = vec![
            Magnetometer::new(std::sync::Arc::clone(&field)),
            Magnetometer::new(std::sync::Arc::clone(&field)),
        ];
        sat.geomagnetic_truth = Some(Magnetometer::new(field));
        let expected = sat
            .magnetometer_telemetry(0.0, None)
            .expect("magnetometers are mounted");

        let mut rec = Recording::new();
        let entity = EntityPath::parse("/world/sat/sensed");
        let tp = TimePoint::new().with_sim_time(0.0).with_step(0);
        log_controlled_state(&mut rec, &entity, &tp, 0.0, &mut sat, None, false);

        let path = std::env::temp_dir().join(format!(
            "orts_magnetometer_{}_{:?}.rrd",
            std::process::id(),
            std::thread::current().id()
        ));
        let path_str = path.to_str().unwrap().to_string();
        save_as_rrd(&rec, "orts-magnetometer-test", &path_str).expect("save");
        let loaded = load_as_recording(&path_str).expect("load");
        let _ = std::fs::remove_file(&path);

        let columns = csv_columns(&loaded, &[&entity]);
        let header = build_csv_header(&columns);
        let cols: Vec<&str> = header.trim_start_matches("# ").split(',').collect();
        let idx = |name: &str| {
            cols.iter()
                .position(|c| *c == name)
                .unwrap_or_else(|| panic!("column '{name}' missing: {header}"))
        };
        let mut out = Vec::new();
        write_entity_csv(&mut out, &loaded, &entity, &columns).expect("csv");
        let text = String::from_utf8(out).expect("utf-8");
        let row: Vec<&str> = text
            .lines()
            .find(|l| !l.starts_with('#'))
            .expect("a data row")
            .split(',')
            .map(str::trim)
            .collect();
        let field_at = |name: &str| -> f64 { row[idx(name)].parse().expect(name) };

        // The CSV writes ten decimals, so compare to 1e-10 T.
        let b = expected
            .geomagnetic_field_body
            .expect("Earth's field is modelled");
        for (name, value) in [
            ("geomag_body_x_T", b.x),
            ("geomag_body_z_T", b.z),
            ("magnetometer.reading_body_y_T", expected.readings[0].y),
            ("magnetometer.2.reading_body_x_T", expected.readings[1].x),
        ] {
            assert!(
                (field_at(name) - value).abs() <= 1e-10,
                "{name}: {} vs {value}",
                field_at(name)
            );
        }
        assert!(b.norm() > 1e-5, "a LEO field: {b:?}");
    }

    /// The config path rejects a tolerance the search cannot narrow to, and a
    /// command line says the same thing: reaching `RootSearch` with it fails
    /// only once a walk starts, which for a long run is after the output file
    /// exists.
    #[test]
    fn validate_sim_args_rejects_an_unusable_search_tolerance() {
        assert!(validate_sim_args(&args(&["--root-t-tolerance", "1e-6"])).is_ok());
        // Joined with `=`, so a negative value is a value rather than a flag.
        for bad in [
            "--root-t-tolerance=0",
            "--root-t-tolerance=-1e-3",
            "--root-t-tolerance=NaN",
            "--root-t-tolerance=inf",
        ] {
            let err = validate_sim_args(&args(&[bad])).unwrap_err();
            assert!(
                err.contains("root_t_tolerance"),
                "{bad} is named by the error, which said: {err}"
            );
        }
    }

    /// `--gravity-field` gets the `[gravity_field]` structural rules on the
    /// direct-CLI path too, phrased as flags, before any file is opened.
    #[test]
    fn validate_sim_args_applies_gravity_field_rules() {
        assert!(validate_sim_args(&args(&["--gravity-field", "x.gfc"])).is_ok());
        let moon =
            validate_sim_args(&args(&["--body", "moon", "--gravity-field", "x.gfc"])).unwrap_err();
        assert!(moon.contains("Earth-only"), "{moon}");
        let deg = validate_sim_args(&args(&[
            "--gravity-field",
            "x.gfc",
            "--gravity-degree",
            "1",
        ]))
        .unwrap_err();
        assert!(deg.contains("--gravity-degree must be >= 2"), "{deg}");
        let ord = validate_sim_args(&args(&[
            "--gravity-field",
            "x.gfc",
            "--gravity-degree",
            "8",
            "--gravity-order",
            "9",
        ]))
        .unwrap_err();
        assert!(ord.contains("--gravity-order (9) must not exceed"), "{ord}");
        // A truncation without a field no longer reaches `validate_sim_args`:
        // `SimArgs` declares that `--gravity-degree` requires `--gravity-field`,
        // so clap refuses the command line first.
        let alone =
            SimArgs::try_parse_from(["orts", "--sat", "altitude=500", "--gravity-degree", "8"])
                .expect_err("a truncation needs a field");
        assert_eq!(
            alone.kind(),
            clap::error::ErrorKind::MissingRequiredArgument,
            "{alone}"
        );
        assert!(alone.to_string().contains("--gravity-field"), "{alone}");
        let empty = validate_sim_args(&args(&["--gravity-field", ""])).unwrap_err();
        assert!(
            empty.contains("--gravity-field must not be empty"),
            "{empty}"
        );
    }

    /// How clap answers `orts run <extra>`: `None` when it accepts the command
    /// line, else the kind of refusal and the message it prints.
    fn run_refusal(extra: &[&str]) -> Option<(clap::error::ErrorKind, String)> {
        use clap::Parser;
        let mut argv = vec!["orts", "run"];
        argv.extend_from_slice(extra);
        crate::cli::Cli::try_parse_from(argv)
            .err()
            .map(|e| (e.kind(), e.render().to_string()))
    }

    /// A config-backed run names the gravity flags it cannot honor instead of
    /// running the zonal model behind them.
    #[test]
    fn config_backed_run_refuses_gravity_flags() {
        assert_eq!(run_refusal(&["--config", "m.toml"]), None);
        let (kind, msg) = run_refusal(&[
            "--config",
            "m.toml",
            "--gravity-field",
            "x.gfc",
            "--gravity-order",
            "8",
        ])
        .expect("must refuse");
        assert_eq!(kind, clap::error::ErrorKind::ArgumentConflict, "{msg}");
        assert!(msg.contains("--config"), "{msg}");
        assert!(
            msg.contains("--gravity-field") || msg.contains("--gravity-order"),
            "{msg}"
        );
    }

    /// `--frame simple-eci` next to a config is a disagreement, not a no-op:
    /// the flag is named even though its value is the default (a `gcrs`
    /// config would otherwise win behind an explicit `simple-eci`).
    #[test]
    fn an_explicit_frame_flag_is_refused_next_to_a_config_even_at_its_default() {
        let (kind, msg) = run_refusal(&["--config", "m.toml", "--frame", "simple-eci"])
            .expect("an explicitly written --frame must be named");
        assert_eq!(kind, clap::error::ErrorKind::ArgumentConflict, "{msg}");
        assert!(msg.contains("--frame"), "{msg}");
        // No flag at all stays inert.
        assert_eq!(run_refusal(&["--config", "m.toml"]), None);
    }

    /// A config-backed run refuses the tuning flags it would drop (#550).
    ///
    /// `run --config` builds its simulation from the config alone, so
    /// `--dt 1` beside it used to be integrated at the config's `dt` without a
    /// word — measured: a fixed-step run gave the same output to the last
    /// digit with and without the flag. The flags the run does apply on top
    /// of a config, the three plugin-backend ones, stay accepted.
    #[test]
    fn a_config_backed_run_refuses_the_tuning_flags_it_would_drop() {
        for extra in [
            vec!["--dt", "1"],
            vec!["--dt", "10"],
            vec!["--output-interval", "1"],
            vec!["--duration", "120"],
            vec!["--integrator", "rk4"],
            vec!["--atol", "1e-6"],
            vec!["--sat", "altitude=400"],
        ] {
            let mut argv = vec!["--config", "m.toml"];
            argv.extend_from_slice(&extra);
            let (kind, msg) =
                run_refusal(&argv).unwrap_or_else(|| panic!("{extra:?} beside --config"));
            assert_eq!(kind, clap::error::ErrorKind::ArgumentConflict, "{msg}");
            assert!(msg.contains(extra[0]), "{} is named: {msg}", extra[0]);
        }
        assert_eq!(
            run_refusal(&[
                "--config",
                "m.toml",
                "--plugin-backend",
                "sync",
                "--plugin-backend-threshold",
                "64",
                "--plugin-backend-async-mode",
                "deterministic",
            ]),
            None,
            "the plugin-backend flags are applied on top of a config"
        );
    }

    /// Which of several dropped flags the error names depends on where
    /// `--config` sits.
    ///
    /// clap checks the flags in the order they were written and reports the
    /// first one with a conflict. With `--config` first, that is `--config`,
    /// and clap lists every flag it conflicts with; with a tuning flag first,
    /// that flag alone is named, and the others appear only in the usage line
    /// that follows. So one error does not always name every dropped flag —
    /// this pins what clap does, so an upgrade that changes it is noticed.
    #[test]
    fn the_flags_an_error_names_depend_on_where_the_config_sits() {
        let error_of = |extra: &[&str]| {
            let (_, msg) = run_refusal(extra).expect("refused");
            msg.split_once("Usage:")
                .map(|(error, _)| error.to_string())
                .unwrap_or(msg)
        };

        let first = error_of(&["--config", "m.toml", "--dt", "1", "--atol", "1e-6"]);
        assert!(
            first.contains("--dt") && first.contains("--atol"),
            "--config first: both are named: {first}"
        );

        let between = error_of(&["--dt", "1", "--config", "m.toml", "--atol", "1e-6"]);
        assert!(between.contains("--dt"), "{between}");
        assert!(
            !between.contains("--atol"),
            "a tuning flag first: only it is named: {between}"
        );
    }

    /// Without an orbit on the command line a tuning flag has nothing to
    /// apply to — `run` would take its simulation from an `orts.toml` it
    /// finds, and drop the flag behind it.
    #[test]
    fn a_tuning_flag_without_an_orbit_is_refused() {
        let (kind, msg) = run_refusal(&["--dt", "1"]).expect("--dt needs an orbit");
        assert_eq!(
            kind,
            clap::error::ErrorKind::MissingRequiredArgument,
            "{msg}"
        );
        assert!(msg.contains("--sat"), "the orbit it needs is named: {msg}");
        assert_eq!(run_refusal(&["--sat", "altitude=400", "--dt", "1"]), None);
    }

    /// A TLE given as lines needs both of them.
    ///
    /// One alone used to reach `SimParams::from_sim_args`, which panicked on
    /// the missing half.
    #[test]
    fn one_tle_line_alone_is_refused() {
        for extra in [
            vec!["--tle-line1", "1 25544U"],
            vec!["--tle-line2", "2 25544"],
        ] {
            let (kind, msg) = run_refusal(&extra).unwrap_or_else(|| panic!("{extra:?}"));
            assert_eq!(
                kind,
                clap::error::ErrorKind::MissingRequiredArgument,
                "{msg}"
            );
        }
    }

    /// Two orbits on one command line are refused, and the error names both
    /// flags (#551).
    ///
    /// `SimParams::from_sim_args` used to panic on the pair (exit 101). The
    /// two TLE lines count as one orbit here, since they name one together.
    #[test]
    fn two_orbits_are_refused() {
        let orbits = [
            ("--sat", vec!["--sat", "altitude=400"]),
            ("--tle", vec!["--tle", "x.tle"]),
            ("--omm", vec!["--omm", "x.json"]),
            (
                "--tle-line1",
                vec!["--tle-line1", "1 25544U", "--tle-line2", "2 25544"],
            ),
            ("--norad-id", vec!["--norad-id", "25544"]),
        ];
        for (_, argv) in &orbits {
            assert_eq!(run_refusal(argv), None, "{argv:?} alone is one orbit");
        }
        for (i, (first, a)) in orbits.iter().enumerate() {
            for (second, b) in &orbits[i + 1..] {
                let argv = [a.as_slice(), b.as_slice()].concat();
                let (kind, msg) = run_refusal(&argv).unwrap_or_else(|| panic!("{argv:?}"));
                assert_eq!(kind, clap::error::ErrorKind::ArgumentConflict, "{msg}");
                // The usage line echoes every flag written, so only the error
                // above it shows which flags clap names.
                let error = msg.split_once("Usage:").map_or(msg.as_str(), |(e, _)| e);
                for flag in [first, second] {
                    // `<` ends the flag, so `--tle` does not match `--tle-line1`.
                    assert!(
                        error.contains(&format!("{flag} <")),
                        "{flag} is named: {error}"
                    );
                }
            }
        }
    }

    /// Truncating a gravity field needs the field.
    #[test]
    fn a_gravity_truncation_without_a_field_is_refused() {
        for extra in [
            vec!["--sat", "altitude=400", "--gravity-degree", "8"],
            vec!["--sat", "altitude=400", "--gravity-order", "8"],
        ] {
            let (kind, msg) = run_refusal(&extra).unwrap_or_else(|| panic!("{extra:?}"));
            assert_eq!(
                kind,
                clap::error::ErrorKind::MissingRequiredArgument,
                "{msg}"
            );
            assert!(msg.contains("--gravity-field"), "{msg}");
        }
    }

    /// The ground-station monitors are built in the propagation frame, so a
    /// `Gcrs` run's contact windows use the IAU 2006 Earth orientation rather
    /// than reading `Gcrs` vectors as `SimpleEci`.
    #[test]
    fn visibility_monitors_are_built_in_the_propagation_frame() {
        let cfg: crate::config::SimConfig = toml::from_str(&format!(
            "frame = \"gcrs\"\neop = '{}'\nepoch = \"2024-03-20T12:00:00Z\"\n\
             \n[[ground_station]]\nname = \"tsukuba\"\nlatitude_deg = 36.06\n\
             longitude_deg = 140.13\naltitude_km = 0.03\n\
             \n[[satellites]]\nid = \"a\"\n\
             orbit = {{ type = \"circular\", altitude = 570 }}\n",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../orts/tests/fixtures/finals2000A.sample"
            )
        ))
        .expect("valid toml");
        let params = SimParams::from_config(&cfg).expect("the EOP fixture loads");
        assert_eq!(params.frame, FrameChoice::Gcrs);
        // Both instantiations have to exist for the same params; the Gcrs one
        // is what the dispatch picks, and it carries the loaded table.
        let gcrs = build_visibility_monitors::<arika::frame::Gcrs>(&params)
            .expect("a station was configured");
        assert_eq!(gcrs.len(), 1);
        let simple = build_visibility_monitors::<arika::frame::SimpleEci>(&params)
            .expect("a station was configured");
        assert_eq!(simple.len(), 1);
    }
}
