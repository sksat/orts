use std::sync::Arc;

use arika::body::KnownBody;
use arika::elements::ParsedElementSet;
use arika::epoch::Epoch;
use utsuroi::{RootSearch, Tolerances};

use crate::cli::FrameChoice;
use crate::cli::{
    AtmosphereChoice, IntegratorChoice, PluginAsyncModeChoice, PluginBackendChoice, SimArgs,
};
use crate::config::SimConfig;
use crate::satellite::{OrbitSpec, SatelliteSpec, parse_sat_spec, try_parse_body};
use crate::tle::{fetch_tle_by_norad_id, try_fetch_tle_by_norad_id};

/// Halvings allowed beyond what the widest bracket needs.
///
/// Room for the interval near `t = 0`, where f64 keeps halving far below the
/// spacing it has anywhere else: 64 more covers the subnormal range a bracket
/// can reach there.
const HALVINGS_SPARE: u32 = 64;

/// The boundary search narrowed to `t_tolerance`, for a run of `span` in
/// steps of `dt`.
///
/// The halvings follow from the tolerance and the widest interval that can
/// hold a crossing: `⌈log₂(widest / t_tolerance)⌉` of them bring it inside the
/// tolerance, and the count is what a tolerance costs rather than a limit on
/// what it may be.
///
/// `dt` alone does not bound the interval. It is the fixed step for RK4 but
/// only the *first* step for the adaptive pair, which multiplies an accepted
/// step by up to 5 (DP45) or 6 (DOP853) and does so repeatedly — fourteen such
/// steps pass 2³². What does bound it is the propagation itself: a step is
/// clamped to the target it is walking to, so no interval is wider than the
/// gap between two targets. `span` is that bound: the run's own length where
/// it has one, and otherwise the output interval, which is how far apart the
/// targets of a run with no duration are.
///
/// Allowing halvings is not spending them: the search stops at the tolerance
/// or once halving no longer changes the interval in f64, whichever comes
/// first. Measured, `1e-30` with a 0.25 s step converges after about 48, since
/// the interval stops changing there. The count only has to be past what a
/// legitimate search needs, so that what it stops is a value behaving unlike a
/// continuous function. The spare alone is already past
/// `RootSearch::default`'s 60, so that count is not used; it is kept for the
/// pair the validators refuse, where the walk's own error is the answer.
pub fn root_search(dt: f64, span: f64, t_tolerance: f64) -> RootSearch {
    let default = RootSearch::default();
    let widest = [dt, span]
        .into_iter()
        .filter(|w| w.is_finite() && *w > 0.0)
        .fold(0.0_f64, f64::max);
    let needed = if widest > 0.0 && t_tolerance.is_finite() && t_tolerance > 0.0 {
        let halvings = (widest / t_tolerance).log2().ceil();
        // Both operands are finite and positive here, and their ratio still
        // need not be: `1e308 / 1e-300` is an infinity, whose `log2` is one
        // too. `as u32` saturates, so such a pair asks for every halving there
        // is rather than wrapping to none.
        (halvings.max(0.0) as u32).saturating_add(HALVINGS_SPARE)
    } else {
        // A pair `validate_root_t_tolerance` and `validate_time_params` refuse;
        // the walk refuses it too, and says so with its own error.
        default.max_iterations
    };
    RootSearch {
        t_tolerance,
        max_iterations: needed,
    }
}

/// The same search, with enough halvings for a bracket this wide.
///
/// [`root_search`] derives its count from what the configuration knows: the
/// run's duration, or the output interval where it has none. A propagation
/// call can be handed a target further away than that — realtime `serve` steps
/// one controller tick at a time, and a tick resolved from a plugin's own
/// sample period is not bounded by the output interval — and a step is clamped
/// to the target it walks to, so that gap is the widest bracket the call can
/// give the search. Taking the larger of the two counts means no call can
/// arrive with fewer halvings than its own span needs.
///
/// The tolerance is untouched: this is the cap that stops a value behaving
/// unlike a continuous function, not the width the search converges to.
pub fn at_least_for_span(search: RootSearch, span: f64) -> RootSearch {
    let needed = root_search(0.0, span, search.t_tolerance);
    RootSearch {
        t_tolerance: search.t_tolerance,
        max_iterations: search.max_iterations.max(needed.max_iterations),
    }
}

/// Resolved WASM plugin backend selection.
///
/// Produced by [`SimParams::resolve_plugin_backend`] from the CLI
/// choice plus the satellite count. Callers pass this to the
/// WasmPluginCache to pick between `build_sync_controller` and
/// `build_async_controller`.
#[cfg(feature = "plugin-wasm")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedPluginBackend {
    Sync,
    #[cfg(feature = "plugin-wasm-async")]
    Async,
}

/// Default multiplier applied to `available_parallelism()` when the
/// user does not provide `--plugin-backend-threshold`. At 8 cores
/// this yields a threshold of 256 satellites, which comfortably sits
/// inside the "sync is still fine" band identified in the perf
/// review (≤ a few hundred OS threads).
///
/// TODO: revisit this default. The constellation-phasing bench
/// (N = 1, 8, 64 on a 16-thread CPU, sample_period = 0.1) found that
/// async is already ~5× faster than sync from N = 8 because async
/// throughput mode runs each satellite's control step in parallel
/// via `rayon` (see cli/src/commands/run.rs parallel_step path),
/// whereas sync's sim loop iterates satellites sequentially. The
/// crossover is likely near N ≈ cores, not cores × 32. Before
/// changing the default, measure with sample_period = 1.0 and with
/// heavier plugins so we don't regress plugins where per-call cost
/// dominates. Note the `.max(32)` floor in `default_auto_threshold()`
/// also pins the effective threshold to ≥ 32 regardless of this
/// constant.
#[cfg(feature = "plugin-wasm")]
const DEFAULT_THRESHOLD_PER_CORE: usize = 32;

#[cfg(feature = "plugin-wasm")]
fn resolve_plugin_backend_inner(
    choice: PluginBackendChoice,
    threshold_override: Option<usize>,
    n_sats: usize,
) -> ResolvedPluginBackend {
    let threshold = threshold_override.unwrap_or_else(default_auto_threshold);

    match choice {
        PluginBackendChoice::Sync => {
            log::info!("WASM backend = sync (forced by --plugin-backend=sync)");
            ResolvedPluginBackend::Sync
        }
        PluginBackendChoice::Async => {
            #[cfg(feature = "plugin-wasm-async")]
            {
                log::info!("WASM backend = async (forced by --plugin-backend=async)");
                ResolvedPluginBackend::Async
            }
            #[cfg(not(feature = "plugin-wasm-async"))]
            {
                log::warn!(
                    "--plugin-backend=async requested but this binary was built \
                     without the plugin-wasm-async feature; falling back to sync"
                );
                ResolvedPluginBackend::Sync
            }
        }
        PluginBackendChoice::Auto => {
            #[cfg(feature = "plugin-wasm-async")]
            {
                if n_sats > threshold {
                    log::info!(
                        "WASM backend = async (auto: n_sats={n_sats} > threshold={threshold})"
                    );
                    return ResolvedPluginBackend::Async;
                }
            }
            log::info!("WASM backend = sync (auto: n_sats={n_sats} <= threshold={threshold})");
            ResolvedPluginBackend::Sync
        }
    }
}

#[cfg(feature = "plugin-wasm")]
fn default_auto_threshold() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    (cores * DEFAULT_THRESHOLD_PER_CORE).max(32)
}

/// The element-set epoch of the first TLE/OMM satellite, if any.
///
/// Used to default the simulation epoch when no `--epoch` is given. With a
/// single TLE/OMM this makes tsince = 0 (no SGP4 extrapolation). With several
/// element sets only the first one is at tsince = 0; the others are propagated
/// from the shared simulation epoch, so their elements *are* extrapolated by
/// the epoch difference. An explicit `--epoch` likewise extrapolates all of
/// them.
fn element_set_epoch(satellites: &[SatelliteSpec]) -> Option<Epoch> {
    satellites.iter().find_map(|s| match &s.orbit {
        OrbitSpec::ElementSet { elements, .. } => Some(elements.fields().epoch),
        OrbitSpec::Circular { .. } => None,
    })
}

/// SGP4/TEME is Earth-centered (WGS72 geopotential, TEME output frame), so a
/// TLE/OMM initial state is only physically meaningful about Earth. Reject the
/// combination of a non-Earth central body with any TLE/OMM orbit up front, so
/// we never integrate an Earth-relative SGP4 state under a foreign body's μ,
/// radius and perturbation set (which would silently produce nonsense).
pub(crate) fn validate_element_set_body(
    body: KnownBody,
    satellites: &[SatelliteSpec],
) -> Result<(), String> {
    if satellites
        .iter()
        .any(|s| matches!(s.orbit, OrbitSpec::ElementSet { .. }))
    {
        return ensure_body_carries_an_element_set(body);
    }
    Ok(())
}

/// Reject a satellite whose derived orbital period is not a usable end time.
///
/// The period is derived — `2 pi sqrt(r0^3 / mu)` for a circular orbit,
/// `2 pi / n` from an element set's mean motion — and every mode takes it as a
/// satellite's
/// end time when `--duration` is absent, so a value that is not positive and
/// finite means something different on each of them: `orts run`'s orbit-only
/// and spacecraft paths take `duration.unwrap_or(period)` per satellite and
/// never finish, and the controlled path skips it when it picks the fleet's
/// horizon (so a fleet of one runs the historical 3600 s, and a mixed fleet
/// ends before the satellite has flown an orbit). It also reaches the CSV
/// header, the recording's `meta/sim/period` and the WebSocket
/// `SatelliteInfo`.
///
/// Measured before this check existed:
/// `orbit = { type = "circular", altitude = 1e103 }` was accepted by the
/// config's own validation, `r0^3` overflowed and the period was infinite.
pub(crate) fn validate_derived_periods(satellites: &[SatelliteSpec]) -> Result<(), String> {
    for sat in satellites {
        ensure_usable_period(&sat.id, sat.period)?;
    }
    Ok(())
}

/// The check [`validate_derived_periods`] makes for one satellite.
///
/// Shared with [`crate::config::SimConfig::validate`], which derives the
/// period of a circular orbit from the body it names, so `orts config
/// validate` refuses what a run would.
pub(crate) fn ensure_usable_period(id: &str, period: f64) -> Result<(), String> {
    if period.is_finite() && period > 0.0 {
        return Ok(());
    }
    Err(format!(
        "Satellite '{id}' has an orbital period of {period}, which no run can use as an end \
         time. It is derived from the orbit (2 pi sqrt(r0^3 / mu) for a circular orbit, \
         2 pi / n from a TLE's or OMM's mean motion), so an orbit this large overflows it: \
         give an orbit whose period is a positive finite number."
    ))
}

/// The half of [`validate_element_set_body`] that a config settles on its own.
///
/// Shared with [`crate::config::SimConfig::validate`], which knows a satellite
/// declares `tle` or `norad` without building the spec — building it would fetch
/// a `norad_id` over the network. Reaching this only through `SimParams` meant
/// `orts config validate` called a non-Earth TLE config valid and `orts run
/// --config` then panicked on it.
pub(crate) fn ensure_body_carries_an_element_set(body: KnownBody) -> Result<(), String> {
    if body == KnownBody::Earth {
        return Ok(());
    }
    Err(format!(
        "TLE/OMM orbits are Earth-centered (SGP4/TEME, WGS72) and cannot be \
         propagated about {body:?}; use the Earth body or specify Keplerian elements"
    ))
}

/// `--epoch` / `epoch =` as an [`Epoch`], with the message both constructors
/// used to panic with.
fn parse_epoch(s: &str) -> Result<Epoch, String> {
    Epoch::from_iso8601(s).ok_or_else(|| {
        format!("Invalid epoch format: {s}. Expected ISO 8601 (e.g. 2024-03-20T12:00:00Z)")
    })
}

/// Simulation parameters derived from CLI arguments.
pub struct SimParams {
    pub body: KnownBody,
    pub mu: f64,
    pub dt: f64,
    pub output_interval: f64,
    pub stream_interval: f64,
    pub epoch: Option<Epoch>,
    pub duration: Option<f64>,
    pub satellites: Vec<SatelliteSpec>,
    /// パネルごとの力も記録するか (config の `record_panel_forces`)。
    pub record_panel_forces: bool,
    /// 時刻指定コマンドシーケンス（config transport）。CLI 引数経由では空。
    pub commands: Vec<crate::config::CommandConfig>,
    /// 地上局（contact window 検出用）。config ファイル経由でのみ設定。
    pub ground_stations: Vec<orts::visibility::GroundStation>,
    pub integrator: IntegratorChoice,
    pub tolerances: Tolerances,
    /// How closely the propagation locates the time a state reaches a limit.
    ///
    /// Every path that walks with boundaries takes this: the groups through
    /// `with_root_search`, the controlled path through `propagate_controlled`.
    pub root_search: RootSearch,
    pub atmosphere: AtmosphereChoice,
    pub f107: f64,
    pub ap: f64,
    pub space_weather_provider: Option<Arc<tobari::CssiSpaceWeather>>,
    /// Inertial frame the orbit is propagated in.
    pub frame: FrameChoice,
    /// Observed Earth Orientation Parameters for `frame = gcrs`. `None` means
    /// the frame needs none (`simple-eci`) or `eop = "zero"` was asked for.
    /// Shared by every model that orients the Earth.
    pub eop: Option<Arc<arika::earth::eop::EopTable>>,
    /// Spherical-harmonic gravity field (`--gravity-field` / `[gravity_field]`),
    /// already truncated. `Some` replaces `ZonalGravity` and is where `mu`
    /// came from. Shared by every satellite's system (`Arc`).
    pub gravity_field: Option<Arc<tobari::gravity::SphericalHarmonicField>>,
    /// User-selected plugin backend from the CLI (or `Auto`).
    /// Only consulted when `plugin-wasm` is enabled.
    #[cfg_attr(not(feature = "plugin-wasm"), allow(dead_code))]
    pub plugin_backend_choice: PluginBackendChoice,
    /// Optional threshold override from the CLI.
    #[cfg_attr(not(feature = "plugin-wasm"), allow(dead_code))]
    pub plugin_backend_threshold: Option<usize>,
    /// Async backend execution mode (deterministic vs throughput).
    /// Only consulted when `plugin-wasm-async` is enabled and the
    /// resolved backend is async.
    #[cfg_attr(not(feature = "plugin-wasm-async"), allow(dead_code))]
    pub plugin_backend_async_mode: PluginAsyncModeChoice,
}

impl SimParams {
    /// Resolve the WASM plugin backend for this parameter set based
    /// on the user's CLI choice and the current satellite count.
    #[cfg(feature = "plugin-wasm")]
    pub fn resolve_plugin_backend(&self) -> ResolvedPluginBackend {
        resolve_plugin_backend_inner(
            self.plugin_backend_choice,
            self.plugin_backend_threshold,
            self.satellites.len(),
        )
    }

    /// Resolve the async-backend execution mode requested by the CLI.
    /// Only meaningful when the resolved backend is async.
    #[cfg(feature = "plugin-wasm-async")]
    pub fn resolve_async_mode(&self) -> orts::plugin::wasm::AsyncMode {
        match self.plugin_backend_async_mode {
            PluginAsyncModeChoice::Deterministic => orts::plugin::wasm::AsyncMode::Deterministic,
            PluginAsyncModeChoice::Throughput => orts::plugin::wasm::AsyncMode::Throughput,
        }
    }
}

impl SimParams {
    /// The integrator the config asks for, as the group and the controlled loop
    /// both take it.
    ///
    /// One place so the three propagation paths cannot disagree: `orts run`'s
    /// orbit-only and spacecraft groups, `orts serve`'s groups, and the
    /// controlled loop that both of those commands share. `--json` reports
    /// `integrator` from the same field, so the report follows whatever runs.
    pub fn integrator_config(&self) -> orts::group::IntegratorConfig {
        match self.integrator {
            IntegratorChoice::Rk4 => orts::group::IntegratorConfig::Rk4 { dt: self.dt },
            IntegratorChoice::Dp45 => orts::group::IntegratorConfig::Dp45 {
                dt: self.dt,
                tolerances: self.tolerances.clone(),
            },
            IntegratorChoice::Dop853 => orts::group::IntegratorConfig::Dop853 {
                dt: self.dt,
                tolerances: self.tolerances.clone(),
            },
        }
    }

    /// The central body's gravity as `orts::setup` takes it: the point-mass GM
    /// and the oblateness model in one value, so the two cannot disagree.
    /// `mu` stays on `SimParams` for everything that only needs the number
    /// (initial states, metadata); `resolve_mu` keeps it equal to this GM.
    pub fn central_gravity(&self) -> orts::setup::CentralGravity {
        match &self.gravity_field {
            Some(field) => orts::setup::CentralGravity::Harmonic(Arc::clone(field)),
            None => orts::setup::CentralGravity::Zonal { mu: self.mu },
        }
    }

    /// Build an atmosphere model from the current parameters.
    pub fn build_atmosphere_model(&self) -> Option<Box<dyn tobari::AtmosphereModel>> {
        match self.atmosphere {
            AtmosphereChoice::Exponential => None, // use default
            AtmosphereChoice::HarrisPriester => Some(Box::new(tobari::HarrisPriester::new())),
            AtmosphereChoice::Nrlmsise00 => {
                let provider: Box<dyn tobari::SpaceWeatherProvider> =
                    match &self.space_weather_provider {
                        Some(cssi) => Box::new((**cssi).clone()),
                        None => Box::new(tobari::ConstantWeather::new(self.f107, self.ap)),
                    };
                Some(Box::new(tobari::Nrlmsise00::new(provider)))
            }
        }
    }
}

impl SimParams {
    /// Build SimParams from CLI arguments.
    /// `is_serve`: when true and no orbit args are given, defaults to SSO+ISS.
    ///
    /// Loads the resources the arguments name (`--gravity-field`, `--eop`)
    /// itself, so a missing or malformed file is an `Err` here rather than a
    /// panic — the same constructor serves `orts run`, `orts serve` and the
    /// tests, and a resource added later is a new load inside, not a new
    /// parameter at every call site.
    pub fn from_sim_args(args: &SimArgs, is_serve: bool) -> Result<Self, String> {
        let body =
            try_parse_body(&args.body).ok_or_else(|| format!("Unknown body: {}", args.body))?;
        let gravity_field = Self::load_gravity_field(
            args.gravity_field.as_deref(),
            args.gravity_degree,
            args.gravity_order,
        )?;
        let eop = Self::load_eop(args.eop.as_deref())?;
        // `mu` is the field's GM when one is configured, and it sizes every
        // satellite's period and initial state below — so it is resolved
        // before the satellites.
        let mu = Self::resolve_mu(body, gravity_field.as_deref());

        // An explicit `--epoch` wins; `None` defers the default — a TLE/OMM
        // orbit without `--epoch` starts at its element-set epoch (resolved
        // after the satellites are built, below).
        let epoch = args.epoch.as_ref().map(|s| parse_epoch(s)).transpose()?;

        let satellites = if !args.sats.is_empty() {
            // --sat flags provided: parse each spec. clap refuses another orbit
            // beside them (`SimArgs`); this guards a `SimArgs` built without it.
            if args.tle.is_some()
                || args.omm.is_some()
                || args.tle_line1.is_some()
                || args.tle_line2.is_some()
                || args.norad_id.is_some()
            {
                return Err(
                    "Cannot specify both --sat and --tle / --omm / --tle-line1 / --tle-line2 / --norad-id"
                        .to_string(),
                );
            }
            args.sats
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let mut spec =
                        parse_sat_spec(s, body, mu).map_err(|e| format!("--sat {s}: {e}"))?;
                    if spec.id.is_empty() || spec.id == "auto" {
                        spec.id = format!("sat-{i}");
                    }
                    Ok(spec)
                })
                .collect::<Result<_, String>>()?
        } else {
            // No --sat flags: use legacy single-satellite args
            let element_set_opt = Self::parse_orbit_from_args(args)?;

            if let Some(parsed) = element_set_opt {
                let elements = parsed.elements;
                let period = elements.period();
                let sat_name = parsed.object_name.clone();
                vec![SatelliteSpec {
                    id: "default".to_string(),
                    name: sat_name,
                    orbit: OrbitSpec::ElementSet { elements },
                    period,
                    ballistic_coeff: None,
                    srp_area_to_mass: None,
                    srp_cr: None,
                    disturbances: Default::default(),
                    panels: None,
                    attitude_config: None,
                    shape: None,
                    controller_config: None,
                    sensors: None,
                    rw_config: None,
                    mtq_config: None,
                    thruster_config: None,
                    joint_devices: Default::default(),
                    streams: Vec::new(),
                }]
            } else if is_serve {
                // serve with no explicit orbit → SSO + ISS default
                Self::default_serve_satellites(body, mu)
            } else {
                // No orbit specification — caller should have
                // checked before reaching here (orts run errors out).
                vec![]
            }
        };

        let output_interval = args.output_interval.unwrap_or(args.dt);
        // `min` keeps the clamp bounds ordered so an unvalidated arg set
        // cannot panic here; see the matching note in `from_config`.
        let stream_interval = args
            .stream_interval
            .unwrap_or(output_interval)
            .clamp(args.dt.min(output_interval), output_interval);

        // Resolve the deferred epoch: an explicit `--epoch` wins; otherwise it
        // defaults to the first TLE/OMM's element-set epoch (tsince = 0 for
        // that satellite only — see `element_set_epoch`); otherwise "now".
        let epoch = epoch
            .or_else(|| element_set_epoch(&satellites))
            .or_else(|| Some(Epoch::now()));

        validate_element_set_body(body, &satellites)?;
        validate_derived_periods(&satellites)?;

        Ok(Self {
            body,
            mu,
            dt: args.dt,
            output_interval,
            stream_interval,
            epoch,
            duration: args.duration,
            satellites,
            // Panels come from a config file only, as the command timeline does.
            record_panel_forces: false,
            commands: Vec::new(),
            ground_stations: Vec::new(),
            integrator: args.integrator,
            tolerances: Tolerances {
                atol: args.atol,
                rtol: args.rtol,
            },
            root_search: root_search(
                args.dt,
                // A run with no duration still walks to a target every output
                // interval, so that is what bounds a bracket there — `dt` is
                // not it, and the spare does not cover the difference: a
                // millionth of a second step with a one-second output interval
                // and a tolerance below it needs the halvings of the interval.
                args.duration.unwrap_or(0.0).max(output_interval),
                args.root_t_tolerance,
            ),
            atmosphere: args.atmosphere,
            f107: args.f107,
            ap: args.ap,
            space_weather_provider: Self::load_space_weather(args.space_weather.as_deref())?,
            frame: args.frame(),
            eop,
            gravity_field,
            plugin_backend_choice: args.plugin_backend,
            plugin_backend_threshold: args.plugin_backend_threshold,
            plugin_backend_async_mode: args
                .plugin_backend_async_mode
                .unwrap_or_else(|| PluginAsyncModeChoice::unspecified(is_serve)),
        })
    }

    /// Build SimParams from a config file.
    ///
    /// Loads `[gravity_field]` and `eop` itself; a missing or malformed file
    /// is an `Err`, so `orts serve` can refuse it on the main task instead of
    /// panicking inside the spawned manager (which would leave the server up
    /// with nobody behind the command channel). A WebSocket
    /// `start_simulation` cannot carry `[gravity_field]`
    /// (`serve::manager::validate_sim_config` rejects it).
    pub fn from_config(config: &SimConfig) -> Result<Self, String> {
        let body = config.known_body();
        let gravity_field = match &config.gravity_field {
            Some(gf) => Self::load_gravity_field(Some(&gf.path), gf.degree, gf.order)?,
            None => None,
        };
        let eop = Self::load_eop(config.eop.as_deref())?;
        // Field before `mu`: see `from_sim_args`.
        let mu = Self::resolve_mu(body, gravity_field.as_deref());

        // `None` defers the default; resolved from the element-set epoch after
        // the satellites are built (see `from_sim_args`).
        let epoch = config.epoch.as_ref().map(|s| parse_epoch(s)).transpose()?;

        let satellites: Vec<SatelliteSpec> = config
            .satellites
            .iter()
            .enumerate()
            .map(|(i, sc)| sc.to_satellite_spec(i, body, mu))
            .collect::<Result<_, String>>()?;

        let output_interval = config.output_interval.unwrap_or(config.dt);
        // `SimConfig::validate` rejects `output_interval < dt`, but this
        // constructor is also reachable without it; `min` keeps the clamp
        // bounds ordered so a bad config cannot panic here. For validated
        // configs `dt <= output_interval`, so this is the plain `dt`.
        let stream_interval = config
            .stream_interval
            .unwrap_or(output_interval)
            .clamp(config.dt.min(output_interval), output_interval);

        let epoch = epoch
            .or_else(|| element_set_epoch(&satellites))
            .or_else(|| Some(Epoch::now()));

        validate_element_set_body(body, &satellites)?;
        validate_derived_periods(&satellites)?;

        Ok(Self {
            body,
            mu,
            dt: config.dt,
            output_interval,
            stream_interval,
            epoch,
            duration: config.duration,
            satellites,
            record_panel_forces: config.record_panel_forces,
            commands: config.commands.clone(),
            ground_stations: config
                .ground_stations
                .iter()
                .map(|g| g.to_ground_station())
                .collect(),
            integrator: config.integrator_choice(),
            tolerances: Tolerances {
                atol: config.integrator.atol,
                rtol: config.integrator.rtol,
            },
            root_search: root_search(
                config.dt,
                // As on the CLI path: the output interval bounds a bracket
                // where the run has no duration.
                config.duration.unwrap_or(0.0).max(output_interval),
                config.integrator.root_t_tolerance,
            ),
            atmosphere: config.atmosphere_choice(),
            f107: config.f107,
            ap: config.ap,
            space_weather_provider: Self::load_space_weather(config.space_weather.as_deref())?,
            frame: config.frame_choice(),
            eop,
            gravity_field,
            // Config-file path: no CLI override, use defaults. The
            // auto selection logic falls back to its derived threshold.
            plugin_backend_choice: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: PluginAsyncModeChoice::Deterministic,
        })
    }

    /// The simulation's μ: the gravity field's GM when one is configured
    /// (the point mass and the harmonics are one model), else the body's.
    fn resolve_mu(body: KnownBody, field: Option<&tobari::gravity::SphericalHarmonicField>) -> f64 {
        field.map_or_else(|| body.properties().mu, |f| f.gm())
    }

    /// Load a spherical-harmonic gravity field from an ICGEM `.gfc` path as a
    /// `degree × order` window; `Ok(None)` when no path is given.
    ///
    /// `degree` is handed to the parser as its cap, so a 70×70 request on the
    /// degree-2190 EGM2008 file reads and allocates the 70×70 set only;
    /// `None` reads the whole file. A degree the file does not carry, an
    /// order above the degree, or a degree below 2 is an error rather than a
    /// silent clamp.
    ///
    fn load_gravity_field(
        path: Option<&str>,
        degree: Option<usize>,
        order: Option<usize>,
    ) -> Result<Option<Arc<tobari::gravity::SphericalHarmonicField>>, String> {
        let Some(path) = path else {
            return Ok(None);
        };
        let coefficients = tobari::gravity::SphericalHarmonicCoefficients::from_icgem_file(
            std::path::Path::new(path),
            degree,
        )
        .map_err(|e| format!("Failed to load gravity field {path}: {e}"))?;
        let degree = degree.unwrap_or(coefficients.max_degree());
        let order = order.unwrap_or(degree);
        let field = tobari::gravity::SphericalHarmonicField::new(coefficients, degree, order)
            .map_err(|e| format!("gravity field truncation {degree}x{order}: {e}"))?;
        Ok(Some(Arc::new(field)))
    }

    /// Load Earth Orientation Parameters from `--eop` / `eop`.
    ///
    /// `"auto"` downloads the IERS `finals2000A.all` series (24 h cache),
    /// `"zero"` asks for no observed EOP at all (`Ok(None)`, the IAU 2006
    /// model CIP), anything else is a finals2000A file path.
    fn load_eop(source: Option<&str>) -> Result<Option<Arc<arika::earth::eop::EopTable>>, String> {
        use arika::earth::eop::EopTable;
        match source {
            None | Some("zero") => Ok(None),
            Some("auto") => {
                let table = EopTable::fetch_default()
                    .map_err(|e| format!("Failed to fetch EOP data from IERS: {e}"))?;
                Ok(Some(Arc::new(table)))
            }
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("Failed to read EOP file {path}: {e}"))?;
                let table = EopTable::from_finals2000a(&text)
                    .map_err(|e| format!("Failed to parse EOP file {path}: {e}"))?;
                Ok(Some(Arc::new(table)))
            }
        }
    }

    /// The EOP storage for frame `F`, built from the loaded table.
    pub fn eop_storage<F: crate::sim::frame::RunFrame>(&self) -> F::EopStorage {
        F::eop_storage(self.eop.as_ref())
    }

    /// Refuse a run whose span leaves the loaded EOP table.
    ///
    /// `RunFrame::eop_storage` wraps the table in `ClampedEop`, which answers
    /// an instant outside the table with its nearest row — so a run extending
    /// past the series would drift toward the accuracy `--eop zero` opts into
    /// *explicitly*, without saying so. `auto` and a file are held to the same
    /// standard here: `[epoch, epoch + horizon]` has to lie inside the table,
    /// where the horizon is `duration`, else the longest orbital period in
    /// the fleet (an orbit-only run ends each satellite at its own period; a
    /// controlled fleet runs to the longest).
    ///
    /// Nothing to check without a table (`simple-eci`, or `eop = "zero"`).
    pub fn ensure_eop_covers_run(&self) -> Result<(), String> {
        let (Some(table), Some(epoch)) = (&self.eop, self.epoch) else {
            return Ok(());
        };
        let horizon = self
            .duration
            .unwrap_or_else(|| self.satellites.iter().map(|s| s.period).fold(0.0, f64::max));
        let (start, end) = (epoch.mjd(), epoch.add_si_seconds(horizon).mjd());
        let (first, last) = table.mjd_range();
        if start < first || end > last {
            return Err(format!(
                "the EOP table covers MJD {first:.1} to {last:.1}, but the run spans MJD \
                 {start:.1} to {end:.1}: outside the table the Earth orientation would be \
                 held at the nearest row and lose accuracy without saying so. Use an EOP \
                 source covering the run (`eop = \"auto\"` fetches the current IERS \
                 series, which carries about a year of predictions), or opt into the \
                 model-only chain with `eop = \"zero\"`"
            ));
        }
        Ok(())
    }

    /// Load space weather provider from a source string: `"auto"` fetches
    /// the CSSI file from CelesTrak, anything else is a path to one.
    fn load_space_weather(
        source: Option<&str>,
    ) -> Result<Option<Arc<tobari::CssiSpaceWeather>>, String> {
        let cssi = match source {
            Some("auto") => tobari::CssiSpaceWeather::fetch_default()
                .map_err(|e| format!("Failed to fetch space weather data from CelesTrak: {e}"))?,
            Some(path) => tobari::CssiSpaceWeather::from_file(std::path::Path::new(path))
                .map_err(|e| format!("Failed to load space weather file {path}: {e}"))?,
            None => return Ok(None),
        };
        Ok(Some(Arc::new(cssi)))
    }

    /// Default satellites for `serve` with no orbit args: SSO 800km + ISS.
    ///
    /// No `serve` invocation reaches this any more. Idle mode took the branch:
    /// `has_explicit_sim_args` gates the only call to
    /// `from_sim_args(_, is_serve = true)`, and it is true only when a config or
    /// an orbit argument is present — in which case the arms above build that
    /// instead. `orts serve` with nothing else waits for a `start_simulation`.
    /// See #393 for whether the fleet or the code should go.
    pub fn default_serve_satellites(body: KnownBody, mu: f64) -> Vec<SatelliteSpec> {
        let mut sats = Vec::new();

        // SSO at 800 km (always available, no network needed)
        let r0 = body.properties().radius + 800.0;
        let period = 2.0 * std::f64::consts::PI * (r0.powi(3) / mu).sqrt();
        sats.push(SatelliteSpec {
            id: "sso".to_string(),
            name: Some("SSO 800km".to_string()),
            orbit: OrbitSpec::Circular {
                altitude: 800.0,
                r0,
                inclination: 98.6_f64.to_radians(),
                raan: 0.0,
            },
            period,
            ballistic_coeff: None,
            srp_area_to_mass: None,
            srp_cr: None,
            disturbances: Default::default(),
            panels: None,
            attitude_config: Some(crate::config::AttitudeConfig {
                // 500 kg, 2 x 1 x 1 m box: I = m/12 * (b^2 + c^2) per axis.
                // The previous [100, 200, 50] broke the triangle inequality
                // (100 + 50 < 200), i.e. no mass distribution has it — and
                // `AttitudeConfig::validate` now rejects the same numbers in a
                // config file, so the shipped default has to be realizable.
                inertia_diag: [83.3, 208.3, 208.3],
                inertia_off_diag: [0.0, 0.0, 0.0],
                mass: 500.0,
                initial_quaternion: [1.0, 0.0, 0.0, 0.0],
                initial_angular_velocity: [0.0, 0.0, 0.0],
            }),
            shape: None,
            controller_config: None,
            sensors: None,
            rw_config: None,
            mtq_config: None,
            thruster_config: None,
            joint_devices: Default::default(),
            streams: Vec::new(),
        });

        // ISS: try online sources, fall back to embedded TLE
        let parsed_iss = try_fetch_tle_by_norad_id(25544).unwrap_or_else(|| {
            eprintln!("Online TLE sources unavailable. Using embedded ISS TLE.");
            // Embedded ISS TLE (updated 2026-02-13)
            arika::tle::parse(
                "0 ISS (ZARYA)\n\
                 1 25544U 98067A   26044.11739808  .00007930  00000-0  15398-3 0  9991\n\
                 2 25544  51.6313 193.8240 0011114  93.1734 267.0526 15.48574923552528",
            )
            .expect("embedded ISS TLE must be valid")
        });
        let iss_tle = parsed_iss.elements;
        let period = iss_tle.period();
        let sat_name = parsed_iss.object_name.clone();
        sats.push(SatelliteSpec {
            id: "iss".to_string(),
            name: sat_name,
            orbit: OrbitSpec::ElementSet { elements: iss_tle },
            period,
            ballistic_coeff: None,
            srp_area_to_mass: None,
            srp_cr: None,
            disturbances: Default::default(),
            panels: None,
            attitude_config: Some(crate::config::AttitudeConfig {
                // Approximate ISS inertia tensor [kg·m²]
                inertia_diag: [128_913_000.0, 107_321_000.0, 201_433_000.0],
                inertia_off_diag: [0.0, 0.0, 0.0],
                mass: 420_000.0,
                initial_quaternion: [1.0, 0.0, 0.0, 0.0],
                initial_angular_velocity: [0.0, 0.0, 0.0],
            }),
            shape: None,
            controller_config: None,
            sensors: None,
            rw_config: None,
            mtq_config: None,
            thruster_config: None,
            joint_devices: Default::default(),
            streams: Vec::new(),
        });

        sats
    }

    /// Parse the orbit-source CLI args (`--norad-id` / `--tle` / `--omm` /
    /// `--tle-line1/2`) into a [`ParsedElementSet`], if any was given.
    pub fn parse_orbit_from_args(args: &SimArgs) -> Result<Option<ParsedElementSet>, String> {
        // clap refuses two orbit sources, and one TLE line alone (`SimArgs`);
        // the checks below cover a `SimArgs` built without it.
        // --norad-id: fetch from CelesTrak / SatNOGS.
        if let Some(norad_id) = args.norad_id {
            if args.tle.is_some()
                || args.omm.is_some()
                || args.tle_line1.is_some()
                || args.tle_line2.is_some()
            {
                return Err(
                    "Cannot combine --norad-id with --tle / --omm / --tle-line1 / --tle-line2"
                        .to_string(),
                );
            }
            return fetch_tle_by_norad_id(norad_id).map(Some);
        }
        if args.tle.is_some() && args.omm.is_some() {
            return Err("Cannot specify both --tle and --omm".to_string());
        }
        // A file-based source would otherwise win silently over inline lines.
        if (args.tle.is_some() || args.omm.is_some())
            && (args.tle_line1.is_some() || args.tle_line2.is_some())
        {
            return Err("Cannot combine --tle / --omm with --tle-line1 / --tle-line2".to_string());
        }

        let parse_tle =
            |text: &str| arika::tle::parse(text).map_err(|e| format!("Failed to parse TLE: {e}"));
        if let Some(path) = &args.tle {
            let text = Self::read_orbit_source(path, "TLE")?;
            parse_tle(&text).map(Some)
        } else if let Some(path) = &args.omm {
            let text = Self::read_orbit_source(path, "OMM")?;
            // --omm is for OMM serializations (JSON/KVN/XML); route TLE to --tle.
            if arika::elements::detect(&text) == Some(arika::elements::Format::Tle) {
                return Err(
                    "--omm expects an OMM file (JSON/KVN/XML); use --tle for TLE".to_string(),
                );
            }
            arika::elements::parse(&text)
                .map(Some)
                .map_err(|e| format!("Failed to parse OMM: {e}"))
        } else if let (Some(line1), Some(line2)) = (&args.tle_line1, &args.tle_line2) {
            parse_tle(&format!("{line1}\n{line2}")).map(Some)
        } else if args.tle_line1.is_some() || args.tle_line2.is_some() {
            Err("Both --tle-line1 and --tle-line2 must be specified together".to_string())
        } else {
            Ok(None)
        }
    }

    /// Read an orbit-source argument from a file path, or stdin if `path == "-"`.
    fn read_orbit_source(path: &str, what: &str) -> Result<String, String> {
        if path == "-" {
            use std::io::Read;
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| format!("Failed to read {what} from stdin: {e}"))?;
            Ok(buf)
        } else {
            std::fs::read_to_string(path)
                .map_err(|e| format!("Failed to read {what} file '{path}': {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::satellite::OrbitSpec;

    /// The halvings follow from the tolerance, so no positive tolerance is out
    /// of reach: `RootNotLocalized` was what a caller got for asking for one
    /// below `dt · 2⁻⁶⁰`, in the middle of a run. An ordinary tolerance keeps
    /// the library's own count, so nothing about those runs changes.
    #[test]
    fn the_halvings_follow_from_the_tolerance() {
        let default = RootSearch::default();

        // 1 ms from a 10 s run needs 14 halvings, and the spare takes it to 78.
        let ordinary = root_search(10.0, 10.0, 1e-3);
        assert_eq!(ordinary.t_tolerance, 1e-3);
        assert_eq!(ordinary.max_iterations, 78);

        // A tolerance as wide as the run needs no halving at all, and the
        // spare is what is left.
        let loose = root_search(10.0, 10.0, 10.0);
        assert_eq!(loose.max_iterations, HALVINGS_SPARE);

        // The span is what bounds the interval, not the step: an hour in
        // 10 s steps needs log2(3600 / 1e-3) ≈ 22, and the spare carries it
        // past the floor.
        let long_run = root_search(10.0, 3600.0, 1e-3);
        assert!(
            (86..=90).contains(&long_run.max_iterations),
            "22 for the span and 64 spare: got {}",
            long_run.max_iterations
        );

        // 1e-30 from a one-second span needs about 100.
        let tight = root_search(1.0, 1.0, 1e-30);
        assert_eq!(tight.t_tolerance, 1e-30);
        assert!(
            (164..=170).contains(&tight.max_iterations),
            "log2(1e30) is about 100, plus the spare: got {}",
            tight.max_iterations
        );

        // A pair the validators refuse is carried through as it is, for the
        // walk to refuse with its own error.
        for (dt, tol) in [(0.0, 1e-3), (10.0, 0.0), (f64::NAN, 1e-3), (10.0, f64::NAN)] {
            let search = root_search(dt, dt, tol);
            assert_eq!(search.max_iterations, default.max_iterations);
            assert!(search.t_tolerance.is_nan() || search.t_tolerance == tol);
        }
    }

    /// A propagation call whose target is further away than anything the
    /// configuration knew about still gets the halvings its own span needs.
    ///
    /// Realtime `serve` steps one controller tick at a time, and the tick comes
    /// from the plugin's own sample period, which the output interval does not
    /// bound. Copilot's case on #517: `output_interval = 1e-30` with
    /// `t_tolerance = 1e-40` configures 98 halvings, and a one-second
    /// controller period brackets a crossing that needs 133.
    #[test]
    fn a_call_gets_the_halvings_its_own_span_needs() {
        let configured = root_search(1e-30, 1e-30, 1e-40);
        assert_eq!(configured.max_iterations, 98, "what the configuration knew");

        let widened = at_least_for_span(configured, 1.0);
        let needed = (1.0_f64 / 1e-40).log2().ceil() as u32;
        assert!(
            widened.max_iterations >= needed,
            "a one-second tick needs {needed} halvings, and the call gets {}",
            widened.max_iterations
        );
        assert_eq!(
            widened.t_tolerance, configured.t_tolerance,
            "the width the search converges to is not what this changes"
        );

        // A shorter span than the configuration covers keeps the larger count:
        // the cap only has to be past what a legitimate search needs.
        let narrow = at_least_for_span(configured, 1e-35);
        assert_eq!(narrow.max_iterations, configured.max_iterations);

        // A span the validators refuse carries the configured count through,
        // for the walk to refuse with its own error.
        for span in [0.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                at_least_for_span(configured, span).max_iterations,
                configured.max_iterations,
                "span {span}"
            );
        }
    }

    /// A run with no duration still walks to a target every output interval, so
    /// that is the widest bracket the search can be handed. `dt` is not: it can
    /// be orders of magnitude smaller, and the spare does not cover the
    /// difference.
    ///
    /// Measured before this: `dt = 1e-30` with a one-second output interval and
    /// a tolerance of `1e-40` configured 98 halvings where a one-second bracket
    /// needs 133, so a boundary located anywhere in the run would have failed
    /// with `RootNotLocalized` although every input passed validation.
    #[test]
    fn a_run_with_no_duration_bounds_the_bracket_by_its_output_interval() {
        let mut args = sim_args_for_period_tests();
        args.dt = 1e-30;
        args.output_interval = Some(1.0);
        args.duration = None;
        args.root_t_tolerance = 1e-40;

        let params = SimParams::from_sim_args(&args, false).expect("the arguments are valid");

        let needed = (1.0_f64 / 1e-40).log2().ceil() as u32;
        assert!(
            params.root_search.max_iterations >= needed,
            "a one-second bracket needs {needed} halvings, and the run configures {}",
            params.root_search.max_iterations
        );
    }

    /// `duration` is the run's end time, not the satellite's orbital period.
    ///
    /// The two used to share `SatelliteSpec::period`, so `--duration 120` left
    /// every consumer of the period — the CSV header, the RRD `meta/sim/period`
    /// and the WebSocket `SatelliteInfo` — reporting 120 s for an orbit that
    /// takes 5553.6 s. The period is a property of the orbit and nothing on the
    /// command line moves it.
    #[test]
    fn duration_does_not_overwrite_the_orbital_period() {
        // 2π√(r³/μ) at r = 6778.137 km, the circular orbit 400 km up.
        const PERIOD_400KM: f64 = 5553.6;

        let mut args = sim_args_for_period_tests();
        args.sats = vec!["altitude=400".to_string()];

        let without = SimParams::from_sim_args(&args, false).expect("valid args");
        assert!(
            (without.satellites[0].period - PERIOD_400KM).abs() < 1.0,
            "period without --duration: {}",
            without.satellites[0].period
        );

        args.duration = Some(120.0);
        let with = SimParams::from_sim_args(&args, false).expect("valid args");
        assert!(
            (with.satellites[0].period - PERIOD_400KM).abs() < 1.0,
            "--duration 120 changed the orbital period to {}",
            with.satellites[0].period
        );
        assert_eq!(
            with.duration,
            Some(120.0),
            "the end time still has to reach SimParams"
        );
    }

    /// Same for the config path, which resolves `duration` separately.
    #[test]
    fn config_duration_does_not_overwrite_the_orbital_period() {
        const PERIOD_400KM: f64 = 5553.6;

        let config: crate::config::SimConfig = toml::from_str(
            r#"
body = "earth"
dt = 10.0
duration = 120.0

[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 400 }
"#,
        )
        .expect("the fixture config parses");
        let params = SimParams::from_config(&config).expect("valid config");

        assert!(
            (params.satellites[0].period - PERIOD_400KM).abs() < 1.0,
            "config duration changed the orbital period to {}",
            params.satellites[0].period
        );
        assert_eq!(params.duration, Some(120.0));
    }

    /// A fleet keeps each satellite's own period under `--duration`.
    ///
    /// Overwriting the period flattened the fleet onto one value, which is what
    /// made the collision invisible: both satellites reported the same period
    /// because both had been assigned the same duration.
    #[test]
    fn duration_leaves_each_satellite_its_own_period() {
        let mut args = sim_args_for_period_tests();
        args.sats = vec![
            "altitude=400,id=low".to_string(),
            "altitude=800,id=high".to_string(),
        ];
        args.duration = Some(120.0);
        let params = SimParams::from_sim_args(&args, false).expect("valid args");

        let (low, high) = (&params.satellites[0], &params.satellites[1]);
        assert!(
            high.period > low.period + 400.0,
            "800 km must orbit slower than 400 km: {} vs {}",
            high.period,
            low.period
        );
    }

    /// A `SimArgs` with every field at its default, for the tests above to
    /// vary one field at a time.
    fn sim_args_for_period_tests() -> SimArgs {
        SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        }
    }

    #[test]
    fn sim_params_stream_interval_defaults_to_output_interval() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");
        assert!((params.output_interval - 10.0).abs() < 1e-9);
        assert!((params.stream_interval - 10.0).abs() < 1e-9);
        // Defaults to Epoch::now() for known bodies
        assert!(params.epoch.is_some());
    }

    #[test]
    fn sim_params_explicit_stream_interval() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 1.0,
            output_interval: Some(10.0),
            stream_interval: Some(2.0),
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");
        assert!((params.dt - 1.0).abs() < 1e-9);
        assert!((params.output_interval - 10.0).abs() < 1e-9);
        assert!((params.stream_interval - 2.0).abs() < 1e-9);
    }

    #[test]
    fn sim_params_stream_interval_clamped() {
        // stream_interval < dt → clamped to dt
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 5.0,
            output_interval: Some(10.0),
            stream_interval: Some(1.0),
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");
        assert!((params.stream_interval - 5.0).abs() < 1e-9);

        // stream_interval > output_interval → clamped to output_interval
        let args2 = SimArgs {
            body: "earth".to_string(),
            dt: 1.0,
            output_interval: Some(10.0),
            stream_interval: Some(20.0),
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params2 = SimParams::from_sim_args(&args2, false).expect("valid args");
        assert!((params2.stream_interval - 10.0).abs() < 1e-9);
    }

    #[test]
    fn sim_params_with_epoch() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: Some("2024-03-20T12:00:00Z".to_string()),
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");
        assert!(params.epoch.is_some());
        let epoch = params.epoch.unwrap();
        // 2024-03-20 12:00:00 UTC
        assert!((epoch.jd() - 2460390.0).abs() < 0.01);
    }

    /// A `SimArgs` built without clap can still name two orbits; the pair is
    /// an error rather than a fetch that ignores the TLE lines.
    #[test]
    fn sim_params_norad_id_conflicts_with_tle() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: Some(
                "1 25544U 98067A   24079.50000000  .00016717  00000-0  30000-4 0  9996".to_string(),
            ),
            tle_line2: Some(
                "2 25544  51.6400 208.6520 0007417  35.3910 324.7580 15.49561654480008".to_string(),
            ),
            norad_id: Some(25544),
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let err = match SimParams::from_sim_args(&args, false) {
            Err(e) => e,
            Ok(_) => panic!("--norad-id with TLE lines must be refused"),
        };
        assert!(err.contains("Cannot combine --norad-id"), "{err}");
    }

    #[test]
    fn sim_params_from_tle_lines() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: Some(
                "1 25544U 98067A   24079.50000000  .00016717  00000-0  30000-4 0  9996".to_string(),
            ),
            tle_line2: Some(
                "2 25544  51.6400 208.6520 0007417  35.3910 324.7580 15.49561654480008".to_string(),
            ),
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");

        // Should have one satellite in TLE mode
        assert_eq!(params.satellites.len(), 1);
        let sat = &params.satellites[0];
        assert!(matches!(sat.orbit, OrbitSpec::ElementSet { .. }));

        // Altitude should be ~400 km
        let alt = sat.altitude(&params.body, params.mu);
        assert!((alt - 400.0).abs() < 30.0, "ISS altitude: {:.1} km", alt);

        // Period should be ~92 minutes
        assert!(
            (sat.period / 60.0 - 92.0).abs() < 2.0,
            "ISS period: {:.1} min",
            sat.period / 60.0
        );
    }

    #[test]
    fn sim_params_from_omm_json_file() {
        use std::io::Write;
        // Same ISS element set as an OMM JSON document, loaded via `--omm`.
        let json = r#"{"OBJECT_NAME":"ISS (ZARYA)","NORAD_CAT_ID":25544,
            "EPOCH":"2024-03-19T12:00:00","MEAN_MOTION":15.49561654,
            "ECCENTRICITY":0.0007417,"INCLINATION":51.64,"RA_OF_ASC_NODE":208.652,
            "ARG_OF_PERICENTER":35.391,"MEAN_ANOMALY":324.758,"BSTAR":0.00003}"#;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(json.as_bytes()).unwrap();
        let path = file.path().to_str().unwrap().to_string();

        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: Some(path),
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");

        assert_eq!(params.satellites.len(), 1);
        let sat = &params.satellites[0];
        assert!(matches!(sat.orbit, OrbitSpec::ElementSet { .. }));
        let alt = sat.altitude(&params.body, params.mu);
        assert!(
            (alt - 400.0).abs() < 30.0,
            "ISS altitude from OMM JSON: {alt:.1} km"
        );
    }

    #[test]
    fn sim_params_tle_initial_state_plausible() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: Some(
                "1 25544U 98067A   24079.50000000  .00016717  00000-0  30000-4 0  9996".to_string(),
            ),
            tle_line2: Some(
                "2 25544  51.6400 208.6520 0007417  35.3910 324.7580 15.49561654480008".to_string(),
            ),
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");
        let state = params.satellites[0]
            .initial_state(params.mu, params.epoch)
            .unwrap();

        let r = state.position().magnitude();
        let v = state.velocity().magnitude();
        let altitude = r - 6378.137;

        // ISS altitude ~400 km
        assert!(
            (altitude - 400.0).abs() < 30.0,
            "ISS altitude from state: {altitude:.1} km"
        );
        // ISS velocity ~7.66 km/s
        assert!((v - 7.66).abs() < 0.2, "ISS velocity: {v:.3} km/s");
    }

    /// An orbit large enough to overflow the derived period is refused, by the
    /// run and by `orts config validate` alike.
    ///
    /// Measured before this: the config was accepted and the period was
    /// infinite, which each mode read differently — the orbit-only and
    /// spacecraft paths take it as this satellite's end time and never finish,
    /// the controlled path skips it and ends the fleet at the next longest
    /// period (5676.98 s for the 500 km satellite here, so the huge orbit
    /// stops less than a thousandth of the way round), and a fleet of one runs
    /// the historical 3600 s.
    #[test]
    fn an_orbit_whose_period_overflows_is_refused() {
        use crate::config::SimConfig;

        let config: SimConfig = toml::from_str(
            r#"
body = "earth"
dt = 10.0

[[satellites]]
id = "huge"
orbit = { type = "circular", altitude = 1e103 }

[[satellites]]
id = "normal"
orbit = { type = "circular", altitude = 500 }
"#,
        )
        .expect("config parses");

        let from_validate = config
            .validate()
            .expect_err("`orts config validate` refuses it");
        assert!(
            from_validate.contains("huge") && from_validate.contains("period"),
            "the message names the satellite and what is wrong: {from_validate}"
        );

        let from_run = match SimParams::from_config(&config) {
            Err(e) => e,
            Ok(_) => panic!("a run must refuse it too"),
        };
        assert!(
            from_run.contains("huge") && from_run.contains("period"),
            "and so does the run's: {from_run}"
        );
    }

    /// A config entry with no `id` is named by the id a run gives it.
    #[test]
    fn an_unnamed_satellite_is_named_by_its_resolved_id() {
        use crate::config::SimConfig;

        let config: SimConfig = toml::from_str(
            r#"
body = "earth"
dt = 10.0

[[satellites]]
orbit = { type = "circular", altitude = 1e103 }
"#,
        )
        .expect("config parses");
        let err = config.validate().expect_err("the orbit is refused");
        assert!(
            err.contains("sat-0"),
            "the message names the resolved id: {err}"
        );
    }

    /// The `--sat` path derives the same period and refuses the same orbit.
    #[test]
    fn a_sat_argument_whose_period_overflows_is_refused() {
        let mut args = sim_args_for_period_tests();
        args.sats = vec!["altitude=1e103".to_string()];
        let err = match SimParams::from_sim_args(&args, false) {
            Err(e) => e,
            Ok(_) => panic!("`--sat altitude=1e103` must be refused"),
        };
        assert!(
            err.contains("period"),
            "the message says what is wrong: {err}"
        );
    }

    /// The same orbits at ordinary sizes stay accepted.
    #[test]
    fn ordinary_orbits_keep_their_derived_period() {
        use crate::config::SimConfig;

        let config: SimConfig = toml::from_str(
            r#"
body = "earth"
dt = 10.0

[[satellites]]
id = "normal"
orbit = { type = "circular", altitude = 500 }
"#,
        )
        .expect("config parses");
        config.validate().expect("an ordinary orbit is fine");
        let params = match SimParams::from_config(&config) {
            Ok(params) => params,
            Err(e) => panic!("a run takes an ordinary orbit: {e}"),
        };
        let period = params.satellites[0].period;
        assert!(
            (period - 5676.978_028_525_858_5).abs() < 1e-6,
            "the period is the derived one: {period}"
        );
    }

    #[test]
    fn validate_element_set_body_rejects_non_earth() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: Some(
                "1 25544U 98067A   24079.50000000  .00016717  00000-0  30000-4 0  9996".to_string(),
            ),
            tle_line2: Some(
                "2 25544  51.6400 208.6520 0007417  35.3910 324.7580 15.49561654480008".to_string(),
            ),
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");
        assert!(matches!(
            params.satellites[0].orbit,
            OrbitSpec::ElementSet { .. }
        ));

        // The same TLE-backed satellite is valid on Earth (SGP4/TEME is
        // Earth-centered) but must be rejected about any other body.
        assert!(validate_element_set_body(KnownBody::Earth, &params.satellites).is_ok());
        let err = validate_element_set_body(KnownBody::Mars, &params.satellites)
            .expect_err("a TLE/OMM orbit about Mars must be rejected");
        assert!(err.contains("Earth-centered"), "unexpected error: {err}");
    }

    #[test]
    fn sim_params_tle_epoch_overridable() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: Some("2025-01-01T00:00:00Z".to_string()),
            tle: None,
            omm: None,
            tle_line1: Some(
                "1 25544U 98067A   24079.50000000  .00016717  00000-0  30000-4 0  9996".to_string(),
            ),
            tle_line2: Some(
                "2 25544  51.6400 208.6520 0007417  35.3910 324.7580 15.49561654480008".to_string(),
            ),
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");

        // Epoch should be overridden to 2025-01-01
        let epoch = params.epoch.unwrap();
        let dt = epoch.to_datetime();
        assert_eq!(dt.year, 2025);
        assert_eq!(dt.month, 1);
        assert_eq!(dt.day, 1);
    }

    #[test]
    fn sim_params_with_sat_flags() {
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![
                "altitude=800,id=sso".to_string(),
                "altitude=600,id=leo".to_string(),
            ],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, false).expect("valid args");
        assert_eq!(params.satellites.len(), 2);
        assert_eq!(params.satellites[0].id, "sso");
        assert_eq!(params.satellites[1].id, "leo");
    }

    #[test]
    fn sim_params_serve_default_sso() {
        // serve with no orbit args → at least SSO (ISS requires network)
        let args = SimArgs {
            body: "earth".to_string(),
            dt: 10.0,
            output_interval: None,
            stream_interval: None,
            epoch: None,
            tle: None,
            omm: None,
            tle_line1: None,
            tle_line2: None,
            norad_id: None,
            sats: vec![],
            integrator: IntegratorChoice::Dp45,
            atol: 1e-10,
            rtol: 1e-8,
            root_t_tolerance: 1e-3,
            atmosphere: AtmosphereChoice::Exponential,
            f107: 150.0,
            ap: 15.0,
            space_weather: None,
            gravity_field: None,
            gravity_degree: None,
            gravity_order: None,
            frame_arg: None,
            eop: None,
            duration: None,
            config: None,
            plugin_backend: PluginBackendChoice::Auto,
            plugin_backend_threshold: None,
            plugin_backend_async_mode: Some(PluginAsyncModeChoice::Deterministic),
        };
        let params = SimParams::from_sim_args(&args, true).expect("valid args");
        // Should have at least SSO satellite
        assert!(!params.satellites.is_empty());
        assert!(params.satellites.iter().any(|s| s.id == "sso"));
    }

    // --- gravity field ---------------------------------------------------

    const GFC_FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tobari/tests/fixtures/orekit_geopotential_70x70.gfc"
    );

    fn config_with_field(degree: &str) -> SimConfig {
        toml::from_str(&format!(
            r#"
body = "earth"
dt = 10.0
epoch = "2024-03-20T12:00:00Z"

[gravity_field]
path = '{GFC_FIXTURE}'
{degree}

[[satellites]]
id = "a"
orbit = {{ type = "circular", altitude = 570 }}
"#
        ))
        .expect("valid toml")
    }

    /// With a field, `mu` is the field's GM (EGM-class 398600.4415, not
    /// WGS-84's 398600.4418) — and it is resolved *before* the satellites, so
    /// the circular orbit's period is sized with it.
    #[test]
    fn gravity_field_sets_mu_to_the_fields_gm_before_satellites() {
        let params = SimParams::from_config(&config_with_field("degree = 20\norder = 20")).unwrap();
        let field = params.gravity_field.as_ref().expect("field loaded");
        assert_eq!(params.mu, field.gm());
        assert_eq!(params.mu, 398600.4415);
        assert_ne!(params.mu, KnownBody::Earth.properties().mu);
        assert_eq!((field.degree(), field.order()), (20, 20));
        // Period sized with the field's GM, not WGS-84's.
        let r = KnownBody::Earth.properties().radius + 570.0;
        let expected = 2.0 * std::f64::consts::PI * (r * r * r / params.mu).sqrt();
        assert!((params.satellites[0].period - expected).abs() < 1e-9);
    }

    #[test]
    fn gravity_field_truncation_defaults_to_the_files_degree_and_order_to_degree() {
        let params = SimParams::from_config(&config_with_field("")).unwrap();
        let field = params.gravity_field.as_ref().unwrap();
        assert_eq!((field.degree(), field.order()), (70, 70));
        let params = SimParams::from_config(&config_with_field("degree = 8")).unwrap();
        let field = params.gravity_field.as_ref().unwrap();
        assert_eq!((field.degree(), field.order()), (8, 8));
    }

    #[test]
    fn no_gravity_field_keeps_the_bodys_mu() {
        let cfg: SimConfig = toml::from_str(
            r#"
[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 570 }
"#,
        )
        .unwrap();
        let params = SimParams::from_config(&cfg).unwrap();
        assert!(params.gravity_field.is_none());
        assert_eq!(params.mu, KnownBody::Earth.properties().mu);
    }

    /// A missing file is an `Err` from the constructor — `orts serve` builds
    /// its `SimParams` on the main task and must be able to refuse it — not a
    /// panic.
    #[test]
    fn missing_gravity_field_file_is_an_error_not_a_panic() {
        let cfg: SimConfig = toml::from_str(
            r#"
[gravity_field]
path = "/nonexistent/EGM.gfc"

[[satellites]]
id = "a"
orbit = { type = "circular", altitude = 570 }
"#,
        )
        .unwrap();
        let err = match SimParams::from_config(&cfg) {
            Ok(_) => panic!("a missing file must not build parameters"),
            Err(e) => e,
        };
        assert!(err.contains("Failed to load gravity field"), "{err}");
        assert!(err.contains("/nonexistent/EGM.gfc"), "{err}");
    }

    #[test]
    fn load_gravity_field_reports_instead_of_panicking() {
        assert!(
            SimParams::load_gravity_field(None, None, None)
                .unwrap()
                .is_none()
        );
        let field = SimParams::load_gravity_field(Some(GFC_FIXTURE), Some(8), Some(8))
            .unwrap()
            .expect("a field");
        assert_eq!((field.degree(), field.order()), (8, 8));
        let missing =
            SimParams::load_gravity_field(Some("/nonexistent/EGM.gfc"), None, None).unwrap_err();
        assert!(missing.contains("/nonexistent/EGM.gfc"), "{missing}");
        let bad = SimParams::load_gravity_field(Some(GFC_FIXTURE), Some(8), Some(9)).unwrap_err();
        assert!(bad.contains("order 9 exceeds degree 8"), "{bad}");
        // More than the file carries is an error, not a clamp to 70×70.
        let too_high =
            SimParams::load_gravity_field(Some(GFC_FIXTURE), Some(71), None).unwrap_err();
        assert!(
            too_high.contains("degree 71 requested") && too_high.contains("max_degree 70"),
            "{too_high}"
        );
        let too_low = SimParams::load_gravity_field(Some(GFC_FIXTURE), Some(1), None).unwrap_err();
        assert!(too_low.contains("starts at degree 2"), "{too_low}");
    }

    /// The CLI spelling loads the same window as the config table, through
    /// the one constructor, and a bad flag is an `Err` there too.
    #[test]
    fn from_sim_args_loads_the_gravity_field_itself() {
        let mut args = sim_args_for_period_tests();
        args.sats = vec!["altitude=570".to_string()];
        args.gravity_field = Some(GFC_FIXTURE.to_string());
        args.gravity_degree = Some(8);
        let params = SimParams::from_sim_args(&args, false).expect("fixture loads");
        let field = params.gravity_field.as_ref().expect("a field");
        assert_eq!((field.degree(), field.order()), (8, 8));
        assert_eq!(params.mu, 398600.4415);

        args.gravity_field = Some("/nonexistent/EGM.gfc".to_string());
        let err = match SimParams::from_sim_args(&args, false) {
            Ok(_) => panic!("a missing file must not build parameters"),
            Err(e) => e,
        };
        assert!(err.contains("/nonexistent/EGM.gfc"), "{err}");
    }

    // --- frame / eop -----------------------------------------------------

    const EOP_FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../orts/tests/fixtures/finals2000A.sample"
    );

    #[test]
    fn load_eop_reads_a_finals2000a_file_and_reports_failures() {
        assert!(SimParams::load_eop(None).unwrap().is_none());
        // "zero" is "no observed EOP", not "no frame": the table is absent by
        // request, and the Gcrs storage falls back to the model CIP.
        assert!(SimParams::load_eop(Some("zero")).unwrap().is_none());

        let table = SimParams::load_eop(Some(EOP_FIXTURE))
            .unwrap()
            .expect("a table");
        let (start, end) = table.mjd_range();
        assert!(
            start < end && table.len() > 10,
            "{start}..{end}, {} rows",
            table.len()
        );

        // `EopTable` is not `Debug`, so the error is matched rather than
        // unwrapped through it.
        let missing = match SimParams::load_eop(Some("/nonexistent/finals2000A.all")) {
            Err(e) => e,
            Ok(_) => panic!("a missing EOP file must be an error"),
        };
        assert!(
            missing.contains("/nonexistent/finals2000A.all"),
            "{missing}"
        );
    }

    /// The loaded table reaches the frame's storage, and `simple-eci` asks for
    /// none.
    /// The fixture covers 2024-03-01..2024-04-30 (MJD 60370..60430). A run
    /// inside it passes; one that starts or ends outside is refused rather
    /// than clamped, and a run without a table has nothing to check.
    #[test]
    fn eop_table_must_cover_the_run() {
        let params = |epoch: &str, duration: &str, eop: &str| {
            let cfg: SimConfig = toml::from_str(&format!(
                "frame = \"gcrs\"\neop = '{eop}'\nepoch = \"{epoch}\"\n{duration}\n\
                 \n[[satellites]]\nid = \"a\"\norbit = {{ type = \"circular\", altitude = 570 }}\n"
            ))
            .expect("valid toml");
            SimParams::from_config(&cfg).expect("the fixture loads")
        };
        // One day inside the table.
        params("2024-03-20T12:00:00Z", "duration = 86400.0", EOP_FIXTURE)
            .ensure_eop_covers_run()
            .expect("a run inside the table");
        // No `duration`: the horizon is the orbital period (~96 min), which
        // still fits.
        params("2024-04-29T12:00:00Z", "", EOP_FIXTURE)
            .ensure_eop_covers_run()
            .expect("one orbit before the table ends");
        // Ends after the table.
        let err = params("2024-04-29T12:00:00Z", "duration = 172800.0", EOP_FIXTURE)
            .ensure_eop_covers_run()
            .unwrap_err();
        assert!(
            err.contains("the EOP table covers MJD 60370.0 to 60430.0"),
            "{err}"
        );
        assert!(err.contains("eop = \"zero\""), "{err}");
        // Starts before the table.
        assert!(
            params("2024-01-01T00:00:00Z", "duration = 60.0", EOP_FIXTURE)
                .ensure_eop_covers_run()
                .is_err()
        );
        // `zero` has no table, so there is nothing to cover.
        params("2030-01-01T00:00:00Z", "duration = 86400.0", "zero")
            .ensure_eop_covers_run()
            .expect("no table, no range");
    }

    #[test]
    fn eop_storage_follows_the_frame() {
        let cfg: SimConfig = toml::from_str(&format!(
            "frame = \"gcrs\"\neop = '{EOP_FIXTURE}'\nepoch = \"2024-03-20T12:00:00Z\"\n\
             \n[[satellites]]\nid = \"a\"\norbit = {{ type = \"circular\", altitude = 570 }}\n"
        ))
        .expect("valid toml");
        let params = SimParams::from_config(&cfg).expect("the EOP fixture loads");
        assert_eq!(params.frame, FrameChoice::Gcrs);
        assert!(params.eop.is_some());
        let _: arika::earth::GcrsEopStorage = params.eop_storage::<arika::frame::Gcrs>();
        let _: () = params.eop_storage::<arika::frame::SimpleEci>();
    }

    /// The error `from_sim_args` returns for `orts run <argv>`, which `run`
    /// prints as `Error: ...` and exits 1 on.
    fn from_sim_args_error(argv: &[&str]) -> String {
        use clap::Parser;
        let args = SimArgs::try_parse_from(std::iter::once("orts").chain(argv.iter().copied()))
            .expect("clap accepts the command line");
        match SimParams::from_sim_args(&args, false) {
            Err(e) => e,
            Ok(_) => panic!("{argv:?} must be refused"),
        }
    }

    /// An orbit file that cannot be read or parsed is an error, as a config
    /// that cannot be is (#554). These used to panic, exiting 101.
    #[test]
    fn an_orbit_file_that_cannot_be_read_or_parsed_is_an_error() {
        let mut bad_tle = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut bad_tle, b"garbage\nnot a tle\n").unwrap();
        let bad_tle = bad_tle.path().to_str().unwrap().to_string();
        let mut bad_omm = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut bad_omm, b"{not json").unwrap();
        let bad_omm = bad_omm.path().to_str().unwrap().to_string();

        for (argv, says) in [
            (vec!["--tle", "/nonexistent/x.tle"], "/nonexistent/x.tle"),
            (vec!["--tle", bad_tle.as_str()], "Failed to parse TLE"),
            (vec!["--omm", bad_omm.as_str()], "Failed to parse OMM"),
            (vec!["--omm", bad_tle.as_str()], "Failed to parse OMM"),
            (
                vec!["--tle-line1", "1 x", "--tle-line2", "2 y"],
                "Failed to parse TLE",
            ),
        ] {
            let err = from_sim_args_error(&argv);
            assert!(err.contains(says), "{argv:?}: {err}");
        }
    }

    /// A `--sat` spec that cannot be read is an error naming the spec (#554).
    #[test]
    fn a_sat_spec_that_cannot_be_read_is_an_error() {
        for (spec, says) in [
            ("altitude=abc", "altitude"),
            ("altitude=400,foo=1", "foo"),
            ("norad-id=abc", "norad-id"),
            ("tle-line1=1 x,tle-line2=2 y", "TLE"),
        ] {
            let err = from_sim_args_error(&["--sat", spec]);
            assert!(err.contains(spec), "the spec is named: {err}");
            assert!(err.contains(says), "{spec}: {err}");
        }
    }

    /// An unknown `--body` is an error (#554).
    #[test]
    fn an_unknown_body_is_an_error() {
        let err = from_sim_args_error(&["--sat", "altitude=400", "--body", "pluto"]);
        assert!(err.contains("pluto"), "{err}");
    }

    /// A space weather file that cannot be read is an error, from the command
    /// line and from a config (#554).
    #[test]
    fn a_space_weather_file_that_cannot_be_read_is_an_error() {
        let err = from_sim_args_error(&[
            "--sat",
            "altitude=400",
            "--space-weather",
            "/nonexistent/sw.txt",
        ]);
        assert!(err.contains("/nonexistent/sw.txt"), "{err}");

        let cfg: SimConfig = toml::from_str(
            "space_weather = \"/nonexistent/sw.txt\"\n\
             [[satellites]]\nid = \"a\"\norbit = { type = \"circular\", altitude = 400 }\n",
        )
        .expect("valid toml");
        let err = match SimParams::from_config(&cfg) {
            Err(e) => e,
            Ok(_) => panic!("a missing space weather file must be refused"),
        };
        assert!(err.contains("/nonexistent/sw.txt"), "{err}");
    }
}
