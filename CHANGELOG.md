# Changelog

All notable changes to this project will be documented in this file.

The format loosely follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versioning follows [Semantic Versioning](https://semver.org/).

orts is a multi-package workspace (Rust crates on crates.io and npm packages
on npm). Releases are tagged together on the same version, and each version
section is subdivided by package.

## [Unreleased]

### `orts` (Rust, crates.io)

#### Added
- `perturbations::ZonalGravity::of_body` gives the J2 pull of Mars, Jupiter, Saturn
  or the Moon in `Gcrs`, about the body's own pole. `ZonalGravity::new` takes
  Earth's pole there, which is 26° from Jupiter's, so switch to `of_body` if you
  used it for another body.
- A propagation can change the body it goes around, such as from Earth to the
  Moon. `orbital::BodyCentricState` holds a state with its central body and
  epoch, and `relative_to` gives it relative to another body.
  `orbital::central_body::SphereCrossing` is a root event that stops a stepper
  where the trajectory enters or leaves a sphere around a body, and
  `sphere_of_influence` the radius to give it. `third_bodies` takes every body
  whose gravity counts and gives those that are not the central one, so that none
  appears or disappears at the change. Starting a stepper around the new body is
  up to the caller. The Apollo 11 example flies to the Moon and back with them.
- `SpacecraftDynamics::load_breakdown` also says where each model pushes the
  spacecraft: `LoadBreakdown::forces` is each model's force in the body frame
  [N], and `LoadBreakdown::surface_loads` the force on each panel and the point
  it acts at, for `PanelDrag` and `PanelSrp`. A `Model` of your own reports its
  panels by implementing `Model::eval_with_surface_loads`; one that does not
  needs no change. `SurfacePanel::corners` gives the corners of a panel that has
  an outline.
- `record::components::force_columns` names the columns to record each model's
  force in, as `torque_columns` does for its torque, and `ModelForceBody3D` gives
  their values. `record::recording::SimMetadata::panels` keeps the panels of each
  satellite with a recording. `record::rerun_export::load_rrd_data` reads both
  back: `RrdRow::model_loads` has the force and the torque of each model.
- `record::components::panel_force_columns` and `PanelForceBody3D` record the force
  on each panel and the point it acts at. `load_rrd_data` reads them back as
  `ModelLoadRow::panels`.
- `spacecraft::OneShotRamp` models a mechanism that turns a joint once, such as the
  hinge of a solar array wing, including one that fails: it is not released, or it
  gets stuck on the way. `spacecraft::LimitSwitch` closes when a joint gets to a
  position. The motion does not act on the spacecraft yet.
  `record::components::joint_columns` and `mechanism_columns` name the columns to
  record the angle of a joint and the failure of a mechanism in, and `load_rrd_data`
  reads them back as `RrdRow::joints` and `RrdRow::mechanisms`.
- `spacecraft::MassPropertiesTable` has the centre of mass and the inertia tensor
  follow the mass as propellant burns. Give it to `SpacecraftDynamics::new` in
  place of the inertia tensor. The thrusters, the panels (`PanelDrag`, `PanelSrp`)
  and the `CoupledGravityGradient` registered with it then take their torques about
  the centre of mass of the moment. A model of your own gets the table through
  `Model::set_mass_properties`.
- `ThrusterAssembly` and `CoupledGravityGradient` work in every inertial frame, and
  not only in `SimpleEci`.
- `IndependentGroup::with_sample_interval` asks the event checker, and the
  observer of `propagate_to_with`, about the states inside the adaptive steps
  too, at every multiple of the interval. An event that begins and ends inside
  one step is then seen. ([#677](https://github.com/sksat/orts/pull/677))
- `EntityPath::celestial_body("moon")` builds `/world/celestial_body/moon`, the
  path a celestial body is recorded at. The viewer and `orts replay` treat what
  is recorded there as a body. A program that records the Moon at `/world/moon`
  gets it drawn as the Moon by switching to this path; left as it is, the viewer
  draws its trajectory only. `EntityPath::is_satellite` and
  `EntityPath::celestial_body_name` read the kind back off a path.
- `MtqMomentDrive::with_time_constants` gives each MTQ rod its own response
  time constant; `time_constants` reads them back.
- Magnetic viscosity of an MTQ rod's remanence. `RemanenceRelaxation`
  scales the remanence by `q(Δt) = 1 − Σ a_j (1 − e^{−Δt/T_j})` while the
  rod's command stays at 0, `Δt` counted from when the command became 0;
  `RemanenceRelaxation::fit` builds the terms from a measured `R(t)/R(0)`
  table. `MtqMomentDrive::with_relaxations` sets one per rod, and driving the
  rod again starts from the relaxed remanence.
- The MTQ rods' response and remanence. `spacecraft::MtqMomentDrive` holds
  the rods' state across commands and gives their moments at any time: each
  rod's drive (its coil current, as the moment it makes) approaches the
  command with a first-order response (`with_time_constant`), the core's
  remanence follows that drive (`with_remanence_plays`), and the moment blends
  the two, `d + r (1 - |d| / max_moment)`. A pulse too short for the drive to
  reach far leaves only the remanence that drive gives. `MtqMomentProfile` is
  that over one held command, a pure function of time;
  `MtqAssembly::with_moment_profile` makes the torque evaluate it through
  `MtqAssembly::realized_rod_moments_at`. `spacecraft::MtqRemanence` is the
  remanence, a weighted sum of play operators of different widths
  (`spacecraft::RemanencePlay`, a Prandtl–Ishlinskii model) on the drive
  normalized by each rod's limit: held while a rod is off, reduced and then
  flipped by a reverse drive, and cleared by a drive alternating with a
  decreasing amplitude. `RemanencePlay::from_residual_moment` gives the one
  operator a datasheet's residual moment stands for, and
  `RemanencePlay::fit_remanence_curve` fits operators by non-negative least
  squares to a measured curve, ending at the full drive, of what a
  demagnetized rod keeps after each drive. Applying the same command again
  changes neither the remanence nor the moments, so how many controller ticks
  a command is held for does not matter.
- The spacecraft's residual magnetic dipole. `setup::DisturbanceTorques`
  has `residual_dipole: Option<Vector3<f64>>` [A·m², body frame], and
  `build_spacecraft_dynamics` installs `attitude::ResidualDipoleTorque`
  (`m_res × B`, model name `residual_dipole`) when it is set.
  `Magnetometer::with_residual_field` adds the constant field the
  magnetization makes at the sensor (the hard-iron offset), given apart from
  the dipole. The torque takes its field from `magnetic::igrf_field_for_body`,
  as the CLI's magnetometer does: IGRF on Earth, `NoField` elsewhere.
- A magnetometer reads the field the MTQ rods produce at it. `sensor::MtqCoupling`
  holds, per rod, the field [T, body frame] one A·m² of that rod makes at the
  sensor — given column by column (`from_columns`, e.g. measured in a ground
  test) or from point-dipole geometry (`from_point_dipoles`).
  `Magnetometer::with_mtq_coupling` attaches it, and the reading becomes
  `noise(R_bi · B_earth + K · u)`. `MtqAssemblyCore::realized_rod_moments`
  resolves an `MtqCommand` into the per-rod moments `u` the torque is built
  from, so the sensor and the dynamics see the same dipoles.
- `record::components` has `MagnetometerReading3D` (one per magnetometer,
  named by `magnetometer_columns`: `magnetometer`, `magnetometer.2`, …) and
  `GeomagneticFieldBody3D`, for recording magnetometer readings beside the field
  they measure.
- `plugin::wasm::ComponentBytes` holds a WASM component as bytes together with
  their SHA-256, and `WasmPluginCache::build_sync_controller_from_bytes_with_streams`
  / `build_async_controller_from_bytes_with_streams` build a controller from one
  without touching the filesystem. The cache compiles one component per digest,
  which it computes from the bytes itself, so two copies of a component share a
  compilation and different bytes never share an entry; a path and a digest are
  separate entries. `plugin-wasm` now depends on `sha2`.
  ([#556](https://github.com/sksat/orts/issues/556))
- `plugin::wasm::GuestLimits` says what one WASM controller guest may use (see
  the Changed entry on guest limits). `WasmPluginCache::with_guest_limits`,
  `WasmController::new_with_limits` and `AsyncWasmController::new_with_limits`
  build under given limits; every other constructor uses the defaults.
  ([#556](https://github.com/sksat/orts/issues/556))
- `PropellantPool` is the propellant a spacecraft carries: one pool, one floor,
  and what is left is the mass the state carries above it. A floor of zero is
  refused — it would sit on the singularity of `F/m`, and a boundary search
  steps past the floor by design, re-stepping an interval under the mode that
  held before the crossing. `SpacecraftDynamics::with_propellant` registers it
  and `with_propulsion` registers a model that draws on it; a propulsion model
  is evaluated exactly as any other until the pool is empty, and then it is not
  asked at all. Which models burn propellant is the caller's to say: guessing
  from a negative mass rate or from a name would stop drag or a wheel too.
- `SpacecraftDynamics::load_breakdown` answers the acceleration magnitudes and
  the body torques from one evaluation of every model, as a `LoadBreakdown`
  re-exported from `orts::spacecraft`. `ExternalLoads` carries
  both, so a caller that wants both — telemetry reporting one sample — had no
  reason to evaluate every model twice, which for a 22-panel spacecraft is
  50 µs of shadow geometry each time. The one-sided accessors stay as they
  were, each projecting what its caller asked for from `model_breakdown`:
  going through `load_breakdown` would build the half that caller discards, and
  a torque-only call — every `orts run` output sample — has no use for the
  gravity field either.
  ([#470](https://github.com/sksat/orts/pull/470))
- `orts::eclipse` holds the bodies that can block the Sun, so more than the
  central one can: `OccultingBody` carries a body's position, radius and shadow
  geometry, `default_occulters` gives the set for a central body, and
  `illumination` combines them into the one fraction a force model or a sensor
  asks for. A lunar orbiter now enters the Earth's shadow — measured over 2026,
  a 100 km lunar orbit spends 4.0–7.7 hours a year inside it, in runs of up to
  257 minutes, on the dates of the lunar eclipses, and Orekit 13.1.7 reports a
  lighting ratio of 0.000 there against this model's 1.000 before the change.
  Bodies whose discs stand clear of each other hide disjoint parts of the Sun,
  so their fractions add, and a body whose disc lies inside another's is
  already hidden by it, so the larger fraction stands; both are exact. Discs
  that meet without either containing the other share part of what they hide,
  and the exact answer there is the area of a union of two circles inside a
  third, which this does not compute: `a + b - ab` stands in, landing between
  the larger fraction and the sum and never turning two partial eclipses into a
  total one. That case is reachable with the lunar set, while the spacecraft
  crosses the Moon's terminator during an eclipse. The geometric rule covers
  two bodies, which is every list this library builds. Beyond two, bodies whose
  discs meet form a group: groups add, which is exact, and within a group the
  shares combine as `1 - Π(1 - aᵢ)`, which is symmetric — no ordering of the
  list can change it — and total only if one body is. The
  shadow geometry belongs to the body rather than the model: a cylindrical
  shadow is 0.5% of eclipse duration for the body a spacecraft orbits and a
  factor of 1.86 for one as far away as the Earth is from a lunar orbit, so a
  distant occulter is conical whatever the central one is. ([#469](https://github.com/sksat/orts/pull/469))
- `SpacecraftDynamics::torque_breakdown` answers the disturbance torque each
  model produces, in the body frame [N·m], beside the existing
  `acceleration_breakdown`. It returns the vector where that one returns a
  magnitude, which carries neither the sign nor the axis: a disturbance turning
  the spacecraft the wrong way reads the same size as one turning it the right
  way, and the direction is what the flat-panel SRP reflection terms
  ([#377](https://github.com/sksat/orts/pull/377)) and the drag facing rule ([#437](https://github.com/sksat/orts/pull/437)) were fixed for.
  The gravity field is absent from the list — it acts on the centre of mass, so
  it exerts no torque about it — and a gravity-gradient torque answers under its
  own model name. ([#466](https://github.com/sksat/orts/pull/466))
- `Recording::log_temporal_scalars` logs a component under a name chosen at run
  time, registering the field names alongside it;
  `Recording::log_temporal` now delegates to it. A per-model telemetry column
  cannot take its name from a type, and the `.rrd` schema carries whatever name
  it is given. `ModelTorqueBody3D` and `torque_columns` build those names:
  `orts.ModelTorqueBody3D:panel_srp`, with fields `panel_srp.torque_body_x_Nm`.
  Model names are encoded reversibly into `[A-Za-z0-9_]`, so two models one
  substitution apart stay in two columns, and repeats of one name are separated
  by `.2`, `.3`. Measured on a round trip, `[`, `]`, `*` and `#` do not come
  back from an entity path. ([#466](https://github.com/sksat/orts/pull/466))
- `Model::eval_in_segment` and `ThrustProfile::throttle_in_segment`, taking an
  `EvalSegment` — the segment in integration time plus the absolute time at its
  start, which a system holding `epoch_0` can produce and a model cannot. Both
  default to `eval` / `throttle`, and `ScheduledBurn` answers for the segment's
  start, which keeps a window `[a, b)` on at the stage that lands on `b`. The
  five systems that evaluate models and the two group composites forward the
  segment to what they hold. Telemetry keeps calling `eval`, so
  `model_breakdown` at a window's end still reads the window as over. ([#453](https://github.com/sksat/orts/pull/453))
- `StateEffector::derivatives_in_segment` and
  `InterSatelliteForce::acceleration_pair_in_segment`, both defaulting to their
  stage-time counterparts. Either can report a boundary, so either can have a
  schedule of its own to hold over a segment. A pair force takes
  `SegmentContext` rather than `EvalSegment`, since `PairContext` carries no
  epoch. ([#453](https://github.com/sksat/orts/pull/453))
- `perturbations::SphericalHarmonicGravity<F: EarthFixedTransform>` — full
  spherical-harmonic gravity from a `tobari::gravity::SphericalHarmonicField`
  (a degree × order window over `SphericalHarmonicCoefficients` loaded from
  EGM96 / EGM2008 / EIGEN-class ICGEM files), rotated through `F`'s
  Earth-fixed chain: ERA-only for `SimpleEci`, the IAU 2006 CIO chain with
  polar motion for `Gcrs`. Non-central terms only (install next to
  `PointMass`, never together with `ZonalGravity`); panics without an
  absolute epoch instead of falling back to J2000. 24 h LEO propagation
  agrees with Orekit (ITRF body frame, real EOP) to 0.93 m at 70×70.
  ([#411](https://github.com/sksat/orts/issues/411))
- Ground-station contact-window detection (`visibility` module): `GroundStation`
  (WGS-84 location + elevation mask), `ContactWindow` (interpolated AOS/LOS, max
  elevation, span-clip flags), the pure `PassTracker` state machine, and a
  frame-aware `VisibilityMonitor<F: EarthFixedTransform>` that turns ECI samples
  into per-station topocentric look angles. ([#112](https://github.com/sksat/orts/pull/112))
- `IndependentGroup::propagate_to_with(t_target, observer)` — propagate while a
  `FnMut(&SatId, f64, &State)` observer runs on every accepted integration step,
  so callers can sample state at integrator resolution. `propagate_to` delegates
  to it with a no-op observer; trajectories stay bit-identical. ([#112](https://github.com/sksat/orts/pull/112))
- Node-messaging layer (`plugin::message`, "msg-io") for flight-software command
  & telemetry: `Message`, `NodeId` (`Ground` / `Satellite(u32)`), `Payload`,
  `NamedValue`, and `Value` (`Boolean`/`Integer`/`Number`/`Text`/`Bytes`),
  re-exported from `orts::plugin`. ([#58](https://github.com/sksat/orts/pull/58))
- `PluginController` transport hooks (default no-op, implemented by the WASM
  backends): msg-io `deliver` / `take_outbound`, and stream-io `stream_deliver`
  / `stream_take` / `stream_close` for raw byte streams. ([#58](https://github.com/sksat/orts/pull/58), [#84](https://github.com/sksat/orts/pull/84))
- WIT v0 plugin interface extended with the msg-io and stream-io channels. ([#58](https://github.com/sksat/orts/pull/58), [#84](https://github.com/sksat/orts/pull/84))

#### Added
- `setup::build_orbital_system_in_frame::<F>` — `build_orbital_system` in an
  explicit inertial frame, taking an EOP-storage factory so the frame-aware
  models (drag, the spherical-harmonic field) can each own a provider over one
  shared table. `HasPosition` is implemented for `OrbitalState<F>` in any
  frame, and `record::SimMetadata` carries the frame name.
  ([#411](https://github.com/sksat/orts/issues/411))
- **BREAKING**: `setup::build_orbital_system`, `build_orbital_system_in_frame`
  and `build_spacecraft_dynamics` take a `setup::CentralGravity` —
  `Zonal { mu }` or `Harmonic(field)` — in place of the separate `mu` and
  `gravity_field` arguments. The point-mass GM has one source
  (`CentralGravity::mu()`, the field's own GM for `Harmonic`), so it can no
  longer disagree with the field's, and the zonal / harmonic exclusivity is a
  variant rather than a check inside the builder.
  ([#411](https://github.com/sksat/orts/issues/411))

#### Changed
- **BREAKING**: `SpacecraftDynamics::inertia` is now
  `SpacecraftDynamics::mass_properties`; read the tensor with
  `mass_properties().at(mass).inertia`.
- **BREAKING**: `CoupledGravityGradient` needs a state that has a mass
  (`HasMass`), as `SpacecraftState` does.
- **BREAKING**: `record::rerun_export` (writing and reading `.rrd`) needs the new
  `rerun` feature: `orts = { version = "…", features = ["rerun"] }`. Without it,
  `orts` no longer builds the Rerun crates. The `orts` command is not affected.
  ([#314](https://github.com/sksat/orts/pull/314))
- **BREAKING**: `record::rerun_export::save_as_rrd` returns an error for an empty
  `app_id`, and an `.rrd` written earlier with an empty one no longer loads:
  Rerun 0.36 refuses it. It also restricts the characters of an application id: one
  with a `.` or a `/`, for example, is written with `-` in their place and a
  short hash at the end. The ids the `orts` command and the examples use are
  written as before.
- **BREAKING**: `plugin::Command` has a `discrete_outputs` field, the on-off lines
  to set, and `plugin::TickInput` has `discrete_inputs`, the ones to read. A struct
  literal has to name them; an empty list keeps the previous behaviour.
- **BREAKING**: `setup::DisturbanceTorques` has a `residual_dipole` field, so
  a struct literal has to name it (`None` keeps the previous behaviour).
- **BREAKING**: `Magnetometer::measure` / `measure_in_frame` and
  `SensorBundle::evaluate` / `evaluate_in_frame` take an
  `OnboardMagneticSources`: the MTQ rods' moments over the interval ending at
  the sample, or `OnboardMagneticSources::none()` for a spacecraft without
  them. It has no default, so a coupled magnetometer cannot be read with the
  MTQ state left out; one is refused with a panic.
- **BREAKING**: sensor noise is a function of its seed and the sim time it is
  asked about. `NoiseModel::apply`, every sensor's `measure` /
  `measure_in_frame` and `SensorBundle::evaluate` / `evaluate_in_frame` take the
  sim time `t` [s] first, and evaluating again at the same `t` gives the same
  reading whatever was read in between; before, the value depended on how many
  times the model had been called, so reading a past instant again gave a
  different value and shifted every later one. `GaussianNoise` and the star
  tracker's pointing noise draw from a SplitMix64 keyed on (seed, `t`, axis),
  with Box–Muller of their own, so the values no longer depend on the `rand`
  release; `rand` and `rand_distr` are dropped. `BiasRandomWalk` is piecewise
  constant on its own grid `k·dt` from `t = 0`, zero before the first point, and
  no longer assumes it is called once per `dt`: the value at a grid point is
  drawn directly by Lévy's midpoint construction, 48 levels deep, so any time
  costs the same and a time beyond `2^48` steps is refused. A non-finite `t` panics, and
  negative or non-finite sigmas are refused at construction.
- **BREAKING**: every WASM controller runs under limits, whichever way its
  component arrived, and a guest past one fails the call with an error naming
  the limit. A *turn* — from the host handing the guest control
  (instantiation, `metadata`, the start of `run`, `wait-tick` returning a tick)
  until the guest hands it back — may last 5 s of wall time, measured with
  epoch interruption; waiting in `wait-tick` for the next tick is not part of
  it. Each linear memory is capped at 256 MiB, each table at 65,536 elements,
  and a store at 32 instances, 4 memories, 16 tables and 1024 component
  resources (WASI streams, pollables). A guest may write 64 `host-env.log`
  records per tick, each cut to 4 KiB; the rest are dropped with one warning. A guest may send 4096
  msg-io messages or 4 MiB of them per tick, and a controller keeps twice as
  many for its caller; messages sent during instantiation or `metadata` are
  dropped (a guest built with the SDK runs `init` in both `metadata` and
  `run`, so they used to arrive twice). WASI clock waits are ready at once, so a guest cannot
  sleep in a host call, where no epoch reaches it; `now` still reads the
  clock. Should another host call block, a controller waits for its guest one
  deadline plus 1 s at most and fails the call, and `Drop` no longer waits on
  a guest that does not stop. `wait-tick` before `run` returns `None` and fails
  construction, where it used to block it forever. Measured on the example
  guests: the largest linear memory is 1,179,648 bytes (`nos3-adcs`) and the
  largest table 109 elements. The engine now interrupts on epochs, so a
  `Store` made directly from `WasmEngine::inner()` must call
  `Store::set_epoch_deadline` before running wasm, or the wasm traps at once.
  A run that completes inside the limits produces the same output as before;
  whether a guest close to the deadline completes can depend on machine load.
  ([#556](https://github.com/sksat/orts/issues/556))
- **Breaking:** a reaction wheel says how its torque follows its command with
  `TorqueResponse`, in place of `Rw::motor_time_constant: Option<f64>`. The
  variant names the model and its field names the quantity —
  `TorqueResponse::first_order_lag(0.05)` rather than `with_motor_lag(0.05)`,
  where 50 ms said nothing about whether it was a time constant or a delay, and
  where `motor time constant` would have named the electrical or mechanical
  time constant of a motor rather than the response of its torque. `None` gets
  a name too: `TorqueResponse::Instant`, the default. `with_motor_lag` stays as
  a deprecated alias. `RwAssemblyCore::has_motor_lag` becomes
  `carries_torques`, which answers what it decides — whether the state carries a
  torque alongside each momentum — rather than what a wheel is: a wheel whose
  torque is instant still has a slot in an assembly that carries them, holding a
  value that tracks its command for telemetry. `RwAssembly::new` checks every
  wheel's response, since the variants can be written directly.
- **Breaking:** `BoundaryKind` has a fourth variant, `TurningPoint { index }`,
  and `BoundaryKind::mode_after` returns `Option<ConstraintMode>` rather than
  `ConstraintMode` — `None` for a boundary that leaves the state and the mode
  where they are. A `match` over the variants, or a caller using the mode a
  boundary moves to, has to handle both. A system implementing
  `HasBoundaries::settle_boundary` itself has to return early on `None`, since
  a boundary that only splits a step settles nothing.
- **BREAKING**: a reaction wheel has to be able to hold momentum. `Rw::new` and
  `Rw::with_max_speed` panic unless the limit the wheel ends up with —
  `max_momentum.min(inertia * max_speed)` — is positive, and
  `RwAssemblyCore::new` panics on a wheel that lost its capacity after it was
  built: `Rw`'s fields are public and `momentum_limit` reads them, so
  `rw.max_speed = 0.0` is enough to empty one. A limit of zero leaves nothing to
  locate a boundary against — the momentum margin starts at zero, which a search
  reads as already crossed, so the wheel is held from the first step and absorbs
  nothing, and the boundary tolerance meant for rounding around a bound
  (1e-12 N·m·s) becomes the whole range the wheel can be in. The check is on the
  limit the wheel ends up with because `Rw::new` derives the speed limit by a
  division that underflows for a large enough inertia (`f64::MIN_POSITIVE` over
  `f64::MAX` gives 0 rad/s). The same requirement `PropellantPool::new` makes of
  a dry mass. ([#529](https://github.com/sksat/orts/issues/529))
- **BREAKING**: `orts::boundary::walk_to_target` returns `BoundaryWalkError`
  rather than utsuroi's `IntegrationError`, because a state a system's own
  constraints refuse is not an integration failure:
  `BoundaryWalkError::StartRejected { t, error }` carries a `StartStateError`
  with what refused it, what it read, and — for a group, walked as one
  composite state — which satellite, so a termination is recorded against the
  spacecraft a caller has to fix rather than the one walked first. The solver's
  failures stay as `BoundaryWalkError::Integration`. A caller that matches on the error wraps
  its arms in `Integration`; one that only formats it can keep doing so, and
  the reason a group records for a terminated satellite is unchanged.
  `HasBoundaries::validate_boundary_walk_start` and
  `StateEffector::validate_state` are what answer, both defaulting to `Ok(())`.
  The first takes the time the walk starts at, because a system can prescribe
  what a constraint reads: `AugmentedAttitudeSystem` takes its mass from a
  function of time, so the same state is above a propellant floor at one
  instant and below it at another.
  A mass below the propellant floor, a pool mode disagreeing with the mass it
  carries, a wheel past its limit or held by its mode away from its bound, and
  a state whose `aux` / `modes` lengths or `aux_bounds` values disagree with
  what the registered effectors declared are now refused at the entry to every
  boundary-aware propagation path — a direct `Integrator::integrate` handles no
  boundaries and runs no check, the same limit the modes themselves have:
  the independent group, a coupled group (which asks each satellite),
  `AugmentedAttitudeSystem`, the CLI's controlled loop, and a direct
  `walk_to_target`. `Scheduler` asks each satellite before it groups anything,
  so one that cannot start is dropped and the rest of its component is still
  flown over that interval — a composite walk refused by one member integrates
  nothing, which would leave its peers at a time the scheduler's clock has
  already passed. `CoupledGroupParts::is_event_termination` is replaced by
  `stop: Option<ComponentStop>`, which says whether the walk ended on an event,
  on a refused start state or on an integration error: what the scheduler does
  about a component differs by kind, and one bool could not carry three
  answers.
  They used to be silent: a hand-built 99.5 kg with a 100 kg floor came back
  from its first step *at* 100 kg — half a kilogram of propellant the input
  never had — because settling a boundary the state already sat past is what
  the walk does. ([#523](https://github.com/sksat/orts/issues/523))
- **BREAKING**: a thruster no longer carries a dry mass, and neither does an
  assembly: `ThrusterSpec::dry_mass`, `Thruster::with_dry_mass`,
  `ThrusterSpec::with_dry_mass` and `ThrusterAssemblyCore::new`'s second
  argument are gone, and the floor is the spacecraft's — `PropellantPool`,
  registered with the dynamics. Two thrusters carrying their own floor could
  disagree about when the spacecraft is empty, and the comparison they each
  made inside the right-hand side (`state.mass <= dry_mass`) is what a
  boundary search cannot have: it flips between the stages of a re-stepped
  interval, which reports a crossing at the wrong time. `orts.toml` grows the
  same requirement — `[satellites.thruster] dry_mass` is required and must be
  positive, where it used to default to zero.
- **BREAKING**: the four load breakdowns of `SpacecraftDynamics` —
  `model_breakdown`, `torque_breakdown`, `acceleration_breakdown` and
  `load_breakdown` — take `&AugmentedState<SpacecraftState<F>>` where they took
  `&SpacecraftState<F>`. Whether the propulsion burns is the pool's mode, the
  same value the right-hand side gates on, and a mode lives in the augmented
  state; reading the mass instead let a record disagree with the trajectory on
  a path that settles no boundaries. A caller holding `sat.state` passes it
  whole rather than reaching into `.plant`.
- **BREAKING**: `BoundaryExchange` gains `mass: Option<f64>`, the mass a
  boundary fixes. An effector that returns only angular momentum keeps
  compiling by filling the rest in — `BoundaryExchange { angular_momentum_body,
  ..Default::default() }` — which is also what keeps a later field from
  breaking it.
- **BREAKING**: how closely the propagation locates the time a state reaches a
  limit is a setting rather than the 1 ms default every path hard-coded.
  `IndependentGroup::with_root_search` and `CoupledGroup::with_root_search` take
  a `RootSearch`, `propagate_controlled` takes one between the integrator and
  the event check, and `orts run` / `orts serve` read
  `--root-t-tolerance` / `[integrator] root_t_tolerance`, which is rejected at
  config time — for every integrator, since they all locate a crossing the same
  way — if it is not positive and finite. How many halvings a tolerance needs
  follows from it rather than bounding it: the CLI asks for
  `⌈log₂(widest / t_tolerance)⌉` of them, plus 64 for the subnormal range an
  interval near `t = 0` reaches, where `widest` is the run's own span. `dt`
  does not bound the interval — it is only the *first* step for the adaptive
  pair, which multiplies an accepted step by up to 5 (DP45) or 6 (DOP853) and
  does so repeatedly — but the propagation does, since a step is clamped to the
  target it walks to. The tolerance is the width the search
  narrows a crossing's interval to, and so how far the time it returns can be
  from the sign change it found: a wheel driven at a constant `τ` is held
  `τ · t_tolerance` past its limit, and the body keeps the momentum for that
  much of the exchange. It bounds that localization and not the distance to the
  crossing the spacecraft would really have, which also carries the state's
  integration error and, where the value is flat there, the slope that turns a
  small error in the value into a large one in the time. Each halving costs one
  more re-step of the interval being narrowed, and the spacing of f64 at the
  time in question is the floor under the tolerance — the search stops once
  halving no longer changes the interval, so at `t = 1e15` a quarter-second
  interval halves once and stops whatever was asked for. Measured on a wheel whose limit falls
  at 5.3 s, inside the step from 5.25 to 5.5: asked for a micro-second the walk
  reports 5.3, asked for a fifth of a second one halving already brings the
  interval inside the tolerance and it reports 5.375.
- **BREAKING**: a `StateEffector` reads its evaluation context from one
  `EffectorInput`, and it declares the boundaries its own state can reach.
  `derivatives(&self, input, aux_rates)` replaces
  `derivatives(&self, t, state, aux, aux_rates, epoch)`: `t`, `state`, `aux`
  and `epoch` are the input's fields, the buffer it writes its rates into stays
  the second argument, and the input also carries the state's discrete `modes`
  and the segment being stepped. The new trait
  methods — `boundaries`, `boundary_value`, `settle_boundary`, `mode_dim` — are
  all defaulted, so an effector with no boundaries declares none. Alongside
  them, `AugmentedState` gains a `modes: Vec<ConstraintMode>` field that a
  struct literal has to name, `AuxRegistry::register` takes the effector's
  `mode_dim` as a third argument, and a `DynamicalSystem` propagated by a group
  must also implement `HasBoundaries` (every method defaulted, so
  `impl HasBoundaries for X {}` is enough for a system with no boundaries).
  A boundary's value is read in the segment the step belongs to, the one the
  derivatives were taken in, so a part that holds a value across a segment — a
  commanded burn — answers the boundary with what the state was integrated
  under rather than with the value from the other side of a switch.
  A boundary's value is a margin: positive while the boundary is ahead, exactly
  zero on it, negative past it — and a state the walk starts from is settled
  onto the boundary whenever that margin is negative at all, since from there
  the margin only goes further negative and no sign change is left for the
  search to report. What an effector's `boundary_tolerance` suppresses is a
  second report of a crossing already located, which is the search's own guard, so `EffectorBoundary` carries no crossing direction —
  reaching one is the margin running out, and a bound a value would rise into
  is written with its sign flipped. One side being the crossed side is what
  lets the propagation recognise a state that is *already* past a boundary,
  which no search can find, and settle it before it steps.
  A state handed to one of these systems must carry a mode for every one its
  effectors registered; the first evaluation panics otherwise, as it already
  does for an auxiliary vector of the wrong length. A state without them could
  not say which constraints hold, so every boundary declared for those
  effectors would read as inactive and a group would walk a wheel past its
  limit with the walk running. `initial_augmented_state` builds the vector.
  A wheel's momentum limit is now the propagation's to keep, and only a path
  that runs `orts::boundary::walk_to_target` — the groups, the CLI's controlled
  path, or that function called directly — keeps it. A caller stepping such a
  system through `Integrator::integrate` leaves every wheel in `Free`, and a
  0.53 N·m·s wheel driven at 0.1 N·m for 20 s ends at 2.0 N·m·s.
  A saturating constraint cannot be a comparison inside the right-hand side: the
  root search re-steps the same interval with different widths, and a comparison
  that flips mid-step mixes modes across the RK stages, which makes the search
  converge on a time `0.2r` late (measured, `DESIGN.md`). The mode therefore
  lives in the state, and nothing in the integration writes it.
- `IndependentGroup` and `CoupledGroup` advance every solver through the same
  three calls (`stepper`, `from_checked_state`, `advance_to`), where the RK4
  branch used to run a step loop of its own. Two things that loop did
  differently from the adaptive steppers change with it. A fixed-step error — a
  state that went non-finite, or a `dt` the grid at that time cannot carry — is
  recorded as a termination for the satellite, where it used to come back as the
  `Err` of `propagate_to`: **a group at `t = 1e15` propagated in steps of `0.1`
  now terminates that satellite with `StepBelowSpacing`** and carries the others
  on. And **the state of the step that failed is no longer stored** — RK4
  assigned it, the adaptive steppers kept the last state they had accepted — so
  `satellites()` and `into_parts()` hand back a finite state, and the
  satellite's own clock stays at the end of the last completed segment. What a
  termination records is unchanged: the time the failed step landed on, and the
  error as its reason. ([#458](https://github.com/sksat/orts/pull/458))
- **BREAKING**: `SurfacePanel` gains a public `outline: Option<PanelOutline>`
  field, so a struct literal has to name it. `PanelSrp` and `PanelDrag` now skip
  a panel that another one completely covers, which they previously computed as
  fully lit. Only panels carrying an outline take part: a panel built with
  `at_com` produces the same force it always did and neither casts a shadow nor
  receives one. `SurfacePanel::rectangle` builds one with a boundary, deriving
  the area from the half-extents, and `SpacecraftShape::cube`'s six faces now
  carry theirs — their own forces are unchanged, but a panel added beside the
  cube can be found behind a face. ([#424](https://github.com/sksat/orts/pull/424))
- **BREAKING**: `setup::build_orbital_system` / `build_spacecraft_dynamics`
  take a trailing `gravity_field: Option<Arc<SphericalHarmonicField>>`:
  `Some` installs `SphericalHarmonicGravity` (Earth only, epoch required,
  `mu` must equal the field's GM — asserted), `None` keeps `ZonalGravity`.
  ([#411](https://github.com/sksat/orts/issues/411))
- `SatelliteParams` carries an optional `SpacecraftShape`, and
  `build_spacecraft_dynamics` installs `PanelSrp` and `PanelDrag` from it in
  place of the isotropic `SolarRadiationPressure` and `AtmosphericDrag`. The
  outer shape is one object, so panels drive both forces rather than one of
  them. `build_orbital_system` installs neither: panel forces need an attitude.
  `SurfacePanel` gains `with_cp_offset`, which is what turns a panel force into
  an attitude disturbance. ([#386](https://github.com/sksat/orts/pull/386))
- `SurfacePanel::back_face` builds the other side of a thin plate: the normal is
  negated, the area, `cd` and centre of pressure carry over, and the optics are
  given, since the two sides of an array differ. A panel is one face and both
  force models drop a face pointing away from the Sun or the flow, so a plate
  written as one panel produces nothing for half of the attitudes it sees — and
  the torque about an off-centre pressure point goes with it. Not for a face of
  a closed body, whose far side is already another panel. ([#395](https://github.com/sksat/orts/pull/395))
- `orts::setup` registers disturbance torques, and `SatelliteParams` carries a
  `DisturbanceTorques` selection to say which. `build_spacecraft_dynamics`
  installs the gravity-gradient torque from it; `build_orbital_system` installs
  none, since an orbit-only system has no orientation for a torque to act on and
  discards `torque_body`. Callers no longer register environmental models
  themselves — the CLI had been adding this torque on the same line in two entry
  points, with nothing keeping the two in step. Actuators (RW, MTQ, thrusters)
  stay with the caller, since they come from the spacecraft's own hardware
  description. ([#382](https://github.com/sksat/orts/pull/382))
- `SurfacePanel` carries `optics: PanelOptics { specular, diffuse }` in place of
  a lumped `cr`, with the absorbed fraction derived as `1 - specular - diffuse`.
  A single coefficient fixes the SRP force magnitude face-on but leaves its
  direction undetermined at oblique incidence, which is what the flat-panel fix
  below needs. `PanelOptics`' fields are private so `new`'s validation cannot be
  bypassed by a struct literal: a specular above 1 makes the absorbed fraction
  negative and points the Sun-line component of the force toward the Sun.
  `SpacecraftShape::Sphere` keeps `cr` — for an isotropic surface a lumped
  coefficient is the whole model, and there is no incidence angle for the
  specular and diffuse terms to depend on. `SurfacePanel::at_com` takes the
  optics as a required argument and `SpacecraftShape::cube` takes them in place
  of `cr`, so the change surfaces as a compile error rather than as a silently
  different SRP force: `Cr = 1.5` maps to no single `(ρ_s, ρ_d)` pair, and
  since the force direction now depends on that split, no default reproduces the
  old behaviour anywhere but face-on. Pass `PanelOptics::absorber()` when the
  surface is genuinely unknown. ([#377](https://github.com/sksat/orts/pull/377))
- **BREAKING**: `EntityStore::timelines` holds `TimelineColumn` rather than
  `Vec<TimeIndex>`, and a column now carries the logical rows it covers.
  Appending goes through `ComponentColumn::push_at`, which states the row and
  checks it; `push` is removed, and `scalars_per_row` and the `data` / `rows`
  fields of both column types are crate-private, since a column whose map and
  data disagree reports values at other rows' times. Read a column with
  `scalars`, `scalars_per_row()` and an axis with `times`, or by row: `get_row`
  takes a stored index, `at_logical_row` an entity
  row. ([#375](https://github.com/sksat/orts/issues/375))
- `StateEffector` is now frame-generic — `StateEffector<S, F: frame::Eci =
  SimpleEci>` returning `ExternalLoads<F>`, like `Model<S, F>` — so effectors
  produce loads already in the host inertial frame. The defaulted `F` keeps
  existing `StateEffector<S>` impls compiling unchanged. ([#148](https://github.com/sksat/orts/pull/148))
- Sun- and Moon-dependent results move with `arika`'s ephemeris frame fix (SRP,
  third-body, eclipse geometry, sun sensors, and the Harris-Priester density
  bulge): the ephemerides return J2000 directions now instead of
  mean-equinox-of-date ones, a 0.335° change in 2024. Agreement with Orekit
  improves accordingly — the GEO 3-day third-body oracle goes from 218 m to
  0.33 m, and the three shorter Harris-Priester oracles by 20-40%. ([#359](https://github.com/sksat/orts/pull/359))
- **Breaking**: `SolarRadiationPressure::shadow_body_radius` and its
  `shadow_model` are replaced by `occulters: Vec<OccultingBody>`; `PanelSrp` and
  `SunSensor` hold the same list privately. `without_shadow`,
  `with_shadow_body` and `with_shadow_model` still work — the first empties the
  list, the second replaces it with one body at the origin, and the third sets
  the central body's geometry, leaving a distant occulter the conical one it
  needs — and `with_occulter` adds a body beside them.
  A struct literal naming the old fields no longer compiles.
  ([#469](https://github.com/sksat/orts/pull/469))

#### Fixed
- A walk reports a state its own system refuses where it produced it, as the new
  `BoundaryWalkError::ProducedRejected`, rather than handing it back for the
  next call to refuse. Three things reach that state. A span can be stepped too
  coarsely for a lag it carries: with a speed command at the default gain, a
  50 ms torque lag and a 200 ms step, a rate evaluated inside the step takes a
  sign neither end shows, and it passes through a hold that stops only what
  would carry the wheel past its bound — the momentum leaves the limit and
  settles at 0.9459 N·m·s against a limit of 1.0, with the mode still saying
  `Upper`, which `validate_state` calls invalid. The realized torque is
  positive at every step end there and a 1 ms step holds the momentum at 1.0,
  so nothing goes unreported; the step size alone produces the state. The run
  used to finish and the *next* call refused a state it had not made. A span
  can also hold a crossing the search cannot report, since a step with two
  changes of sign of one boundary's value reports neither. Or a contribution
  can be ungated: a thruster registered with
  `with_model` burns propellant the pool's floor does not stop, and that run
  now stops with the floor named instead of returning a mass below it. A state
  the system accepts is unaffected, and a step well inside the lag holds the
  wheel on its bound as before. `ComponentStop` gained `ProducedRefused` for
  this, since `StartRefused` promises that nothing was integrated and the state
  a caller handed over is what was refused; a coupled group stops the whole
  component on it, as it does on an integration error, because the parts carry
  the last segment that finished.
- A reaction wheel whose motor lags declares where its momentum turns around,
  as the new `BoundaryKind::TurningPoint`, so a brief excursion past its limit
  is held even where the step is coarser than the lag. Braking a wheel that is
  still accelerating outward, from just inside its limit, sends the momentum
  past the limit and brings it back as the realized torque decays through zero:
  with a momentum of 0.999 N·m·s against a limit of 1, ±0.1 N·m and a 50 ms
  time constant, the margin falls through zero at 13.2 ms and rises back
  through it at 59.7 ms. Both are inside a 100 ms step, whose two ends are
  0.0010 and 0.0043 — the same sign — so the wheel was never held there, and
  the momentum reached 1.000534 N·m·s, 0.053% past a limit the wheel cannot
  hold. How far past depends on the lag: with a 500 ms time constant the same
  reversal reaches 1.014 N·m·s, 1.4% over. A 100 ms step now holds the wheel at
  13.7 ms and releases it at 34.8 ms, which is where the torque turns. The momentum is monotone on either side of the turn,
  and that is what the split gives the search to work with.
  `BoundaryKind::mode_after` returns `Option<ConstraintMode>` for this:
  a turning point moves neither the state nor the mode, and it is left out of
  the reconciliation a walk does at its start, where a negative rate is an
  ordinary state rather than a boundary already crossed. A wheel without motor
  lag declares no turning point, since its `dh/dt` is the command and a command
  resting at zero is no turn of the momentum.
- A satellite that receives `Synchronized` velocity kicks lost the rest of a
  `propagate_to` call whenever a termination check ended any satellite's
  computation in the same sync interval. The KDK path applied its closing kick
  and left the loop, so the clock stopped at that interval's end while the call
  returned `Ok` with nothing to say about the span it skipped: measured with
  two satellites pulled by a constant 0.02 m/s² and an unrelated third leaving
  its range at t = 101 s, one `propagate_to(300)` came back at 120 s with the
  kicked satellite at 204 m where the closed form gives 1050 m — 180 s of the
  requested span integrated by nobody. The run now carries on to the requested
  instant. A pair one endpoint left mid-interval is also dropped from the
  closing kick, which used to read that endpoint's position from where it
  stopped and apply the reaction to one side only
  ([#530](https://github.com/sksat/orts/issues/530)).
- A burn that crossed the propellant floor inside a step spent propellant the
  spacecraft did not have. The thruster asked whether the mass was at its floor
  and answered from the state it was handed, so a step that crossed burned at
  full thrust throughout: measured in [#446] with 0.04 kg left, a thrust of
  196.133 N and a one-second step, the spacecraft ended 0.01 kg *below* its
  floor and gained 0.980273 m/s where Tsiolkovsky gives 0.784375 m/s for the
  propellant it had — 25% too much. Running dry is now a boundary the
  propagation locates: `PropellantPool` declares it, the mass is put on the
  floor, and the mode it carries is what stops every consumer of that
  propellant. A state with no mass — which a search reaches on purpose, since
  it re-steps an interval under the mode that held before the crossing — is
  outside the domain of `F/m`, so the system drops the acceleration every model
  and effector reported there and keeps the rest; without that the derivative
  was `[inf, NaN, NaN]` and the walk failed on a state it was going to discard.
  The mass rate is what is kept: it is not singular in the mass, and it is what
  carries a step's endpoint across the floor, so suppressing it would leave both
  ends of a wide step above the floor and hide the crossing inside it. The same case now lands on the floor and gains Tsiolkovsky's ΔV
  to within 1e-6 m/s under RK4, DP45 and DOP853. What is left over is the
  impulse for the propellant burned past the floor before the crossing was
  located, which is `ṁ · t_tolerance` of it — a nanosecond of localization is
  1e-10 kg, worth 2e-9 m/s.
- A reaction wheel that reached its momentum limit took angular momentum out of
  the spacecraft: over a 20 s run of a 0.53 N·m·s wheel driven at 0.1 N·m, the
  body-frame total `I·ω + Σ aᵢ hᵢ` lost 7.5e-3 N·m·s under RK4 at `dt = 0.25`
  and 8.4e-2 N·m·s — 16% of the wheel's own limit — under DP45 at
  `atol = rtol = 1e-3`. The wheel's momentum was an `aux_bounds` entry, so the
  projection clamped it back to the limit after every step, while the body had
  already integrated the reaction that carried it past: the clamp destroyed
  exactly that much of a conserved total, and the looser the step, the more
  there was to destroy. Reaching the limit is now a boundary the propagation
  locates by bisection, and `settle_boundary` puts the momentum on the limit and
  returns the overshoot to the body as `ω += I⁻¹ (δh a)`. While a wheel is held
  at its limit it exchanges no torque with the body but keeps its gyroscopic
  term `−ω × H_RW`, and it comes loose when the torque the motor asks for turns
  inward. The same run now conserves the total to 1e-9 N·m·s under every
  integrator the configuration offers.
  ([#446](https://github.com/sksat/orts/issues/446))
- **Breaking**: `SunSensor` reported a direction that was not a unit vector
  once noise was enabled, and `SunDirectionBody::new` now returns
  `Option<SunDirectionBody>` rather than `SunDirectionBody`. A caller that built
  one itself takes the `None` arm for a vector with no direction, or
  `.expect(...)` where the input is known to be a direction. The sensor normalized the satellite→Sun direction, rotated it into
  the body frame, added the noise, and wrapped the result without normalizing
  again, while the type and the WIT both document a unit vector: with a noise
  model that scales its input by 1.1 the reported vector had length 1.1, and
  with the built-in Gaussian noise at σ = 0.01 each sample was off by about 1%.
  A guest reading the dot product as a cosine, or recovering an angle from the
  components, got a wrong value. `SunDirectionBody::new` now normalizes and is
  the place the invariant is enforced, so no producer has to remember to; it
  answers `None` for a vector with no direction — any non-finite component, or a
  length of zero, which additive noise can produce by cancellation — and the
  normalization scales by the largest component first, so components whose
  squares overflow still yield a unit vector. `SunSensor::measure` also stops
  passing on the satellite-at-Sun-centre case, which used to hand out the raw
  (unnormalized, then noise-scaled) difference. `illumination` is unchanged in
  every case: it is the geometric fraction of the Sun in view, not a flag for
  whether the read succeeded, so the two reasons for `direction: None` are told
  apart by it — 0 is an eclipse, positive is a direction that could not be
  measured. The WIT records that taxonomy.
  ([#447](https://github.com/sksat/orts/issues/447))

- The default `omega_body` of `AtmosphericDrag` and `PanelDrag`, and the
  `perturbations::OMEGA_EARTH` re-export, are `arika::earth::ERA_RATE`. The
  co-rotating atmosphere turns with the frame's `R` step, so its angular
  velocity is the rate that step advances at rather than the geodetic nominal
  constant. **Drag accelerations and panel torques change**, by 9.46e-9 relative
  for `AtmosphericDrag` and 7.63e-9 for `PanelDrag`'s cube — measured on the
  snapshot states, where the tolerance is 1e-12 relative, so the expected values
  were updated rather than the tolerance.
- The Orekit reference fixture drops its `omega_earth_rad_s` metadata field,
  and the generator drops the constant behind it. The field sat under a
  "Constants matched to Rust orts" note while Orekit's drag takes the
  co-rotation velocity from the ITRF transform, so it never described what
  generated the reference data — and with `OMEGA` corrected there is no Rust
  value for it to match. Nothing reads the field. The GCRF generator's copy of
  the same constant, which nothing used at all, goes with it. ([#480](https://github.com/sksat/orts/pull/480))
- The two panel-drag acceleration snapshots compare against a relative
  tolerance. They read `1e-12 * expected.magnitude().max(1.0)`, and the
  accelerations are ~1e-9, so the floor turned the intended 1e-12 relative
  bound into 1e-12 absolute — 7.9e-4 of the value, eight orders looser than
  asked. That left a factor of 1e5 of slack against the 9.7e-18 the ERA rate
  moves the acceleration by, so the snapshots went on passing. The torque
  assertion beside them already avoided a floor for this reason. ([#480](https://github.com/sksat/orts/pull/480))
- A scheduled burn is flown even when it is shorter than an integration step.
  `IndependentGroup` and `CoupledGroup` ran the integrator from the current time
  straight to the target, so a `BurnWindow` narrower than the largest gap
  between adjacent stage times fell between them: `[0.1, 0.2)` under RK4 with
  `dt = 1` spent none of its 3.399e-4 kg of propellant. Tightening the tolerance
  does not help, because while no stage lands inside the window the error
  estimate is exactly 0 and the controller accepts the step. A window covering a
  whole step spent 5/6 of its propellant, the stage on its exclusive end reading
  the throttle as off. Both loops now walk the boundaries the system reports and
  integrate each segment on a system bound to it, with a fresh stepper per
  segment. **Trajectories through a scheduled burn change**, as does the
  propellant spent. ([#453](https://github.com/sksat/orts/pull/453))
- `ConstantThrust` spreads its Δv over `[start, end)` rather than
  `[start, end]`, and answers for the segment it is being integrated over. Its
  burn used to count both of its own ends, so with the span split at those edges
  the stage on the end of the segment before the burn and the one on the start
  of the segment after it both read the thrust as on: measured on a 0.1 s burn
  with RK4 at `dt = 1`, the propagation applied 4/3 of the Δv asked for. Keeping
  the end inclusive is worse under segments than it was per stage, since the
  segment beginning where the burn ends would thrust for its whole length.
  **A burn's last instant no longer thrusts**, and the Δv over the burn is the
  Δv given. ([#453](https://github.com/sksat/orts/pull/453))
- `PanelSrp` and `PanelDrag` give a partly shadowed panel the share of the
  force its lit part earns, acting at the centre of that part, instead of a
  whole panel's force at the panel's own centre of pressure. The shadow test
  used to answer "all lit" or "all dark" per panel, so a panel half in shadow
  pushed as if it were whole: on a 1 m cube bus with a 2 m x 1 m solar array
  either side, that produced a false SRP torque of 5.6x to 9.6x the true one
  once the Sun passed 77 deg from an array's normal. Shadows are united rather
  than taken one at a time, so a panel covered by two others between them is
  found as well. **Aerodynamic torque changes the same way**: the two models
  share the geometry, so a panel half in the wake now carries half the area at
  the centre of the exposed part. Panels without an outline are unaffected.
  Panels within 1e-12 of edge-on to the source are dropped, which is where the
  shadow projection leaves the range of `f64` and where the force is worth
  1e-12 of face-on. ([#444](https://github.com/sksat/orts/pull/444))
- The WASM host's `magnetic-field-eci` answers with the central body's field
  instead of Earth's. Both backends built their host state with a fixed
  `TiltedDipole::earth()` and never saw the body, so a plugin on a Mars run got
  Earth's field — the one path #372 left behind, because a guest can call this
  import whether or not its config declares a magnetic device. The host now
  takes the body and uses `tobari::magnetic::NoField` where there is no model,
  the same rule the CLI's devices follow
  (`orts::magnetic::field_is_modelled`), so the reading is zero rather than a
  field measured one body away. No WIT change: the signature already returns a
  bare `vec3`, and zero is a value it can carry.

  **BREAKING**: `WasmController::new`, `AsyncWasmController::new`, their
  `new_with_streams` forms and the `WasmPluginCache::build_*_controller*`
  builders take a `KnownBody`. `WasmPluginCache::build_controller`, a legacy
  alias with no callers, is removed — an entry point that picks a body for you
  is what this fixes. ([#431](https://github.com/sksat/orts/issues/431))

- `PanelDrag` applies drag to the face turned into the flow, not the sheltered
  one. `v_rel` is the spacecraft's velocity through the atmosphere, so in the
  body frame the gas arrives from `+v_rel`; the facing test read
  `cos θ = n̂·(-v̂_rel)`, which selects the face behind the body, while `PanelSrp`
  selects the face turned toward the Sun. The panel shadow geometry takes its
  incoming direction from the model, so the shadow moved with the facing rule
  and fell on the sheltered side too; it now falls on the side the gas arrives
  from. That is a change of side and nothing else: how much of a partly covered
  panel is left lit, and where its force acts, are as
  [#444](https://github.com/sksat/orts/pull/444) left them. Where two opposite faces share their area and
  `cd`, as the ones `SpacecraftShape::cube` builds do, the force magnitude comes
  out the same either way, since `cd · area · cos θ` sums to the same value
  whichever of the two is picked; `cd` and the area belong to the face, so a
  pair that differs in either changes magnitude as well. What changes in every
  case is which `cp_offset` the force acts through, so on a body whose opposite
  faces sit at different offsets the attitude disturbance pointed in the wrong
  direction, and a single-sided panel turned into the flow produced no drag at
  all. A new Orekit
  fixture (`tools/generate_orekit_panel_drag_fixtures.py`) pins the face
  selection and the cos θ law against Orekit's paneled drag model. ([#437](https://github.com/sksat/orts/pull/437))
- `SurfacePanel::at_com` and `SurfacePanel::rectangle` reject a direction vector
  whose magnitude cannot be computed, instead of building a panel whose normal
  is infinite. They normalised first and then checked the result was long
  enough, which `[1e-200, 1e-200, 1e-200]` passes: its squared norm underflows
  to zero, so normalising divides by zero and gives an infinite normal, and
  every force computed from it is NaN. The magnitude of the vector the caller
  passed is now what is checked, which also covers `[1e300, 1e300, 0]`, whose
  squared norm overflows. ([#424](https://github.com/sksat/orts/pull/424))
- `load_as_recording` restores a component the .rrd carries on only some of an
  entity's rows, rather than dropping it. It had to drop it while a column could
  not say which rows it covered: filling the absent rows with zeros would have
  put a value the file never carried into the CSV `orts convert` writes, and
  dropping the rows would have cost the trajectory. A row holding only some of
  the component's fields is still left out, and a component no row holds whole is
  still not reported. ([#375](https://github.com/sksat/orts/issues/375))
- A component logged at only some steps keeps the times it was logged at.
  `log_temporal` decided whether a call began a new row by comparing row counts,
  so a short column lined up with the *leading* rows: logging attitude from step
  5 onward wrote steps 5-9 at t=0-4. The row is now named by its `TimePoint`,
  and `ComponentColumn` and the new `TimelineColumn` each carry which logical
  rows they cover (`RowMap::Dense` for a column logged every step, so the common
  case costs nothing). Skipping a component at a step is how "no value here" is
  said, and needs no new call. ([#375](https://github.com/sksat/orts/issues/375))
- A `TimePoint` that names an axis the entity's other rows do not, or names its
  axes in another order, no longer splits or misplaces a row. Two points are one
  row when they name the same axes at the same indices, whatever order they were
  built in, and `with_*` replaces the index for an axis rather than appending a
  second one. `+0.0` and `-0.0` are one instant, and a `NaN` time gives one row
  per step rather than one per component. ([#375](https://github.com/sksat/orts/issues/375))
- Both .rrd loaders join scalar columns on the recording's time index, so a
  component present at only some of the times no longer shifts its values onto
  earlier rows. `load_rrd_data` serves `orts replay` and `orts serve`'s history
  read-back; `load_as_recording` serves `orts convert`, where a sparse column
  used to reach the CSV as a mix of two times (`Position3D` came back as
  `[100.0, 201.0, 0.0]`, pairing one time's `x` with another's `y`). One row-key
  set now serves all of an entity's columns, since `EntityStore` keeps one
  timeline for them, and it follows position and velocity: a moment where either
  is incomplete is no row at all, and a component recorded at only some of the
  times is left out rather than zero-filled, a zero being indistinguishable
  downstream from a measured coordinate. A static field, which has no timeline,
  and a child entity, which has times of its own, no longer add rows to the
  entity above them. A recording indexed by a timeline of its own naming joins on
  that timeline as well: `sim_time` and `step` are the names `orts` writes, and
  treating any other as no timeline at all fell back to column position. One
  such name serves the whole recording, and it identifies a row alongside
  `sim_time` and `step` rather than instead of them: two axes are separate
  dimensions, so a `frame` of 1 is neither an `iteration` of 1 nor a `step` of
  1, and two rows of one `sim_time` at different `frame`s are two moments. Same
  defect as the browser-side decoder in this PR: the three decode independently,
  and all three carried it. ([#366](https://github.com/sksat/orts/pull/366))
- `PanelSrp` gives each flat panel its reflection force. The per-panel force was
  `-P·Cr·A·cosθ·ŝ`, always anti-Sun; a flat plate's specular reflection and
  diffuse re-emission push along the panel normal, and that term was absent, so
  the force followed `F = -P·A·cosθ·[(α + ρ_d)·ŝ + 2·(ρ_s·cosθ + ρ_d/3)·n̂]` only
  for a black panel. The SRP torque was wrong in direction, not just magnitude:
  where the centre of pressure lies off the ŝ–n̂ plane, `r × ŝ` and `r × n̂` point
  different ways, so no choice of `Cr` recovers the right answer. For a solar
  array (ρ_s ≈ 0.2, ρ_d ≈ 0.1) the missing term carries ~30% of the force at 45°
  incidence. Present since the model was introduced, 0.2.0 included.
  Japanese-labeled diagrams of the law, the two force components and the torque
  direction: [photon fates](docs/src/assets/srp-flat-panel/photon-fates.svg),
  [force composition](docs/src/assets/srp-flat-panel/force-composition.svg),
  [torque direction](docs/src/assets/srp-flat-panel/torque-direction.svg).
  ([#377](https://github.com/sksat/orts/pull/377))
- Solar force models take their geometry from the central body. The default
  third-body Sun and the cannonball SRP both read the geocentric Sun vector
  whatever the central body, so from Mars in 2026 the Sun sat up to 176° away
  from where Mars sees it — SRP pushed the wrong way, 242–311% off as a vector
  — and the tidal term was scaled by up to 3.8x. SRP also took Earth's radius
  for its shadow, which put the eclipse at the wrong distance from a body of
  another size; third-body gravity has no shadow and was wrong in the vector
  alone. `ThirdBodyGravity::sun_from_body`, `SolarRadiationPressure::for_body`
  and `PanelSrp::for_body` take a `KnownBody`; `default_third_bodies` and the two `build_*` builders
  return `Result`, so a central body with no Sun ephemeris is reported instead
  of propagated with the Sun in the wrong place. Panel SRP is included: it turns
  both the force and the torque, since the panel's angle to the Sun line decides
  each.

  **BREAKING**: `SolarRadiationPressure` gains a private `sun_position_fn`
  field. Its other fields are `pub`, so a downstream struct literal built one
  directly; that no longer compiles. Construct it through `for_earth` or
  `for_body` and the `with_*` builders, which is how the crate has always built
  it. `PanelSrp` and `SunSensor` gain the same field, and their fields were
  already private. ([#372](https://github.com/sksat/orts/pull/372))
- The sun sensor's Sun direction comes from the central body too
  (`SunSensor::for_body`). It read the geocentric vector, so on Mars the force
  models were right while the attitude-control input was up to 176° off.
  **The CLI's sensor now sees an eclipse.** It was built with
  `SunSensor::new()`, which carries no shadow body, so the reading was sunlit
  everywhere including behind the Earth; `for_body` gives it the central
  body's conical shadow. Measured at 7000 km directly behind the Earth:
  `direction: Some(..), illumination: 1.0` before, `direction: None,
  illumination: 0.0` after. A controller plugin that unwrapped the direction
  now has to handle its absence.
  ([#372](https://github.com/sksat/orts/pull/372))
- Sun-centred propagation keeps its SRP: the Sun is the origin there, so the
  satellite-to-Sun vector is `-r_sat` and nothing eclipses it. Only the
  third-body term drops out. ([#372](https://github.com/sksat/orts/pull/372))
- The Sun-from-central-body vector is checked against Orekit's DE ephemeris
  (`arika/tests/oracle_body_sun.rs`, fixture from
  `tools/generate_body_sun_fixtures.py`): 7 bodies over 6 epochs from 2000 to
  2075, comparing direction and distance. arika builds this vector from the
  Meeus series for Earth, that series minus the lunar one for the Moon, and the
  Standish elements for the planets, and its other tests compare one of those
  against another — so the same sign, phase or ecliptic-to-equatorial error
  could hold across all of them. Agreement is within 0.4' for Earth, the Moon,
  Mercury and Venus, 1.2' for Mars, 6.5' for Jupiter and 16.9' for Saturn,
  against the 23.4° an unrotated ecliptic vector would give.
  ([#372](https://github.com/sksat/orts/pull/372))
- `PanelSrp::without_shadow()` drops the shadow and keeps the Sun direction the
  model was built with, the way `SolarRadiationPressure::without_shadow()` does.
  A shadow-free panel model was reachable only through `PanelSrp::new`, which
  reads Earth's Sun — so around another body it lit the wrong face. On
  2026-03-20 Mars' Sun direction is 152.8° from Earth's, and a panel facing
  Mars' Sun comes out with a force of exactly zero through `new`.
  ([#372](https://github.com/sksat/orts/pull/372))
- A magnetic device around a body whose field is not modelled reads zero
  instead of Earth's field. `Igrf` and `TiltedDipole` are Earth's, and they are
  the only field models there are, so a spacecraft around Mars read Earth's
  field and made torque from it. `tobari::magnetic::NoField` is the new zero
  model: the magnetometer reads zero, a magnetorquer's `m × B` is zero, and the
  device is built either way so the same spacecraft definition can be pointed
  at any body. `orts run` warns once per device naming the body. The WASM
  host's `magnetic-field-eci` still answers with Earth's field
  ([#431](https://github.com/sksat/orts/issues/431)).
  ([#372](https://github.com/sksat/orts/pull/372))
- Moon-centred propagation includes Earth as a third body, which dominates its
  third-body environment and was absent. Sun-centred propagation no longer adds
  the Sun as a third body to its own orbiters.
  ([#372](https://github.com/sksat/orts/pull/372))
- `AttitudeState::q_dot` halves the angular velocity before forming the
  products rather than the sum afterwards, so it no longer overflows where its
  result is finite: `q = [0, 1/√2, 1/√2, 0]` with `ω = [1.4e308, 1.4e308, 0]`
  has a `q̇.w` near -9.9e307, but the intermediate sum reached -1.98e308 and the
  later halving could not bring the infinity back. ([#343](https://github.com/sksat/orts/pull/343))
- `AttitudeState::is_finite` requires a positive, finite quaternion norm, not
  just finite components. Components around 1e157 are each finite while their
  squares sum to infinity, and such a quaternion names no orientation —
  `orientation()` divides by that norm. `project` leaves it alone rather than
  collapsing it to a plausible-looking zero, so the integrators' finiteness
  check is what has to reject it; until it did, a step that produced one was
  reported as success and its state reached sensors and a plugin
  controller. ([#343](https://github.com/sksat/orts/pull/343))
- Removed an unsound frame re-tag in `SpacecraftDynamics`: effector loads tagged
  `ExternalLoads<SimpleEci>` were relabeled as the host frame `F` without
  conversion, silently mislabeling coordinates for any `F != SimpleEci`. Latent
  (the only shipped effector is torque-only) but wrong for a translational
  effector. ([#148](https://github.com/sksat/orts/pull/148), [#103](https://github.com/sksat/orts/issues/103))
- SRP shadow model now uses the central body's radius. `build_orbital_system` /
  `build_spacecraft_dynamics` constructed SRP via `for_earth`, whose default
  shadow radius is Earth's 6378 km regardless of the central body — in a
  Moon-centered simulation the shadow cylinder was ~3.7× too wide, wrongly
  eclipsing satellites and under-applying SRP. Both builders now size the
  shadow to `BodyProperties::radius` via a shared `build_srp` helper.
  ([#385](https://github.com/sksat/orts/pull/385))

- A negative `sim_time` reaches the .rrd. `save_as_rrd` set the timeline through
  `set_duration_secs`, which converts via the unsigned `std::time::Duration`:
  the value was rejected and the previous row's timestamp stayed in place, so
  `-30, -20, -10, 0, 10` was written as `0, 0, 0, 0, 10`. ([#379](https://github.com/sksat/orts/pull/379))

#### Performance
- `save_as_rrd` writes .rrd columns through `RecordingStream::send_columns`
  instead of one `rec.log()` call per value, so the call count scales with the
  number of fields rather than the number of rows — 32,500 calls became 13 for a
  2500-row, 13-field segment. The row-oriented loop was 165ms of
  `HistoryBuffer::flush`'s 224ms on the calling thread, against 55ms of Arrow
  IPC + LZ4 on the writer thread and 0.2ms for the 665KB file write. Chunks are
  split at 8192 rows, since bypassing the batcher puts chunk boundaries in the
  caller's hands. ([#379](https://github.com/sksat/orts/pull/379))

#### Removed
- **BREAKING**: the `orts::tle` module is removed; TLE parsing moved to
  `arika::tle` (decoding into the shared `arika::elements::Sgp4Elements`).
  Downstream code using `orts::tle` must migrate to `arika`. ([#87](https://github.com/sksat/orts/pull/87))

### `orts-cli` (Rust, crates.io, binary)

#### Changed
- **BREAKING**: the CSV from `orts convert` and `orts run --format csv` always
  starts with an `entity` column, whatever the number of satellites. It holds the
  whole entity path, such as `/world/sat/iss`. A file with one satellite used to
  have no id column, and one with several had `satellite_id` holding just `iss`. A
  script that reads columns by number is off by one: read them by the names in the
  header line, or add one. The `# satellites = ...` line and the `# --- iss ---`
  separators are gone.
- `orts convert` writes every entity the `.rrd` has a time series for. It used to
  write only what was under `/world/sat/`, so the Moon of the Apollo 11 example,
  and the reference orbit and errors of the Artemis 1 example, were dropped from
  the CSV without a warning. An entity recorded by position alone has empty
  velocity cells, and the orbital elements are filled for satellites only.
  A path that holds a comma or a quote is quoted, as RFC 4180 has it.
- `orts run` records the central body's constants at
  `/world/celestial_body/earth`, which used to be `/world/Earth`.
- A satellite id with a control character, such as a line break, is refused.
- **BREAKING**: a WebSocket client of `serve` sends a controller's component
  instead of naming a file on the server. A controller `path` in a
  `start_simulation` or `add_satellite` is refused with an `error`, and the
  server does not open it; before, it read the file the client named —
  measured with a FIFO, the read never returned, the simulation stopped
  streaming, and new connections got no reply. A client now sends the
  component's bytes as one binary message on `/ws`; the server answers
  `controller_uploaded` with their SHA-256 and size, and the controller config
  names the component by `sha256 = "<64 lowercase hex digits>"` in place of
  `path`. The server accepts uploads only when started with
  `--allow-controller-upload`; without it, a binary message and a `sha256`
  controller are refused with `WebSocket WASM controllers require starting
  orts serve with --allow-controller-upload`. The client may send the
  component and a message naming it back to back, without waiting for the
  reply. A connection keeps what it received
  until it closes, and names only that: a client that reconnects sends its
  components again, and controllers already built keep running. A component is
  at most 8 MiB, a connection keeps at most 4, and all connections together
  hold at most 128 MiB, given back as each closes; past any of these the upload
  is refused with an `error`, and a message past the socket's 8 MiB limit
  closes the connection without one. Receiving a component checks its size and
  its first 8 bytes only; whether it compiles is found out when a satellite is
  built from it. A `--config` file still names its controller by `path`, and
  refuses a `sha256`, which only a connection can resolve. In the TypeScript
  bindings `ControllerConfig.path` becomes optional, `ControllerConfig.sha256`
  is added, and `WsMessage` gains `controller_uploaded`.
  ([#556](https://github.com/sksat/orts/issues/556))
- `run` and `serve` run every WASM controller under the guest limits of
  `orts` (a 5 s turn deadline, memory and msg-io caps). In `serve`, a guest
  past one halts the run with `simulation halted: …` naming the limit, where a
  guest that never returned used to hold the manager until the process was
  killed. `serve` drops the msg-io messages a controller sends after each
  tick: it routes none, and they used to pile up for the whole run.
  ([#556](https://github.com/sksat/orts/issues/556))
- **BREAKING**: `serve` refuses a `space_weather` file path in a WebSocket
  `start_simulation`, as it refuses `[gravity_field]`: a client may leave it
  out or ask for `"auto"`, the CelesTrak fetch. A path named a file on the
  server, which the manager then read — measured with a FIFO, the read never
  returned and the server stopped completing new WebSocket handshakes. A
  `--config` file and `--space-weather <PATH>` still take a path, since the
  person starting the server names it.
  ([#556](https://github.com/sksat/orts/issues/556))
- **BREAKING**: `run` and `serve` refuse a command-line flag their simulation
  would not read. A command takes its simulation either from a config
  (`--config`, or the `orts.toml` a bare `run` finds) or from an orbit on the
  command line, and the tuning flags (`--dt`, `--atol`, `--integrator`,
  `--duration`, `--frame`, `--gravity-field`, …) apply only to the second.
  `run --config mission.toml --dt 1` used to integrate at the config's `dt`
  without a word — a fixed-step run gave the same output to the last digit with
  and without the flag. Now clap refuses, with a usage error (exit 2), a tuning
  or orbit flag beside `--config` (`the argument '--config <CONFIG>' cannot be
  used with '--dt <DT>'`) and a tuning flag with no orbit (`the following
  required arguments were not provided: <--sat …>`). That covers `serve
  --config` with `--sat`, which dropped the orbit in silence, and `run --dt 1`
  over an `orts.toml` it finds. The flags are declared as argument relations on
  `SimArgs`, so a flag counts because it was written, whatever its value; the
  hand-built check `serve` had (`WrittenFlags` and its flag table) is gone. When
  several flags are dropped, the error names all of them only if `--config`
  comes first: clap reports the first conflict it meets, and the rest appear in
  the usage line. The `--plugin-backend` flags are unaffected, since both
  commands apply them either way. To move a flag into a config: `--dt`,
  `--duration`, `--output-interval` and `--epoch` are top-level keys of the
  same name; `--integrator`, `--atol`, `--rtol` and `--root-t-tolerance` go in
  `[integrator]` (`type` for the integrator); the gravity flags go in
  `[gravity_field]` (`path`, `degree`, `order`); `--sat altitude=400` is a
  `[[satellites]]` entry with `orbit = { type = "circular", altitude = 400 }`.
  A config has no key for an OMM file, and a TLE goes in as its two lines, so
  run those from the command line instead.
  ([#550](https://github.com/sksat/orts/issues/550))
- `--tle-line1` or `--tle-line2` alone, and `--gravity-degree` or
  `--gravity-order` without `--gravity-field`, are usage errors (exit 2). A lone
  TLE line used to panic in `SimParams::from_sim_args`.
  ([#550](https://github.com/sksat/orts/issues/550))
- **BREAKING**: `serve` names a tuning flag because it was written, not because
  its value differs from the default. `serve --config mission.toml --atol 1e-10`
  used to start in silence: the value equals the default, so the flag read as
  absent, and the config's `atol` ran rather than what the command line asked
  for. The check only runs where nothing reads these values — a `--config`
  builds them with `SimParams::from_config`, an idle server takes them from its
  client's `start_simulation` — so whatever was written is dropped. A command
  that used to be accepted because its values matched the defaults is now
  refused by name. ([#522](https://github.com/sksat/orts/issues/522))
- `serve` runs its plugins in the async mode
  `--plugin-backend-async-mode` asks for, including for fleets a client starts
  later: the flag rides `PluginBackendOverrides` into every `SimParams` the
  manager builds, and `ServeEngine` creates its plugin cache with the mode
  instead of with `WasmPluginCache::new()`, whose mode is always
  `Deterministic`. Leaving the flag out keeps `serve` on `Deterministic`, which
  is what a server nobody asked has always done — so a command line that does
  not name the flag runs as before. The flag carries no clap default, because
  the two commands differ: left out, `run` uses `throughput` and `serve`
  `deterministic`. What `throughput` buys `serve` is the multi-worker runtime: its step
  drives satellites in turn, so the control steps do not overlap the way
  `run`'s do ([#548](https://github.com/sksat/orts/issues/548)).
  ([#536](https://github.com/sksat/orts/issues/536))

#### Added
- `[[satellites.mechanisms]]` gives a satellite joints that move, such as the hinges
  of its solar array paddles. The controller sets one off with an on-off output line,
  and sees what `[[satellites.limit_switches]]` put on its input lines: a switch
  closes when a joint gets to an angle. `fault` makes a mechanism that is not
  released, or gets stuck on the way, so the flight software's own timeout can be
  tried. The motion does not change the satellite's. The CSV, the `.rrd` and the
  messages of `orts serve` have the angle of each joint and whether each mechanism
  has failed.
- `magnetorquers.time_constant` [s] makes each rod's moment approach a new
  command with a first-order response, so a magnetometer read soon after the
  MTQ is switched off still sees its field decaying; left out, a command takes
  effect at once. An RK4 step (the shorter of `--dt` and the controller period)
  longer than a fifth of it gets a warning, since the transient's torque is then integrated coarsely.
  `magnetorquers.remanence` [A·m²] is the moment each rod's core keeps after a
  full drive (a datasheet's residual moment), between 0 and `max_moment`, and
  `magnetorquers.remanence_curve = [[v, R], ...]` a measured curve instead:
  `R` [A·m²] kept by a demagnetized rod after a drive of `v` times its limit,
  ending at `v = 1`, of at most 64 points. A curve the fitted operators miss by more than 5% of its largest remanence is
  refused, as is one with both keys. The rods start off and demagnetized; in
  the controlled loop each MTQ command the controller returns is applied to
  them, and both the MTQ torque and a coupled magnetometer read their moments.
- `disturbances.residual_dipole = [mx, my, mz]` [A·m², body frame] models the
  torque of the spacecraft's residual dipole in the geomagnetic field, in
  `run` and `serve` alike, and a magnetometer table takes
  `residual_field = [bx, by, bz]` [T, body frame] for the constant field the
  magnetization makes at the sensor. Non-finite components are refused. About
  a body with no field model the torque is zero, with a warning.
- A `sensors` entry can be a table as well as a name. `{ type = "magnetometer",
  mtq_coupling = [[...], [...], [...]] }` gives the field each MTQ rod makes at
  the magnetometer per A·m² [T, body frame], one row per rod of
  `magnetorquers`. In the controlled loop the magnetometer then reads the
  command held over the interval ending at the tick, before the controller
  returns the next one, and the recording reads the same at that instant; a
  satellite without a controller reads its MTQ as off. A coupling without
  `magnetorquers`, with a row count other than the rods', or with a non-finite
  component is refused, and so are two magnetometer entries with different
  couplings, since one magnetometer is built. A negative or non-finite
  `magnetorquers.max_moment` is refused rather than panicking at the build.
- `orts run` records the magnetometer readings of a satellite with attitude at
  every output sample, with a controller or without one: each magnetometer's
  reading [T, body frame] and the geomagnetic field at the same instant with no
  sensor in between. The sensors are evaluated again at the output time, which
  at a controller tick gives what the controller received, since the noise is a
  function of the sample time. The geomagnetic field is recorded for every
  satellite with attitude about a body with a field model, magnetometer or not.
  Declaring only magnetometers on a run without a controller no longer warns
  that the sensors go unread.
- `orts serve --realtime` advances every simulation the server runs — the
  one its command line starts and each `start_simulation` — at wall-clock
  speed, 1 sim s per wall s, one `stream_interval` per step. Without it a
  simulation runs faster than real time (100x at the default `--dt`). Each
  interval is stepped when its start is due and its states — and the
  terminations it produced — are sent when its end is, so no client sees a
  state or a termination ahead of the wall clock. A simulation that
  falls more than 1 s behind skips ahead instead of stepping back to back to
  catch up, with a rate-limited warning; a resumed run carries on 1:1 from
  where it resumed. A pause or a terminate is handled during the wait rather
  than after it. A status or a `query_range` answered during the wait stops
  at the states already sent, and a satellite added then is answered at once
  but announced, with its first state, when the interval's end — the time it
  joins at — is due. Simulations with stream-io streams, already realtime, share
  this pacing: their pace is anchored to the start instead of to each tick,
  so it no longer drifts behind by the loop's own time per tick, and their
  states go out at the end of the tick instead of the start.
- `start_simulation` takes an optional `pacing` (`"realtime"` /
  `"accelerated"`); left out, the server's `--realtime` decides. `info` names
  the pacing the simulation runs at (`orts replay` leaves it out), and the
  `status` a connection opens with while idle names the server's default as
  `default_pacing`. The pacing is not a `SimConfig` key: the config describes
  the simulation, which `orts run` reads as well.
- `frame` / `--frame {simple-eci|gcrs}` and `eop` / `--eop {auto|PATH|zero}`:
  propagate `orts run`'s orbit-only path in `Gcrs` — the IAU 2006/2000A CIO
  chain with observed IERS EOP (polar motion included) — instead of the
  ERA-only `SimpleEci`. `auto` downloads `finals2000A.all` from IERS with a
  24 h cache, a path loads a local series, `zero` asks for the model CIP only.
  `gcrs` is Earth-only, requires an EOP source, and is refused for attitude
  fleets, controllers and `orts serve` (all `SimpleEci`-locked) rather than
  silently falling back. With `auto` or a file, a run whose span leaves the
  EOP table is refused before propagation, naming the table's and the run's
  MJD ranges: past the table the transform would hold the last row and lose
  accuracy without saying so, which only `zero` opts into explicitly. The
  recording metadata names the frame (`# frame = gcrs`), and `orts replay`
  refuses a recording propagated in any frame but `simple-eci`: the viewer
  applies the ERA-only Earth rotation to everything it draws, so it would
  show wrong ground tracks without a word.
  ([#411](https://github.com/sksat/orts/issues/411))
- `[gravity_field]` config table (`path`, `degree`, `order`) and
  `--gravity-field <PATH> [--gravity-degree N] [--gravity-order M]` on `run` /
  `serve`: install a full spherical-harmonic geopotential from an ICGEM `.gfc`
  file in place of the J2/J3/J4 zonal model, and use the file's GM as the
  simulation's μ (initial states, derived energy, CSV/RRD metadata, WS
  `info`). Earth only; `degree >= 2`, `order <= degree` are checked by
  `config validate`, the file is opened at run time. Not accepted over the
  WebSocket `start_simulation` (it names a server-side file). The propagation
  frame stays `SimpleEci`, so the field is rotated by ERA only.
  ([#411](https://github.com/sksat/orts/issues/411))
- `[[satellites.panels]]` gives a satellite a flat-panel outer surface, with
  `area` or `half_extent` + `in_plane_x` ([#424](https://github.com/sksat/orts/pull/424)), `normal`, `cd`,
  `specular`, `diffuse`, `cp_offset`, `two_sided`
  ([#399](https://github.com/sksat/orts/pull/399)) and `back` ([#395](https://github.com/sksat/orts/pull/395)).
  `half_extent` gives the panel a boundary, which is what lets another panel be
  found covering it completely, seen from the Sun or the flow; a panel given
  only an `area` produces the same force when lit but takes no part in
  shadowing.
  A panel is one face, so a thin plate — a solar array — has to ask for its far
  side: `two_sided = true` where the two sides look the same, or `back` where
  they differ optically, which also carries the reflectivities that differ (an
  empty `back = {}` says the same as the flag). Either way the area, `cd` and
  centre of pressure are shared, and `two_sided = false` beside `back` is
  rejected as a contradiction. Writing panels
  makes SRP and drag attitude-dependent, and an off-centre centre of pressure
  turns them into attitude disturbances — which is what the isotropic
  `srp_area_to_mass` / `ballistic_coeff` cannot express. Panels require
  `attitude` and are rejected alongside those isotropic parameters, since both
  would describe the same force. A list of zero panels is rejected too: omit
  the key for an isotropic cross-section, since a surface of no panels
  describes nothing. Panel accelerations report on the wire under
  the name of the force (`drag`, `srp`), because that channel is per force
  rather than per model; `perturbations` names the model, and for an attitude
  satellite it now comes from the dynamics being propagated rather than from a
  rebuilt orbit-only system. ([#386](https://github.com/sksat/orts/pull/386))
- `[satellites.disturbances]` selects which environmental disturbance torques a
  satellite models, `gravity_gradient` defaulting to true — the behaviour
  attitude propagation has always had. A sibling of `[satellites.attitude]`
  rather than a field inside it: that table states the attitude state and the
  body's properties, this one selects which environment models get solved.
  Specifying it without `attitude` is rejected. ([#382](https://github.com/sksat/orts/pull/382))
- Ground-station contact-window reporting in `orts run`: declare stations with
  `[[ground_station]]` (`name`, `latitude_deg`, `longitude_deg`, `altitude_km`,
  `min_elevation_deg`); detected windows print to stderr ordered by AOS, with
  UTC timestamps, sim-time offsets, and max elevation (`*` marks windows clipped
  by the sim span). Earth-centered, epoch-required. ([#112](https://github.com/sksat/orts/pull/112))
- Contact windows are sampled at integrator resolution (every accepted step /
  control tick) rather than at `--output-interval`, so detection no longer
  depends on the output decimation. (A pass shorter than one integrator /
  control sample gap can still be missed.) ([#112](https://github.com/sksat/orts/pull/112))
- `--omm <file>` for CCSDS OMM input (JSON / KVN / XML; `-` for stdin), parsed
  with `arika::elements::parse`; rejects a TLE payload and points to `--tle`. ([#87](https://github.com/sksat/orts/pull/87))
- `--stream-stdio SAT/STREAM` on `orts serve` — wire one declared stream-io
  stream to stdin/stdout over the kble-socket protocol so orts can run as a kble
  `exec:` plug. That stream's WebSocket endpoint then answers HTTP 409; the
  server shuts down when the stdio peer closes. ([#114](https://github.com/sksat/orts/pull/114))
- stream-io kble bridge in `orts serve`: each declared stream is a binary
  WebSocket endpoint at `/stream/{sat}/{stream}` driven by a realtime loop;
  undeclared pairs return HTTP 404. Streams are declared per satellite via the
  config `streams` field. ([#106](https://github.com/sksat/orts/pull/106))
- Config-driven command timeline for flight-software command & telemetry:
  `[[command]]` entries with `t` (sim-time), `sat`, `kind`, and an optional typed
  `args` table, delivered deterministically by the host at the scheduled tick
  (`orts run`). ([#58](https://github.com/sksat/orts/pull/58))
- WebSocket protocol TypeScript types are generated from the Rust types via
  `ts-rs` (`#[derive(TS)]` on the protocol enums, `SimConfig`, `SatelliteInfo`,
  …). Bindings are emitted into the viewer when `cargo test -p orts-cli` runs,
  and CI fails if they drift. ([#95](https://github.com/sksat/orts/pull/95))
- `orts run --json` emits a machine-readable run summary on stdout — `status`,
  the resolved `simulation` parameters, each satellite's `samples` count and
  `final` position/velocity, and the output `artifacts` — while diagnostics stay
  on stderr. Aimed at scripts and coding agents driving orts. Because stdout then
  carries the JSON, the simulation data must be written to a file: combining
  `--json` with data on stdout is rejected. ([#214](https://github.com/sksat/orts/pull/214))
- `orts run --output -` writes the simulation data to stdout. `-` is the
  canonical stdout sentinel; the previous `stdout` keyword is kept as an alias. ([#214](https://github.com/sksat/orts/pull/214))
- `orts config` subcommand group steering users and coding agents toward the
  config file as canonical input: `config example [--format toml|json|yaml]`
  prints a ready-to-edit example config, and `config validate <path> [--json]`
  checks a config and reports the verdict (human-readable on stderr, or a
  machine-readable JSON verdict on stdout with `--json`; exit 0 valid / 2
  invalid). The `--sat` help now points to this path. ([#216](https://github.com/sksat/orts/pull/216))
- `orts --help` (and `-h`) now ends with copy-pasteable examples covering the
  main workflows (run to a file, the `--json` run summary, `config
  example`/`validate`, and `serve`), so the common — and agent-relevant — paths
  are discoverable without leaving the terminal. ([#217](https://github.com/sksat/orts/pull/217))

#### Changed
- `orts run`'s downlink log records moved from info/debug to debug/trace. They
  fire per satellite per outbound message per control tick, so with a backend
  installed, info would bury every other diagnostic on a fleet-sized run and add
  a locked stderr write inside the integration loop. ([#390](https://github.com/sksat/orts/pull/390))
- `--tle` is TLE-only again (2LE/3LE; `-` for stdin) and pairs with the new
  `--omm`; element-set parsing is now backed by `arika::tle` / `arika::omm`
  instead of the removed `orts::tle`. (Previously `--tle` also auto-accepted OMM.) ([#87](https://github.com/sksat/orts/pull/87))
- Mutually-exclusive orbit-source flags now error instead of silently letting one
  win: `--sat` vs `--tle` / `--omm` / `--tle-line1` / `--tle-line2` /
  `--norad-id`; `--tle` vs `--omm`; file sources vs inline `--tle-line1` /
  `--tle-line2`; and `--tle-line1` / `--tle-line2` must be given together. ([#87](https://github.com/sksat/orts/pull/87))
- TLE epoch day-of-year is validated against the (leap-aware) year length, so a
  malformed field is rejected rather than rolling into another year. ([#87](https://github.com/sksat/orts/pull/87))
- Config files, `orts config validate` and the WebSocket `start_simulation`
  payload reject input the simulation cannot honor, instead of resolving it to
  something else: an unknown `[integrator] type` or `atmosphere` (previously
  dp45 / the exponential model), two
  satellites whose ids name one recording entity (previously one entity and one
  CSV section for both; compared on the entity, so `a` and `/a` collide as they
  do in the recording, while the same id string twice shared its `[[command]]`
  target as well), and an attitude block no
  rigid body could have — an inertia tensor that is not positive definite or
  violates `I1 + I2 >= I3` on its principal moments, `mass <= 0`, or an
  `initial_quaternion` that cannot be normalized. The `integrator` /
  `atmosphere` spellings a config accepts are now exactly the ones the
  equivalent CLI flag accepts.

  A key nothing reads is named rather than refused: the run goes ahead, so a
  config written for a newer `orts` still works here, and `duraton = 100` no
  longer runs for one orbital period in silence. `orts config validate` carries
  the paths in its `warnings`, `run` and `serve` report them at warn level, and
  the server names the ones in a client's `start_simulation` or `add_satellite`. A `type`-tagged
  block — `[satellites.orbit]`, `[satellites.controller]`, the reaction wheels
  and the magnetorquers — refuses instead: `serde_ignored` cannot see inside an
  internally tagged enum, so there is nothing to name there, and a dropped
  `inclinaton = 51.6` would leave the orbit equatorial. A singular inertia tensor previously panicked in
  `SpacecraftDynamics::new`; under `orts serve --config` that happened inside
  the spawned manager task, leaving the server listening with no simulation and
  no error to the client. ([#351](https://github.com/sksat/orts/pull/351))

#### Added
- `orts serve` sends the force and the torque of every model on the wire, in the
  body frame, as `model_loads: [{ model, force, force_body_n, torque_body_nm,
  panels }]` beside `accelerations`, and keeps it through the history segments so
  a replayed window reads the same as a live one. `panels` says which panels the
  force acts on and where, for the models that sum over `[[satellites.panels]]`:
  `{ panel, point_body_m, force_body_n }` for each panel that has a force on it.
  Only a satellite with an attitude has `model_loads`. The `info` message lists
  the panels themselves, in the order `panel` counts them, as
  `panels: [{ center_m, normal, area_m2, corners_m }]` of each satellite. A list
  rather than a map because `Model::name` is not unique: two models of one
  spacecraft can answer the same name, and a map would carry whichever came last. The name is the model's own, where `accelerations` renames a panel
  model to the force it computes — a torque is reported per model, and which
  model produced it is what a reader is checking. `force` is the name
  `accelerations` has.

  A controlled satellite now reports its accelerations too, where it reported
  none, and a satellite added at run time reports both breakdowns from its
  first sample rather than from its second — the controlled one from its
  dynamics before it moves into the group, the orbit-only one through the same
  snapshot every later sample goes through. ([#470](https://github.com/sksat/orts/pull/470))
- `orts run` writes the force of every model too, in the body frame [N], as
  `panel_drag.force_body_x_N` and so on beside the torque columns, and the panels
  of each satellite in the metadata: `# panels = <JSON>` in a CSV. Forces and
  torques are in exponent form there (`1.234567891e-9`), so that one of a few nN
  keeps its digits. The viewer draws the forces and the panels on the spacecraft
  when it opens the file. `orts replay` sends the forces, the torques and the
  panels of an `.rrd` as `orts serve` does. The viewer opens the torque charts for the
  models the `.rrd` has, which `SatelliteInfo::torque_models` names on the wire.
- `record_panel_forces = true` in the config makes `orts run` write the force on each
  panel and the point it acts at too, as `panel_drag.panel.0.force_body_x_N` and
  `panel_drag.panel.0.point_body_x_m`. Off by default: for a satellite of 10 panels
  the file is twice as large.
- `orts run` writes the disturbance torque of every model to the CSV and the
  `.rrd`, one column per model — `gravity_gradient.torque_body_x_Nm` and so on,
  in the body frame [N·m]. Until now nothing torque-related left the library, so
  the SRP and aerodynamic torques the panel models produce could only be checked
  by writing Rust tests: the attitude that came out was the only sign that a
  disturbance was there, and no output separated one model from another. Both
  recording paths carry it, with and without a plugin controller.

  The models are evaluated afresh at each sample's own `(t, state)` rather than
  reusing the integrator's work, whose evaluations sit at internal stage times,
  on states an adaptive step may reject, and where a model reading an
  `EvalSegment` deliberately answers something else at a boundary. That costs
  one derivative evaluation per sample: measured at 50.1 µs against the
  derivative's 50.5 µs for a 22-panel spacecraft, so roughly a quarter more work
  under RK4 when `output_interval` equals `dt`. ([#466](https://github.com/sksat/orts/pull/466))

#### Fixed
- **`orts run` and `orts serve` see a short atmospheric entry or impact, and
  `orts run` a short ground-station contact, at any `output_interval`.** With `dp45` or `dop853`,
  they looked at the ends of the integrator's steps only. With an
  `output_interval` longer than a step, a satellite could enter the atmosphere
  and leave it inside one step and fly on, be stopped at 83 km instead of just
  below 100 km, or pass over a station unreported. They now look every 10 s of
  simulation time inside the steps too. A run can therefore end earlier than
  before, at the entry it used to miss. What lasts less than 10 s can still be
  missed, `rk4` looks once per `dt`, and a satellite with a controller has its
  contacts read at the controller's ticks, as before. ([#677](https://github.com/sksat/orts/pull/677))
- `orts replay` of a recording that holds the Moon listed and charted the Moon as
  a satellite. The satellites are now the entities under `/world/sat/`.
- The viewer of `orts serve` shows the day side of the Earth, the Moon and the
  Sun in high resolution again. NASA had moved the images: the Earth's could no
  longer be downloaded from `eoimages.gsfc.nasa.gov`, and
  `svs.gsfc.nasa.gov` gave only a 1280 px wide version of the Moon's and the
  Sun's. They now come from `assets.science.nasa.gov`. After the update,
  `serve` downloads the images of each body it simulates once more (about
  1.1 GB for Mars). The old ones, in `orts/textures` under the system temp
  directory, are no longer used and can be deleted.
  ([#642](https://github.com/sksat/orts/pull/642))
- `serve` refuses to resume a run paused by a fault. An interval steps each
  controlled satellite before the run's clock moves, so a failure after that —
  a controller whose `update` fails once the satellite was integrated to its
  tick, or a stream-io peer that is stuck once every satellite reached the
  interval's end — left the satellites ahead of the clock, and
  `resume_simulation` integrated them again from the older time. Measured on a
  500 km orbit whose controller ticks every 1 s: after a peer that was stuck
  once, the first sample the resumed run sent, for t = 1 s, was the
  satellite's state at 2 s, 7.6 km from where it is at 1 s; after a controller
  that failed on its first tick, the sample for t = 10 s was 7.6 km off as
  well. `resume_simulation` on such a run now
  answers with an error that names the fault, and the run stays paused until
  `terminate_simulation` and a new `start_simulation`. A run paused by a
  client resumes as before. ([#538](https://github.com/sksat/orts/issues/538))
- `serve` answers a WebSocket `start_simulation` once its engine is built, so
  the client that sent the request gets an `error` when the
  `space_weather = "auto"` fetch fails or the engine refuses the config (for
  example `streams` on a satellite without a controller). The server used to
  accept the request as soon as the config passed its checks: a failed
  `"auto"` fetch was reported only on the server's stderr, and the client got
  neither an `error` nor an `info`; an engine refusal went to every connected
  client. A start with a NORAD satellite fetches its TLE once, where it
  fetched it twice.
  ([#555](https://github.com/sksat/orts/issues/555))
- `convert --format` offers only `csv`, the one format it writes. It offered
  `rrd` too and then refused it with `cannot convert to .rrd format (input is
  already .rrd)`, whatever the input was; clap now refuses `--format rrd` with
  `[possible values: csv]` and exit 2. The help says the input is a recorded
  `.rrd` file.
- `convert` reports a CSV it cannot finish writing and exits 1. A reader that
  closed the pipe early (`orts convert --format csv x.rrd | head`) or a full
  disk made it panic with exit 101, while `orts run --format csv | head`
  already reported `Error: writing CSV to stdout: Broken pipe` and exited 1.
  A file it cannot read now prints `Error: reading <path>: ...` in the same
  form. ([#572](https://github.com/sksat/orts/issues/572))
- `run` gives its epoch to the millisecond in the CSV header (`# epoch =`),
  the `.rrd` metadata and the `--json` summary. All three rounded it to whole
  seconds, so a TLE epoch, which carries a fraction of a second, read up to
  0.5 s off: the ISS epoch 2026-09-23T21:12:48.699Z read `21:12:49Z`, about
  2.3 km along-track. Trailing zeros are trimmed, so a whole-second epoch
  reads as before; `# epoch_jd` was and stays exact.
  ([#574](https://github.com/sksat/orts/issues/574))
- A TOML config may give `epoch` as a datetime, without quotes:
  `epoch = 2024-03-20T12:00:00Z`. TOML reads that as its datetime type, which
  serde passes as a map, and the config was refused with `invalid type: map,
  expected a string`, while the quoted form and the same line in YAML ran.
  The TOML loader now gives a datetime `epoch` as its text, checked as a
  quoted epoch is, so an offset such as `+09:00` is refused with the same
  `invalid epoch` error. JSON and YAML still take `epoch` as a string only.
  ([#569](https://github.com/sksat/orts/issues/569))
- `run` writes each output time once. With a decimal output interval the last
  CSV row appeared twice: `--dt 0.2 --duration 3600` gave 18002 rows, the last
  two both `3600.000`. The output times were a running sum of the interval,
  and after 18000 additions of 0.2 the sum is 1.08e-9 short of the 3600 s end,
  outside the 1e-9 in which the run counts itself finished, so the run
  recorded that time and then the end. The times are now `n × interval`, as
  the controlled run already counted them, and a time that lands a rounding
  below the end is the end itself: within 1e-9, or a few ulps of the end at
  large magnitudes. The controlled run wrote its end twice the same way when
  its last boundary landed just below it — with `--output-interval 0.3
  --duration 0.9` it sampled at `3 × 0.3 = 0.8999999999999999` and its tail
  recorded 0.9, both `0.900` — and now samples 0.9 once.
  ([#562](https://github.com/sksat/orts/issues/562))
- `run` and `serve` refuse two orbits on one command line with a usage error
  (exit 2) that names both flags: `the argument '--sat <SATS>' cannot be used
  with '--norad-id <NORAD_ID>'`. They used to panic in
  `SimParams::from_sim_args` (exit 101). Any two of `--sat`, `--tle`, `--omm`,
  `--norad-id` and the `--tle-line1` / `--tle-line2` pair are refused.
  ([#551](https://github.com/sksat/orts/issues/551))
- `run` and `serve` stop with `Error:` and exit 1 when an orbit or a space
  weather source cannot be read, parsed or fetched. They used to panic (exit
  101): a missing or malformed `--tle` / `--omm` file, malformed
  `--tle-line1` / `--tle-line2`, a `--sat` value that does not parse or a key
  it does not know, an unknown `--body`, a NORAD id no source returns a TLE for
  (`--norad-id`, `--sat norad-id=`, or a config orbit of `type = "norad"`), a
  missing `space_weather` file, and an `auto` fetch that fails. In `serve` a
  WebSocket client could reach the same panics, after which the server closed
  every connection until it was restarted: a `start_simulation` whose NORAD
  satellite the server cannot fetch or whose `space_weather = "auto"` fetch
  fails, and an `add_satellite` with a malformed TLE, which also lost the
  running simulation. The server now keeps serving, and the client gets an
  error for each of these requests
  ([#555](https://github.com/sksat/orts/issues/555)).
  ([#554](https://github.com/sksat/orts/issues/554))
- `--sat` refuses a spec with a part it would not read, where it used to run
  a different orbit with exit 0: `altitude800` (no `=`) ran the default 400
  km, `altitude=800,inclination51.6` an equatorial orbit, and a lone
  `tle-line1` a 400 km circle. A key given twice, and keys of two orbits in
  one spec (`altitude` with TLE lines, which dropped the altitude), are
  refused too: one satellite takes one orbit, as a config's
  `orbit = { type = ... }` does. The `--sat` help in `orts run --help` lists every key.
  ([#558](https://github.com/sksat/orts/issues/558))
- An orbit large enough to overflow its derived period was accepted, and each
  mode then read the infinite period differently. The period is derived
  (`2 pi sqrt(r0^3 / mu)` for a circular orbit, `2 pi / n` from a TLE's or
  OMM's mean motion) and is a satellite's end time whenever `--duration` is
  absent, so
  `orbit = { type = "circular", altitude = 1e103 }` — accepted, `r0^3`
  overflows — meant "never finishes" on the orbit-only and spacecraft paths,
  "ends at the next longest period" on the controlled path (measured: 5676.98 s
  next to a 500 km satellite, less than a thousandth of the huge orbit) and
  "runs the historical 3600 s" for a fleet of one. It is now refused where the
  simulation parameters are built, so every mode answers the same, and the
  config's own validation derives the circular case so `orts config validate`
  refuses it as well ([#492](https://github.com/sksat/orts/issues/492)).
- `orts serve` dropped the terminations a chunk had already produced when a
  later interval of the same chunk failed, so a client that was connected never
  heard about them. The engine steps `outputs_per_chunk` intervals (10 by
  default) and returned the samples and the `simulation_terminated` messages at
  the end; a controller fault, a stream-io overflow or an integration error in
  a later interval returned an error instead, and the serve loop paused the run
  without delivering what the earlier intervals had finished. The event stayed
  in the replay list, so a client connecting afterwards read it while the ones
  already connected did not — and a permanent fault (a guest trap, a bad
  command) means there is no later chunk to carry it. A failed chunk now hands
  back both the error and what it produced, and the serve loop broadcasts that
  before it pauses (the state samples unpaced, since nothing follows them)
  ([#487](https://github.com/sksat/orts/issues/487)).
- The angular momentum a saturating reaction wheel used to lose (see `orts`
  above) was lost on the `mode = "controlled"` path too — `orts run
  --controller` and `orts serve` — which stepped with `advance_to` and so had no
  boundary to stop at. It now runs the same walk the groups do, with one guard
  per declared boundary kept across the segments of a span.
- With `--duration` omitted, a `mode = "controlled"` run lasted one orbit of
  whichever satellite the config listed first, so a fleet of a 5500 s and a
  7000 s orbit ran for 5500 s or 7000 s depending on the order they were
  written in. The fleet shares one clock, so "one orbit" is now the longest
  period in it: the shortest horizon that gives every satellite at least one
  initial orbital period. The orbit-only and spacecraft paths still end each
  satellite at its own period. A period that is not a positive finite number is
  skipped, leaving the historical 3600 s; neither covers such a satellite, so it
  is a guard rather than a horizon. An accepted config reaches it: a circular
  orbit is validated on a finite altitude and `radius + altitude > 0`, while
  `2 pi sqrt(r0^3 / mu)` overflows to infinity at `r0 = 1e103`. Refusing such a
  period where it is derived, so every mode agrees, is #492.
  ([#442](https://github.com/sksat/orts/issues/442))
- `mode = "controlled"` ignored `output_interval` whenever the controller was
  slower than it: a span ended only at a controller tick or at `duration`, so
  with a 1 s controller period an `output_interval` of 0.1 still sampled once a
  second, and each sample carried the tick's time rather than the boundary's.
  `next_output_t` also advanced once per firing, so it fell further behind `t`
  on every tick. A span now ends at the earliest of the next fleet event, the
  next output boundary and `duration`, and the boundary is `n * interval` from
  a counter rather than a running sum, which drifts below the multiple from the
  sixth step on.
  ([#442](https://github.com/sksat/orts/issues/442))
- `mode = "controlled"` never stopped a satellite that hit the surface or
  entered the atmosphere. orbit-only and spacecraft hand `body_event_checker`
  to `IndependentGroup`; the controlled loop integrated with no predicate — the
  adaptive arms passed a `Continue`-only closure and `Rk4` used
  `try_integrate`, which has no hook — so a satellite below the surface kept
  being propagated, and `serve` answered `false` from its terminated check by
  construction. All three integrators now go through
  `stepper().advance_to(..., event_check)`: reaching the target commits the
  target time, an event commits the state and time the stepper stopped at, and
  an integration error still leaves the satellite where it was. The check comes
  before the controller, so a tick scheduled at the instant a satellite stopped
  is not run, and a satellite added below the surface never integrates. One
  satellite stopping does not end the fleet's run: `run` records it once at its
  own termination time, reports it the way orbit-only does, and leaves it out
  of later samples and of the visibility feed, while `serve` sends
  `simulation_terminated` for it through the path that already feeds the
  broadcast and the reconnect ring.
  ([#442](https://github.com/sksat/orts/issues/442))
- Running `orts replay` twice on the same RRD sent different messages, because it
  grouped the loaded states in a `HashMap` keyed by entity path. What followed that
  iteration order: the satellite list in the `Info` message, the entity whose
  median sample interval became `dt`, and the order of samples that share a
  timestamp — the overview, `all_states` and a `query_range` reply all merge
  per-entity slices and then sort by `t` with a stable sort, which leaves the
  iteration order in place among equal timestamps. The map is now a `BTreeMap`,
  so each of those follows entity-path order.
  ([#441](https://github.com/sksat/orts/issues/441))
- `orts serve` reports the models a satellite added at runtime carries.
  `satellite_added` announced an empty `perturbations` list, and the retained
  Info — what a client connecting after the add is sent — still held the
  snapshot built at startup, so the added satellite was missing from it
  entirely. Both add paths now read the names off the system they just built,
  and record the satellite in that snapshot.
  ([#474](https://github.com/sksat/orts/pull/474))
- Every satellite's CSV rows carry the columns the header names. The header was
  built from the first satellite's components and each satellite's rows from its
  own, so a fleet whose satellites differ wrote rows of different widths: two
  satellites where only the first has a magnetorquer command give a 17-column
  header and 14-column rows for the second, which no CSV reader can line up.
  The columns are now the union over the fleet, taken once and walked by the
  header and by every row, and a satellite without a component writes its
  fields empty — the same thing a row already did for a component missing at
  that step. Field names come from the recording's component registry, which
  both logging and reading an `.rrd` populate. ([#465](https://github.com/sksat/orts/pull/465))
- `--tle <path>` and `orbit.tle` refuse a file holding more than one element
  set. A catalog of several satellites simulated its first one and said nothing
  about the rest; the run now stops naming how many lines the file has. Split
  the catalog and run one satellite per invocation. ([#462](https://github.com/sksat/orts/pull/462))
- The controlled loop flies a scheduled burn shorter than an integration step.
  `propagate_controlled` ran the integrator from the span's start straight to
  its end, so dynamics carrying a schedule lost it the way the group loops did
  before #453: measured on a `ScheduledBurn` over `[0.15, 0.25)` with RK4 at
  `dt = 1`, the loop spent none of the 3.399e-4 kg of propellant the burn asks
  for. It now walks the boundaries the dynamics report, integrating each segment
  on a system bound to it. A non-finite span is rejected rather than reported as
  covered — `t1 <= t0` is false for a NaN, and so is the loop's own condition.
  Nothing the CLI builds from config declares a boundary today, so this reaches
  a caller assembling a `ControlledSatellite` itself. ([#455](https://github.com/sksat/orts/pull/455))
- `duration` no longer replaces each satellite's orbital period. It is the
  run's end time, but both were carried in one field, so `--duration 120` left
  the CSV header, the RRD `meta/sim/period` and the WebSocket `SatelliteInfo`
  all reporting 120 s as the period of an orbit that takes 5553.6 s — and
  flattened a fleet onto one value, since every satellite was assigned the same
  duration. The end time now comes from `duration.unwrap_or(period)` where a
  horizon is wanted; with no `duration`, an orbit-only or spacecraft run still
  covers one orbit of each satellite, and a controlled run still takes the
  first satellite's period for the whole fleet.
  ([#368](https://github.com/sksat/orts/pull/368))
- `orts serve` integrates an orbit-only satellite on past its period, as
  `orts run` does. When the central body had no J2, `serve` put the satellite
  back on its initial state at the first output boundary past each period. On
  Mercury and Venus, whose runs carry the Sun's third-body pull, that discarded
  what the pull had done. Because the boundary falls after the period, the
  satellite was also rewound by the time between the two, even around the Sun,
  where the orbit is two-body: 42.5 s of motion every period for an orbit at
  twice the Sun's radius sampled every 90 s. ([#606](https://github.com/sksat/orts/pull/606))
- Each controller runs on its own `sample_period`. Two loops moved it: the
  non-realtime `orts serve` cut the timeline at `stream_interval` and called the
  controller once per cut, so the README quick start's config — which leaves
  `output_interval` and `stream_interval` at `dt = 0.01` while `pd-rw-control`
  asks for 0.1 s — ran a 10 Hz controller at 100 Hz and held each command for a
  tenth of its intended span (measured: 100 ticks per second of sim time instead
  of 10); and `orts run` drove every satellite on the fleet's shortest period,
  so a 1.0 s controller beside a 0.1 s one ticked 10 times a second. Both loops
  now propagate to whatever boundary they need under the held command and tick
  only the satellites due there. ([#369](https://github.com/sksat/orts/pull/369))
- `orts` now writes its diagnostics to stderr. With no `log` backend installed
  every `log::` call was discarded, so a displaced stream-io stdio plug, a stream
  socket error, a halted `serve` simulation, and every line a WASM plugin logged
  through the WIT `host-env.log` import all went unreported. The diagnostics the
  rerun crates emit while writing an `.rrd` now appear in the same output.
  `RUST_LOG` selects the level — default `warn,orts=info`, ours at info and
  dependencies at warn — and `NO_COLOR`, or a stderr that is not a terminal,
  drops the styling; `orts --help` documents both. stdout is unchanged: the CSV,
  the `--json` summary, or the `serve --stream-stdio` protocol and nothing else. ([#390](https://github.com/sksat/orts/pull/390))
- `orts config validate` and `orts serve --config` refuse a `tle` or `norad`
  orbit about any body but Earth. SGP4 is Earth's, and `SimParams::from_config`
  reached that rule through a panic, so such a config validated clean and then
  took down `orts run --config`. ([#351](https://github.com/sksat/orts/pull/351))
- `orts config validate` and `orts serve --config` refuse a fleet no
  simulation mode can run: `[satellites.attitude]` or
  `[satellites.controller]` on some satellites but not all, or a controller on
  every satellite with attitude on none. The engine already refused these, but
  `orts serve` builds it inside the spawned manager, so the config validated
  clean, the startup banner printed, and the server sat idle with the given
  config never running. `serve` now exits with the error instead of announcing
  a listening server. ([#351](https://github.com/sksat/orts/pull/351))
- The WebSocket `add_satellite` refuses an id whose entity path
  (`/world/sat/<id>`) already belongs to a satellite in the running fleet. Two
  satellites on one path meant `[[command]]` reached only the one added last. An
  omitted `id` takes `sat-<current fleet size>`, which collides the same
  way. ([#351](https://github.com/sksat/orts/pull/351))
- `orts serve` answers a message that does not deserialize into `ClientMessage`
  with a `{"type":"error"}` frame. The error used to be discarded, leaving the
  client waiting for a response that never came. An unknown key in a
  `type`-tagged block is what fails. ([#351](https://github.com/sksat/orts/pull/351))
- `orts serve` prints its `Server listening` / `WebSocket endpoint` banner only
  after the `--config` file is accepted. Printing it first made a rejected
  config reach a caller that waits on the banner — `cli/tests/ws_e2e.rs`, the
  Playwright specs — as a refused connection rather than as its own error
  message. ([#351](https://github.com/sksat/orts/pull/351))
- `orts run --format csv --output <path>` now writes the CSV to `<path>`.
  Previously every `--format csv` run wrote to stdout regardless of `--output`,
  silently ignoring the given path. ([#214](https://github.com/sksat/orts/pull/214))
- `orts serve` started with a `--config` file now rejects a `[[command]]`
  timeline with a clear error (command timelines run only under `orts run`)
  instead of silently dropping it. ([#58](https://github.com/sksat/orts/pull/58))
- `orts run` honors `[satellites.attitude]`: a fleet with attitude on every
  satellite is propagated with the spacecraft dynamics `orts serve` uses
  (attitude state + coupled gravity gradient), and the CSV gains the quaternion
  and body-frame angular-velocity columns. Previously `run` propagated the orbit
  only unless every satellite had a controller, discarding attitude, actuator
  and sensor config without a warning — the README quick-start config among
  them. The mode rule (orbit-only / spacecraft / controlled) now lives in one
  place shared by `orts run`, `ServeEngine::build` and serve's WebSocket config
  validation, so the same config cannot get attitude dynamics under one entry
  point and not the other. ([#335](https://github.com/sksat/orts/pull/335))
- Config that the running mode cannot act on is reported instead of dropped:
  `orts run` rejects a `[[command]]` timeline with no controller to deliver to
  and rejects declared stream-io `streams` (the run loop has no transport to
  pump them); both entry points reject a fleet that mixes controller config (the
  control loop steps the whole fleet or none of it, so those controllers would
  never run); a WebSocket `start_simulation` now applies the same
  `[[command]]` rejection as `orts serve --config`; adding a satellite carrying
  a `controller` to a running orbit-only simulation is rejected; and `sensors` /
  `reaction_wheels` / `magnetorquers` / `thruster` declared without a controller
  warn on stderr and in `orts run --json`'s `warnings`. ([#335](https://github.com/sksat/orts/pull/335))
- The attitude configs a config alone shows the dynamics cannot be built from or
  started are rejected wherever a config is read — `orts config validate` included, which reported one
  as valid that `run` and `serve` then refused. The checks live on
  `AttitudeConfig` and cover what range checks alone let through: a `NaN` passes
  every comparison, so a `NaN` mass slipped past `mass <= 0.0`; the inertia
  tensor is judged by whether the inverse the dynamics take exists and satisfies
  `I·I⁻¹ ≈ E`, which a magnitude threshold on the determinant cannot decide (it
  rejected a perfectly conditioned `[1e-11; 3]` and accepted `[1e154; 3]`, whose
  inverse comes back as a finite matrix of zeros that answers every torque with
  no angular acceleration); and the torque-free angular acceleration at `t = 0`
  has to be finite. What needs the orbit — the gravity-gradient torque
  in the derivative the simulation actually starts from — is out of its reach and
  stops the run at the first step instead. `orts run` also applies the check
  before dispatching to any mode — the
  controlled path built its satellites elsewhere and skipped
  it. ([#335](https://github.com/sksat/orts/pull/335))
- An `initial_quaternion` that is not a unit quaternion is normalized before it
  is integrated, so it is also the normalized one that appears in the `t = 0`
  output. The config has always accepted any non-zero quaternion; integrating
  the raw one let a large one grow until its norm overflowed. ([#335](https://github.com/sksat/orts/pull/335))
- A `[satellites.controller]` with no `config` table starts the guest on its own
  defaults. The omitted table reached the guest as the string `"null"`, which
  failed its `init`. ([#335](https://github.com/sksat/orts/pull/335))
- The README quick-start config runs as shown, driving the wheels with the
  `pd-rw-control` example plugin. It declared `sensors` and
  `[satellites.reaction_wheels]` with no controller, so nothing commanded
  them. ([#335](https://github.com/sksat/orts/pull/335))

### `orts-plugin-sdk` (Rust, crates.io)

#### Added
- `command.discrete-outputs` sets named on-off lines, and `tick-input.discrete-inputs`
  reads them. What is at the other end is up to the config. The `sap-deploy` example
  settles the satellite, releases two solar array paddles, and reports the one that
  gets stuck after a timeout.
- `msg-io` node-messaging layer for flight-software command & telemetry (and
  future inter-satellite links): a WIT `interface msg-io` (`recv-batch` /
  `send-message`) carrying datagrams addressed by logical `node-id`
  (`ground` / `satellite(u32)`) with a typed `payload`, separate from the
  `tick-io` control plane. The SDK adds a `msg` module (`recv_batch`, `recv_all`,
  `send`, `send_to`, `key_value`, `get`, `get_text`) re-exporting `Message` /
  `Outbound` / `NodeId` / `Payload` / `Value` / `NamedValue`. ([#58](https://github.com/sksat/orts/pull/58))
- `stream-io` raw byte-stream channel for kble virtual-harness integration: a WIT
  `interface stream-io` (`read` / `write` over named streams). orts is a dumb
  byte conduit; framing is left to the FSW + kble pipeline. The SDK adds a
  `stream` module (`read`, `write`, `read_bytes`) re-exporting `StreamRead` /
  `StreamError`. ([#84](https://github.com/sksat/orts/pull/84))
- Example FSWs gain a detumble→nadir mode-transition guard (`commandable-mode-ff`,
  `commandable-mode-rr`). ([#58](https://github.com/sksat/orts/pull/58))

#### Changed
- **BREAKING**: plugins have to be rebuilt with this version of the SDK, and orts
  refuses a `.wasm` built with an earlier one. A `Command` literal names
  `discrete_outputs` as well; `vec![]` sets no line.
- **BREAKING**: `world plugin` now also imports `msg-io` and `stream-io`. The
  change is purely additive (nothing removed or altered), so callback-style
  guests using `orts_plugin!` are unaffected; hand-written `impl Guest` guests
  must regenerate bindings and link the two new host imports. ([#58](https://github.com/sksat/orts/pull/58), [#84](https://github.com/sksat/orts/pull/84))

#### Fixed
- `detumble-nadir`'s Nadir mode points at nadir. It read the star tracker's
  body→inertial attitude as the error quaternion, so its target was the inertial
  identity attitude with zero rate — it never read `input.spacecraft.orbit`, and
  computed neither the LVLH target nor the orbital rate (~1.1e-3 rad/s in LEO).
  Given a spacecraft already holding nadir it commanded 1.0 N·m of wheel torque
  while `current_mode()` reported "nadir". ([#367](https://github.com/sksat/orts/pull/367))
- A tick that cannot build a command now zeroes the actuator its mode drives.
  The WIT `command` contract reads `None` as "no command — hold the previous
  value", not zero, so the last detumble magnetic moment stayed energised through
  the whole nadir phase, and a missing sensor reading left a wheel torque command
  in place, accelerating the wheel toward saturation.
  ([#367](https://github.com/sksat/orts/pull/367))
- `transfer-burn-with-tcm` and `constellation-phasing` circularize at apogee. The
  transfer ellipse's half period runs from *perigee*, but both examples started
  that timer when the finite first burn *ended*, so they lit up as far past
  apogee as the burn's arc. At the bundled 5000 N / 500 kg the miss is 1.66°; the
  lower the thrust, the wider the arc and the larger the miss, without bound.
  Apogee is now detected from the sign change of the radial velocity `r·v`, with
  the timer kept as a watchdog. ([#367](https://github.com/sksat/orts/pull/367))
- The bundled configs, bench scripts and READMEs of both examples pointed at
  `target/wasm32-wasip2/`, where nothing is built: the host loads a component,
  and `cargo component build` writes those under `wasm32-wasip1`. Following the
  documented steps could not find the plugin. `detumble-nadir` had no config at
  all and had never been run end to end; it has one now.
  ([#367](https://github.com/sksat/orts/pull/367))

### `arika` (Rust, crates.io)

#### Added
- `rotation::body_orientation` and `rotation::model_for_body` know Jupiter and
  Saturn, as `planets::rotation::JUPITER` and `SATURN` (IAU 2009). Jupiter is within
  0.005° of Orekit, and Saturn within 0.001°.
- `horizons::HorizonsEphemeris` is a `BodyEphemeris` out of JPL Horizons tables, one
  for each body. The tables may have different bodies at their origins, such as the
  Moon from Earth and Earth from the Sun, and it then has each from each. A table
  whose header names another body than it was given for is refused.
- `horizons::HorizonsTable::interpolate` takes an epoch in any time scale.
- `ephemeris::BodyEphemeris` gives the position and the velocity of one body
  relative to another. `ephemeris::AnalyticalEphemeris` implements it with the
  series of this crate, for the Sun, the Moon and Mercury to Saturn. Implement
  it yourself to use another source: only `position` is required, and the
  velocity then follows from it.
- `tle::parse_all` reads every element set of a TLE catalog, in order, as
  CelesTrak's group queries return them (`GROUP=stations&FORMAT=3LE` or
  `FORMAT=2LE`); the two forms may mix. Each element set is read as
  `tle::parse` reads one, and one missing a line, or cut short at the end, is
  `ParseAllError::Record` at its index. `elements::parse_all` detects the
  format as `elements::parse` does and reads every element set of a TLE
  catalog or an OMM document, and `ParseAllError::map` turns the error inside
  into another type while keeping its place. Pinned by two element sets of
  CelesTrak's `GROUP=stations` in each of the five formats.
- `epoch::DateTime`'s `Display` takes a precision for the seconds:
  `{:.3}` writes `2026-09-23T21:12:48.699Z` (at most nine decimals). The
  seconds are rounded once, to what is written, and carry into the minute,
  hour and calendar as whole seconds do; without a precision they stay whole.
  ([#574](https://github.com/sksat/orts/issues/574))
- `omm::{kvn, xml, json}::parse_all` read every OMM a document holds, in
  document order, as CelesTrak's group queries return them
  (`GROUP=science&FORMAT=...`): the KVN puts OMMs one after another, each from
  its `CCSDS_OMM_VERS` line to the next; the XML is an `<ndm>` holding an
  `<omm>` per satellite (CCSDS 502.0-B-3 §8.12); the JSON is an array. Each
  OMM is read by the single-set `parse`, so a keyword an OMM leaves out is
  missing from it rather than taken from another. A document with one OMM is
  a list of one, and an `<ndm>` or array without any is empty. They stop at
  the first OMM they cannot read, as `elements::ParseAllError::Record` with its
  index; a document that cannot be split is `ParseAllError::Document` (a
  keyword before the first `CCSDS_OMM_VERS`, XML tags that do not nest, or a
  message other than an OMM in the NDM). The single-set `parse` still refuses
  these documents. Pinned by two OMMs of CelesTrak's `GROUP=stations` in each
  format.
- `fetch-eop` feature: `EopTable::fetch` / `fetch_default` download the IERS
  `finals2000A.all` series and cache it at `~/.cache/orts/finals2000A.all`
  (24 h), mirroring `CssiSpaceWeather::fetch`. `ClampedEop::new` wraps any
  `Borrow<EopTable>`, so one shared table can back several force models.
  ([#411](https://github.com/sksat/orts/issues/411))

#### Added
- `arika_wasm::orbit_derived_batch` returns Keplerian elements and the scalar
  orbit quantities for a batch of state vectors, so a browser reading a `.rrd`
  computes them with the same `KeplerianElements::from_state_vector` the CLI
  writes into CSV. A state with no orbital plane (`r = 0`, or `r × v = 0`, which
  includes `v = 0`) comes back as `NaN`s rather than zeros, since zero is a real
  reading for a circular equatorial orbit's angles.
  ([#376](https://github.com/sksat/orts/pull/376))
- `arika::sun::sun_position_from_body` takes a `KnownBody` and returns
  `Result`. The existing `sun_direction_from_body` takes the body as a `&str`
  and answers an unrecognised one with a unit vector along +X — the vernal
  equinox, which is not where the Sun is from anywhere; Uranus and Neptune reach
  that branch, since this crate carries Standish elements for Mercury through
  Saturn only. The new function refuses both those bodies and the
  Sun-as-central-body case. ([#372](https://github.com/sksat/orts/pull/372))
- Element-set parsing ([#87](https://github.com/sksat/orts/pull/87)). A shared
  no-alloc `elements::Sgp4Elements` — a *validated* mean-element set (catalog
  number, UTC epoch, six SGP4 mean elements, B\* drag; angles in radians, mean
  motion in rad/s). Built with `Sgp4Elements::try_new` /
  `TryFrom<Sgp4ElementsFields>`, which enforce finite fields, a positive mean
  motion and an eccentricity in `[0, 1)` (returning `ElementsError`); fields are
  read back with `fields()`, with `semi_major_axis(mu)` and `period()` display
  helpers. The text parsers return `elements::ParsedElementSet` (the elements
  plus owned `OBJECT_NAME` / `OBJECT_ID` identity) and reject element sets that
  fail validation; the format-detecting `elements::parse` dispatches to them.
  - `tle` — NORAD TLE / 2LE / 3LE parser (`tle::parse`) → `ParsedElementSet`, with Alpha-5
    alphanumeric catalog numbers and `OBJECT_ID` normalization.
  - `omm::json` / `omm::kvn` / `omm::xml` — CCSDS OMM parsers for the JSON, KVN,
    and XML serializations. JSON accepts a single object or a 1-element array
    (CelesTrak single-satellite GP) and Space-Track string-encoded numbers.
  - `elements::detect` + `elements::parse` — format sniffing (`elements::Format`) plus a
    unified, BOM-tolerant entry point that auto-detects and dispatches
    TLE / OMM-JSON / OMM-KVN / OMM-XML.
- SGP4 / SDP4 propagation behind the optional `sgp4` feature
  (`sgp4::Sgp4Propagator`): builds from an `Sgp4Elements`, reuses the
  epoch `Constants`, and propagates to a `(Vec3<Teme>, Vec3<Teme>)` state in km /
  km·s. Wraps the `sgp4` crate in AFSPC compatibility mode (WGS72). The
  dependency is pulled with only `libm`, so propagation works in `no_std`
  builds without `alloc`. Validated against the Vallado verification vectors for
  near-earth (SGP4) and deep-space (SDP4) satellites. ([#235](https://github.com/sksat/orts/pull/235))
- TEME↔GCRS / TEME↔SimpleEci frame rotations, turning an SGP4 `Vec3<Teme>`
  state into an integration-frame state. `earth::fk5` adds the equinox-based
  IAU-76/FK5 reduction (IAU-76 precession, full 106-term IAU-80 nutation, mean
  obliquity, equation of the equinoxes, GMST 1982, each reproducing the matching
  ERFA routine); `earth::teme` adds `Rotation<Teme, Gcrs>::teme_to_gcrs`,
  `Rotation<Teme, SimpleEci>::teme_to_simple_eci` (an `R3(GMST−ERA)` z-rotation),
  and the `FrameTransform<Teme, Gcrs>` / `FrameTransform<Teme, SimpleEci>` state
  (position+velocity) transforms (ω = 0). The J2000→GCRS frame
  bias (~tens of mas, ≈ sub-metre at LEO) is neglected. Cross-validated against
  ERFA (components, 1e-11) and Orekit (authoritative TEME, ~0.8 m). ([#240](https://github.com/sksat/orts/pull/240))
- `kepler` module (moved into `arika` from `orts`): `KeplerianElements`
  (`from_state_vector` / `to_state_vector` / `period` / `energy`) and the anomaly
  conversions (`solve_kepler_equation`, `mean_to_true_anomaly`, …). Now a public
  `arika::kepler` surface; `orts::orbital::kepler` re-exports it. ([#87](https://github.com/sksat/orts/pull/87))
- `frame::Teme` marker — True Equator, Mean Equinox (the SGP4 / TLE output
  frame). ([#87](https://github.com/sksat/orts/pull/87))
- `earth::topocentric` — ground-site look angles: `TopocentricSite<F: Ecef>`
  (from a WGS-84 `Geodetic`, precomputing the local ENU basis) and `LookAngles`
  (azimuth / elevation / slant range), via `look_angles(target)`. ([#112](https://github.com/sksat/orts/pull/112))
- `frame::MeanEquinoxOfDate` marker — the mean equator and equinox of date (MOD),
  in the `Eci` category: the frame the classical analytic series are referred to
  and the equinox GMST is measured from. `earth::mean_equinox` carries the IAU
  1976 precession between it and `Gcrs`
  (`Rotation<MeanEquinoxOfDate, Gcrs>::iau1976_precession` and the reverse), so a
  consumer building a local hour angle `GMST + λ − α` can put its right ascension
  in the frame GMST belongs to. ([#359](https://github.com/sksat/orts/pull/359))
- `EopTable::clamped()` / `EopTable::into_clamped()` → `ClampedEop`, an EOP
  provider that answers out-of-range queries with its nearest endpoint. dUT1 is
  held through the continuous `UT1 − TAI`, so a leap second past the end of the
  table moves dUT1 by a second instead of stepping UT1. ([#359](https://github.com/sksat/orts/pull/359))

#### Changed
- `Epoch::from_iso8601` also accepts the ordinal / day-of-year form
  (`YYYY-DDDTHH:MM:SS`, used by CCSDS OMM), and the trailing `Z` is now optional.
  A strict relaxation — previously-accepted inputs still parse. ([#87](https://github.com/sksat/orts/pull/87))
- **BREAKING**: `EopTable` no longer implements the EOP capability traits
  (`Ut1Offset`, `PolarMotion`, `NutationCorrections`, `LengthOfDay`). Those traits
  are infallible, and a table covering a finite MJD span has no correct infallible
  answer outside it — it used to `.expect()`, turning an ordinary out-of-range
  epoch into a process abort from inside `Epoch::to_ut1` and the IAU 2006 full
  chain. Pass `table.clamped()` (borrowing) or `table.into_clamped()` (owning) to
  name the out-of-range policy, or use the `*_checked` accessors to get
  `EopLookupError::OutOfRange`. ([#359](https://github.com/sksat/orts/pull/359))
- `KeplerianElements::from_state_vector` now states its degenerate-geometry
  conventions on the type (a table of what `raan` /
  `argument_of_periapsis` / `true_anomaly` hold for circular, equatorial and
  circular-equatorial orbits), and computes every in-plane angle with one
  `atan2`-based helper measured about the orbit normal — recovering the half
  mantissa the previous `acos` + quadrant tests lost near ν = 0 and i = 0.
  Non-degenerate orbits are unchanged. ([#359](https://github.com/sksat/orts/pull/359))

#### Fixed
- `horizons::HorizonsTable` no longer takes every table for UTC and equatorial
  axes. Horizons writes the time scale, the axes and the units above the rows, and
  the parser now reads them: a `JDTDB` table, which is what Horizons gives unless
  asked otherwise, used to have everything off by TDB − UTC, which is 69 seconds
  since 2017. A table in ecliptic axes, other units than km and km/s, or with
  states corrected for light time is now an error and has to be exported again.
  Between two rows with a leap second in between, `interpolate` is no longer up to
  a second off.
- `tle::parse` takes no data line for a name. Three lines opening with a
  line 2, or with a line 1 whose line 2 is missing, read as the element set on
  the next two lines, named after the data line. A line opening with `1 ` or
  `2 ` and wider than the 24-character name line CelesTrak defines is now read
  as a data line, so these are refused (`InvalidLine1Prefix`,
  `TrailingLines`).
- `tle::parse` reads a three-line element set whose name starts with the
  digit `1`. The first line was taken for TLE line 1 whenever it started with
  `1`, so a name such as `1KUNS-PF` failed with `the element set is 2 lines but
  the input has 3`. CelesTrak's 3LE gives the name without the `0 ` prefix,
  and `orts run --norad-id` fetches the 3LE, so a run of such a satellite by
  `--norad-id` failed too. The first line is now line 1 only if it opens with
  `1 ` and the next line opens with `2 `.
  ([#563](https://github.com/sksat/orts/issues/563))
- The OMM KVN and XML parsers refuse a document holding more than one OMM,
  as the JSON parser already did. CelesTrak's group queries return one: the
  KVN runs the OMMs one after another and the XML collects them in an `<ndm>`.
  The KVN parser overwrote each keyword with the later value and the XML
  parser read each element from its first place, so `orts run --omm` on
  `GROUP=science` (46 OMMs) ran the last OMM (SMILE, i = 70.00°) from the KVN
  and the first (HST, i = 28.47°) from the XML, and a keyword the last KVN OMM
  left out kept an earlier OMM's value. The KVN parser now refuses a second
  `CCSDS_OMM_VERS` or a second keyword it reads or checks, as the new
  `KvnParseError::RepeatedKeyword`; the XML parser refuses a second `<omm>`
  (`XmlParseError::MultipleMessages`) or a second element it reads or checks
  (`XmlParseError::RepeatedElement`). `COMMENT` and the keywords the parsers
  do not read may still repeat.
  ([#564](https://github.com/sksat/orts/issues/564))
- The OMM parsers read `MEAN_ELEMENT_THEORY = SGP/SGP4` as SGP4. CelesTrak's
  KVN writes that value (measured on the ISS) for the element set its XML
  labels `SGP4` and its JSON leaves unlabelled, and the KVN was refused with
  `unsupported OMM MEAN_ELEMENT_THEORY 'SGP/SGP4' (only SGP4 is read)` —
  `orts run --omm` on it exited 1. CCSDS 502.0-B-3 uses `SGP/SGP4` to mark an
  OMM made from a TLE (its theory table lists `SGP` and `SGP4` separately), and
  distributed TLE data are all generated by SGP4, so the value is read as SGP4
  like a TLE; the sources are linked from the parser's code. It now parses to
  the same record as the XML and JSON, and `orts run` gives the same CSV rows as
  from the ISS 3LE. `SGP` alone,
  `SGP4-XP` and `SGP/SGP4-XP` are other theories and stay refused.
  ([#561](https://github.com/sksat/orts/issues/561))
- `Finals2000A::parse` (and so `EopTable::from_finals2000a` / `fetch`) reads
  the published `finals2000A.all`. The file ends with about fifty dated rows,
  padded to full width, whose EOP columns are all blank; the parser read the
  first of them as a malformed `xp_A` and failed the whole file, so `--eop
  auto` failed right after a successful download while the trimmed test
  fixture passed. Rows with every Bulletin A value blank are now skipped as
  the end of the series; a row with only some of them blank is still an
  error. Pinned by a fixture cut from the real tail.
  ([#411](https://github.com/sksat/orts/issues/411))
- `tle::parse` refuses input carrying more than the one element set it returns,
  as the new `TleParseError::TrailingLines`. It read the first record and
  dropped the rest without saying so, and no check looked past the second line:
  the checksum is a per-line mod-10, and the catalog-number check compares only
  the two lines it read — a two-satellite catalog parsed as its first satellite. Blank lines and trailing whitespace are
  dropped before counting, as they always were. ([#462](https://github.com/sksat/orts/pull/462))
- The OMM parsers require `BSTAR` in all three serializations (JSON, KVN, XML).
  A missing drag term read as `0.0`, so an element set with the field absent
  propagated as a satellite with no drag at all and reported success. Every
  other element was already required; a `BSTAR` of `0.0` written out explicitly
  is still accepted, since a high orbit legitimately has one. The parsers refuse
  any `MEAN_ELEMENT_THEORY` other than SGP4, so this is the drag term SGP4
  itself reads. ([#462](https://github.com/sksat/orts/pull/462))
- `EopTable::new` checks the order its doc requires. It documented sorted
  entries and returned `Result`, but only rejected an empty table, so entries at
  MJD 60000, 60002, 60001 built a table whose `mjd_range` read
  `(60000, 60001)` — a query at 60001.5 came back `OutOfRange` while 60002 sat
  in the table, and the lookup's `partition_point` bisected data it could not
  assume was ordered. Reported as the new
  `EopLookupError::NonMonotonicMjd`, which names the condition the
  finals2000A parser already reported as `EopParseError::NonMonotonicMjd`. Two
  entries at one MJD are refused too, since they leave the interpolation no
  interval. ([#463](https://github.com/sksat/orts/pull/463))
- The optional finals2000A columns (LOD, dX, dY, and the Bulletin B block) tell
  a blank column apart from a corrupt one. Both used to read as absent, and an
  absent correction is answered with `0.0` — so a row holding `0.3O0` became
  "IERS published no correction here" with nothing said, while the required
  columns had always been an error. A blank column is still absent: IERS leaves
  the prediction tail's correction columns empty, and that is data. ([#463](https://github.com/sksat/orts/pull/463))
- `EopTable::from_finals2000a` reports what the table refused instead of
  folding it into `EopParseError::Empty`, and `Finals2000A::parse` refuses a
  non-finite MJD naming the line it is on. `NaN` parses as a number and compares
  as neither greater nor smaller, so the parser's `mjd <= previous` test could
  not see it: a file of 61 rows with one `NaN` MJD came back as
  `Empty` — "the file contained no valid entries" — while it held 61. ([#463](https://github.com/sksat/orts/pull/463))
- A finals2000A line that stops inside a fixed-width column has no value
  there. The slice was clamped to the line, so the prefix read as a shorter
  number: the fixture's LOD column holds `  0.1623`, and a row cut off after
  its fourth character parsed `  0.16` — 0.16 s where the row says 0.1623 s. ([#463](https://github.com/sksat/orts/pull/463))
- `EopTable::new` requires every MJD to be finite, not only increasing.
  Increasing order alone let `-inf` through ahead of a finite MJD: the table
  reported the range `(-inf, 60000)` and answered a query inside it with
  `Ok(NaN)` rather than an error. A lone `NaN` entry had no pair to compare
  against at all. Reported as `EopLookupError::NonFiniteMjd`. ([#463](https://github.com/sksat/orts/pull/463))
- Every finals2000A column refuses `NaN`, `inf` and `-inf`. `f64::from_str`
  accepts all three and IERS publishes none of them, so the spelling went into
  a lookup answer: `lod_A = NaN` came back as `Ok(NaN)`, and a Bulletin B `NaN`
  won over a good Bulletin A reading, since the B column is preferred when
  present. A required column reached the answer the same way once the Bulletin B
  block was absent. ([#463](https://github.com/sksat/orts/pull/463))
- **BREAKING**: `EopParseError` and `EopLookupError` are `#[non_exhaustive]`, so
  an exhaustive `match` on either needs a wildcard arm. Both gained a variant
  here and the EOP work still open will add more. ([#463](https://github.com/sksat/orts/pull/463))
- `earth::OMEGA` is the WGS-84 nominal mean angular velocity `7.292115e-5`
  rad/s, and the new `earth::ERA_RATE` is the rate the Earth Rotation Angle
  advances at, `2π × 1.00273781191135448 / 86400`. **`OMEGA` changes value**:
  it held `7.2921159e-5`, which is neither the IERS 2010 figure its doc cited
  nor the rate the IAU 2006 chain rotates at, but the rotation rate relative to
  the precessing equinox. `EarthFixedTransform` transports velocities with
  `ERA_RATE` now, since that is the derivative of the `R` step it differentiates
  — measured, the value `OMEGA` used to hold and `ERA_RATE` disagree by
  `7.53e-12` rad/s, which is 0.0482 mm/s at the 6403 km cross-axis radius of the
  state-transform snapshots. The corrected `OMEGA` and `ERA_RATE` differ by
  `1.47e-12` rad/s. Both constants
  describe the Earth-spin term alone: the full derivative of `W·R·Q` also
  carries `Q̇`/`Ẇ` and a LOD correction, which this transform has never
  included. `OMEGA` stays as the geodetic constant beside `MU` and `R`. ([#480](https://github.com/sksat/orts/pull/480))
- The note on `era_formula` said arika's coefficient differed from the
  canonical SOFA `1.00273781191135448` by about 1 ULP and that the canonical
  value would be adopted later. Both spellings round to the same f64
  (`0x3ff00b36cdc9f32b`), so there was nothing to adopt. ([#480](https://github.com/sksat/orts/pull/480))
- `KeplerianElements::from_state_vector` lost the periapsis direction of an
  eccentric equatorial orbit: it zeroed both the RAAN and the argument of
  periapsis while still measuring the true anomaly from the eccentricity vector,
  so the in-plane periapsis longitude was stored nowhere. a = 10,000 km, e = 0.2,
  i = 0, ϖ = π/2 came back rotated 90°, an 11,313.7 km round-trip position error.
  The equatorial branch now stores the true longitude of periapsis ϖ = Ω + ω
  (negated for retrograde, matching `to_state_vector` at i = π). ([#359](https://github.com/sksat/orts/pull/359))
- The Meeus Sun and Moon ephemerides returned mean-equinox-of-date vectors typed
  `Vec3<Gcrs>`. Their mean longitudes advance at the tropical rate and their
  ecliptic → equatorial rotation uses the mean obliquity of date, so the result
  carried the whole precession accumulated since J2000: 0.335° in 2024, growing
  ~1.4°/century — ~2,250 km transverse on the Moon vector, an order of magnitude
  above the series' own ~1′ accuracy. They now rotate back to J2000 with the IAU
  1976 precession (nutation, ≤ 17″, and the J2000→GCRS frame bias, ~20 mas, stay
  out). This moves Sun/Moon-dependent results — SRP, third-body, eclipse, sun
  sensors — by that angle. The 0.35° figure previously documented as Meeus model
  accuracy was this rotation, not model error. ([#359](https://github.com/sksat/orts/pull/359))
- `sun::sun_direction_from_body`'s planet branch rotated the Standish
  heliocentric elements — referred to the J2000 mean ecliptic — into equatorial
  coordinates with the obliquity *of date*, leaving 11″ of frame error in 2024 and
  35″ by 2075. It now uses the fixed J2000 obliquity. ([#359](https://github.com/sksat/orts/pull/359))
- `EopTable::dut1_checked` interpolated dUT1 straight through a leap second,
  smearing half of the 1 s step over the preceding day: the IERS rows bracketing
  2017-01-01 (−0.5928 s / +0.4068 s) gave −0.093 s at the midpoint instead of
  ≈ −0.593 s, a 0.5 s UT1 error — 3.7e-5 rad of ERA, ~230 m at the equator. It now
  interpolates the continuous `UT1 − TAI = dUT1 − (TAI − UTC)` and adds the query
  instant's own `TAI − UTC` back. ([#359](https://github.com/sksat/orts/pull/359))

### `utsuroi` (Rust, crates.io)

#### Added
- `AdaptiveStepper::sample_every` and `AdaptiveStepper853::sample_every` offer
  the callback and the event check the states inside each step, at every multiple
  of an interval, from the solver's interpolant (4th order for DP45, 7th for
  DOP853). The steps stay the same. DP45 needs no extra derivative evaluation;
  DOP853 needs three more for a step that holds a sample. ([#677](https://github.com/sksat/orts/pull/677))
- `RootEvent::leaves_zero_towards` asks an event which way its value is about
  to leave zero, where the step's own start value is zero. Such a step's two
  ends are the same pair a value falling straight from zero gives, so they
  cannot say whether anything turned around: `g(t) = t (0.5 - t)` over `[0, 1]`
  leaves zero upwards, changes sign at `0.5` and ends at `-0.5`, while
  `g(t) = -0.5 t` leaves it downwards for the same pair of ends. Only
  `Crossing::Reversal` reads the answer, and the sign it gives stands in for
  the start's, which makes the later crossing a reversal. The answer is read
  before the guard that keeps a value moving along a boundary from reporting
  its root again, since an event that gives a direction is saying the value
  leaves that zero. A reaction wheel
  whose realized torque is zero answers with its command, since the torque's
  own rate there is `τ_cmd / T`. `None`, the default, keeps the previous
  reading: a step starting at that zero reports nothing.
- **Breaking:** `Crossing::Reversal`, for an event that stands for a quantity
  turning around
  rather than a margin running out. `Crossing` is public and exhaustive, so a
  downstream `match` over its variants has to handle the new one. Either
  direction counts, and a value that
  was already zero and left it does not. A walk's first state can be exactly
  that — a reaction wheel whose realized torque is zero with a command to
  follow — and `Crossing::Either` reported a root there, splitting a step where
  the quantity was monotone: measured at 0.78 ms into a run with a 100 ms step,
  which then reported its samples at 100.78 ms and 200 ms rather than on the
  step grid. Arriving at zero still counts, so a step whose end lands on the
  turn is not passed over.
- `IntegrationError::RootStillCrossed` reports a `RootEvent` whose value is
  still on its crossed side after the caller was given every chance to move the
  state off it. The search reads a crossing from a change of sign, and a value
  that already starts on the crossed side has none left to give, so a walk
  cannot go on from there. The alternative was to walk on with it, which
  propagates a state past a constraint for the rest of the span.
- `RootEvent`, for a boundary the state decides rather than the clock. A burn
  window's edges are known times, so a `Segments` walk cuts the span at them; a
  reaction wheel saturating or a tank running dry has no known time, and the
  crossing has to be found inside the step that makes it. An event is the zero
  of a signed function and says which direction counts, whether reaching it ends
  the walk, and how it orders against events that cross with it. `RootSet` pairs
  the events with the state each carries between steps, and `advance_to_roots` —
  on `FixedStepper`, `AdaptiveStepper` and `AdaptiveStepper853` alike — stops at
  the boundary with the state and the time it belongs to.

  Detection reads the raw candidate, before `OdeState::project`: a projection
  pulls the state back onto its constraint surface and can erase the sign change
  that shows the crossing. Localization is a binary search re-stepping from the
  step's own start, so each state it reads passed the solver's error control. Neither
  the states it tries nor the one a root stops at reaches the callback: a
  boundary state is not final until the caller has updated the mode it crossed
  into, so the caller reads that state from the stepper and records it when it is
  done.

  `event_check` is the one `advance_to` takes, asked in the same two places —
  the state the walk starts from, and each ordinary step it commits — so a walk
  can stop both where the state decides and where its caller does. A boundary is
  neither of those places.

  A set pairs `&[&dyn RootEvent<Y>]` with a `&mut [RootSlot]` the caller owns, so
  how many events it holds is whatever the caller's configuration builds and the
  crate still allocates nothing. Each event switches off and on with
  `deactivate` / `activate`, for a one-sided constraint whose release has nothing
  to say while the constraint is not held; switching one on re-arms its guard,
  and switching on one that is already on leaves it alone.

  Two things the caller owes, both in DESIGN.md: a step may hold at most one
  change of sign of each event's value, and the discrete mode has to stay frozen
  for the whole search. Re-stepping RK4 across a mode switch returns a width of
  `6r/5` for a remaining distance `r`, reporting the arrival `0.2 r` late —
  measured across eight step sizes, and pinned by a test.
  ([#508](https://github.com/sksat/orts/pull/508), [#509](https://github.com/sksat/orts/pull/509), [#510](https://github.com/sksat/orts/pull/510))
- `Integrator::stepper`, returning a `FixedStepper` that holds its state and the
  time it belongs to and is driven towards one target time after another —
  `stepper` / `from_checked_state` / `advance_to`, the three calls the adaptive
  solvers already offered. A propagation loop that decides where to stop as it
  goes now writes one shape whichever solver it was configured with, and
  `integrate`, `try_integrate` and `integrate_with_events` are this stepper
  driven to `t_end` in a single call. ([#458](https://github.com/sksat/orts/pull/458))
- `Segments`, the segments a span splits into at the switches a system reports.
  Each item carries the bound system, the interval, and whether an earlier
  segment came before it; `Segments::new` rejects a span no loop can walk, which
  a loop testing `t < t_end` before stepping cannot leave to the solver. ([#458](https://github.com/sksat/orts/pull/458))
- `AdaptiveStepper::from_checked_state` and
  `AdaptiveStepper853::from_checked_state`.
  `advance_to` asks the event predicate about the state it starts from, since a
  level-triggered event can already hold there; a stepper built for a segment
  that continues where the previous one ended does not need to, and asking
  again calls the predicate twice for one `(t, state)`.
  ([#453](https://github.com/sksat/orts/pull/453))
- `SegmentContext`, `SegmentSystem` and `DynamicalSystem::derivatives_in_segment`
  (default forwards to `derivatives`) — evaluating the right-hand side for the
  interval between two known discontinuities. Ending a step at a switch is not
  enough on its own: the solver's last stage lands on the step's end, and a term
  that is on over `[a, b)` reads off there, which costs RK4 the 1/6 its fourth
  stage weighs. Wrapping a system in `SegmentSystem` binds one segment and
  leaves every stage loop in the crate unchanged; building the wrapper per
  segment also keeps DP45 from opening the step after a switch with the `k7` it
  cached on the other side of it; DOP853 leaves its `k1` empty after an accepted
  step, so what a fresh stepper drops there is the adapted step size. ([#453](https://github.com/sksat/orts/pull/453))
- `IntegrationError` now implements `core::error::Error` (by hand, no
  `thiserror`, works under `no_std`), so it participates in `?` chains and
  `Box<dyn Error>`. ([#147](https://github.com/sksat/orts/pull/147))
- Tests: contract tests for all eight integrate loops — a plain and an
  event-checking one each for the `Integrator` default, Verlet and Yoshida,
  plus the two adaptive steppers. Each checks that the loop reports states, at
  increasing times, reports the state it just computed rather than the one
  before it, returns that same state, lands the last one on `t_end`, and
  matches the analytic solution of a system whose derivative depends on `t`;
  the six fixed-step loops also have to walk in steps of `dt` and shorten only
  the last one. Measured: replacing five of the loops with "return the initial
  state and report nothing" left 147 of 167 tests passing, and reporting each
  state one step late was caught by nothing at all. A one-period
  harmonic-oscillator test cannot see either, because after one period the
  answer is the initial state, and the shared systems in `test_systems` all
  ignore their time argument. ([#408](https://github.com/sksat/orts/pull/408))
- Tests: the conserved-quantity tests now require a trajectory that moved.
  Energy drift and the Lotka-Volterra invariant are both perfectly conserved
  by a state that never changes, and the symplectic tests compared the drift
  of the second half of a long integration against the first, which reads as
  bounded when all the energy is lost at once. Measured: zeroing every
  accepted state passed six tests, and freezing `Rk4::step` passed the two
  RK4 conservation tests. The symplectic tests now cap the drift relative to
  the initial energy, the two RK4 tests require the state to travel, and the
  Lotka-Volterra one keeps both populations positive, since its invariant
  reads `ln x` and `ln y`. `tight_tolerance_dop853_fewer_evaluations` also
  requires both integrations to complete at `t_end` with the right answer
  before comparing what they cost. ([#409](https://github.com/sksat/orts/pull/409))

#### Changed
- **The step control of `Dop853` uses the error norm of Hairer's `dop853.f`,
  so the same tolerance gives fewer, wider steps and a larger error.** It used
  the 5th-order embedded difference alone, which overestimates the error of the
  8th-order solution, and took more steps than the tolerance asked for. It now
  combines the 5th- and 3rd-order differences. One period of a harmonic
  oscillator at a tolerance of 1e-12 takes 32 steps where it took 92, and ends
  1.3e-12 from the exact solution. One orbit in an `orts-cli` test ends
  1.5e-6 km from the reference where it ended 2.8e-9 km. To keep the accuracy
  you had, lower `atol` and `rtol`. This applies to `orts` runs with
  `--integrator dop853`, or `type = "dop853"` under `[integrator]`, as well; the
  default, `dp45`, is unchanged.
  An `OdeState` whose `error_norm` takes the maximum over parts of the state
  should also implement the new `OdeState::error_norm_composite`, applying the
  norm to each part before the maximum; for a plain RMS the default is
  exact. ([#673](https://github.com/sksat/orts/pull/673))
- `Integrator` requires `step_unprojected` and provides `step`, which projects
  what it returns. A root-event search reads the raw candidate, and every
  implementation already built one before projecting it. **Breaking** for an
  `Integrator` outside this workspace: rename `step` to `step_unprojected` and
  drop its `project` call. ([#508](https://github.com/sksat/orts/pull/508))
- One `AdvanceOutcome` for every stepper. `AdvanceOutcome853` was a second copy
  of the same two variants, so a caller choosing its solver at run time had to
  write the same two arms twice. **`AdvanceOutcome853` is gone**; DOP853's
  `advance_to` returns `AdvanceOutcome`. ([#458](https://github.com/sksat/orts/pull/458))
- Every fixed-step integration — `Integrator`, `StormerVerlet` and the Yoshida
  family — walks its grid from the span's start rather than by adding `dt` to a
  running clock, and assigns the span's end on the last step. Accumulating
  drifted, and the drift grew with the walk: nine steps of `0.1` from zero reach
  `0.8999999999999999`, leaving a remainder of `0.10000000000000009` — a hair
  over `dt` — so `[0, 1]` took eleven steps rather than ten, the last an ulp
  wide. **Step times change**, by an ulp early in a walk and by more further in
  (a thousand steps of `0.1` differ from the anchored `100.0` by several), and a
  span whose accumulated remainder overshot `dt` takes one step fewer.
- A fixed-step integration refuses a `dt` narrower than the spacing of f64 at a
  step's start, as the new `IntegrationError::StepBelowSpacing`. The old loops
  failed only where the clock did not move at all (`t + dt == t`); between half
  a spacing and one, they moved it further than asked — at `t = 1e15` a `dt` of
  `0.1` advanced the clock by `0.125` while the solver integrated `0.1`, so the
  state returned belonged to a time already passed. **Such a span now stops
  with an error at the step it happens on**, having walked the part of the span
  the grid could carry. ([#458](https://github.com/sksat/orts/pull/458))
- A fixed-step integration refuses a step whose width does not carry the clock
  to the time it was to land on, as the new
  `IntegrationError::LandingUnreachable`. The last step of a span is assigned
  the span's end rather than reaching it by arithmetic, so its width has to
  resolve both its start and its end; where `|t|` is large enough relative to
  the resolution the end needs, one f64 cannot. From `-1e16` the distance to
  `1.0` rounds to `1e16`, and `-1e16 + 1e16` is `0.0`, so the old loops handed
  the solver a step that ended at zero and then reported the state as belonging
  to `1.0`. Measured across 408 spans, the refusal reaches only spans that cross
  zero from `1e14` or further away in a single step. ([#458](https://github.com/sksat/orts/pull/458))

#### Fixed
- `RootSet::scan_step` reads every width its bisection tries, and searches
  again from the step's start where one of them brackets an event the step's own
  two ends did not. A value that runs out and comes back inside one step has the
  same sign at both ends, so the search passed over it; where a width tried ends
  between its two zeros, that one shows it, and the earliest crossing in the
  step is what gets reported. Reading only the width the search settles on would
  miss it: the search stops on the far side of a crossing, so a second zero
  inside that bracket puts the value back on the side it started from — with
  `t_tolerance = 1e-3`, the zero of `0.4 - t` is located at `0.400390625`, where
  `(t - 0.2)(t - 0.4001)` is positive again. Candidates accumulate
  over the passes of one search rather than being replaced: over `[0, 1]` with
  `a = 0.8 - t`, `b = (t - 0.2)(t - 0.9)` and `c = (t - 0.1)(t - 0.3)`, locating
  `b` at 0.2 leaves `a` no longer crossing, so a pass that stopped once the
  number of candidates stopped growing would commit 0.2 and lose `c`'s crossing
  at 0.1. Each pass gets the whole `max_iterations` budget, and a located end
  that brackets nothing new costs no further re-stepping. What the caller owes
  is unchanged where nothing falls between the two zeros: one change of sign per
  event per step.
- Every integrate loop asks its event predicate about the state it was given,
  before taking a step — the five in `utsuroi` and the fixed-step ones
  `IndependentGroup` and `CoupledGroup` run themselves. A level-triggered event — "below the surface", "past
  this altitude" — can already hold at `t0`, and the loops stepped first, so
  they reported it one step late at a state the predicate itself calls
  invalid. `orts run --sat altitude=50 --duration 100` (Earth's atmosphere
  boundary is the 100 km Kármán line) reported "atmospheric entry at 50.0 km"
  at t = 10 s and recorded a sample there, 78 km of arc past the entry it was
  reporting; it now terminates at t = 0 with the state it started from.
  ([#419](https://github.com/sksat/orts/pull/419))
- `Integrator::try_integrate` stops with `IntegrationError::NonFiniteState` at
  the first step whose result is not finite, the check
  `integrate_with_events` already made. It ran the whole span on a `NaN` state
  and returned `Ok`, so `orts serve`'s controlled loop read sensors off that
  state, handed it to a plugin controller, and reported
  success. ([#335](https://github.com/sksat/orts/pull/335))

### `tobari` (Rust, crates.io)

#### Added
- `gravity::SphericalHarmonicCoefficients`: static ICGEM `.gfc` parser (fully
  normalized `gfc` records; `gfct`/`trnd`/`dot`/`asin`/`acos` time-variable
  records and `unnormalized` files are rejected with an explicit error;
  `errors` column count, `m ≤ n`, duplicates, non-finite values, `C00 = 1`,
  zero degree-1 and completeness are validated; `norm` is required, a header
  key declared twice is an error, and `max_degree` is capped at
  `gravity::MAX_DEGREE` = 2190). `from_icgem(text, max_degree)`,
  `from_icgem_reader(BufRead, max_degree)` and `from_icgem_file(path,
  max_degree)` take an optional degree cap and stop reading once that
  triangle is complete, so a 70×70 request on the degree-2190 EGM2008 file
  allocates the 70×70 set only; asking for more than the file has is
  `IcgemParseError::DegreeUnavailable`. Accessors `gm()`,
  `radius()`, `tide_system()` (recorded, not converted), `coefficient(n, m)`;
  and `gravity::SphericalHarmonicField`, a Holmes–Featherstone
  evaluator of the non-central potential and acceleration in the body frame
  (km units) over a `degree × order` window of one shared (`Arc`) coefficient
  set — `new(coefficients, degree, order)` / `full` / `truncated` return
  `TruncationError` for a window the set cannot provide instead of clamping.
  Same structure as Orekit's `HolmesFeatherstoneAttractionModel` but regular
  at the exact pole. Agrees with
  Orekit pointwise to 1e-13·GM/r² up to 70×70
  (`tests/oracle_geopotential.rs`, fixtures from
  `tools/generate_orekit_geopotential_fixtures.py`).
  ([#411](https://github.com/sksat/orts/issues/411))
- NRLMSISE-00 below 72.5 km: the mesosphere, stratosphere and troposphere
  temperature splines and the linear transition to full mixing, so the model
  covers the surface to ~1000 km instead of silently reporting the 72.5 km
  profile for everything below it (sea level was 1.9e4x too thin). Max density
  error against pymsis over 792 new fixture points: 0.0003%. Below 72.5 km only
  the fully mixed species (N₂, O₂, Ar, He) and total mass density are reported;
  O, H, N and anomalous O are zero, as in the reference implementation.
  At exactly 32.5 km — the altitude where the stratosphere spline meets the
  troposphere spline — the nodes of the lower spline are populated even though
  its contribution vanishes there, so the result is a value rather than NaN.
  ([#361](https://github.com/sksat/orts/pull/361))
- `nrlmsise00::ApMode` and `Nrlmsise00::with_ap_mode` select which geomagnetic
  input drives the model: `Daily` (the reference default, `ap_daily`) or
  `ThreeHourly` (`ap_array`, resolving sub-daily storms). The 3-hourly
  formulation was previously unreachable, so `ap_array` was dead input.
  ([#361](https://github.com/sksat/orts/pull/361))

#### Fixed
- NRLMSISE-00 anomalous oxygen below 550 km. `gts7` dropped the factor
  exp{-(zsht/zsho)[exp(-(z - zmho)/zsht) - 1]} below zmho = 550 km, while
  NRL's Fortran, the NRLMSISE-00 C package and Orekit apply it at every
  altitude. Anomalous oxygen was 6.5 times the reference at 400 km, 1.3 times
  at 500 km and 2490 times at 300 km. The max total mass density error drops
  from 0.58% to 0.0013% against pymsis over the 1152-point grid, and from
  0.31% to 0.0068% against Orekit over 216 points. `species_densities` now
  checks anomalous oxygen.
  ([#640](https://github.com/sksat/orts/pull/640))
- The NRLMSISE-00 fixture covers the 72.5 km split. The lower band stopped at
  72.4 km and the thermosphere grid starts at 100 km, so the altitude where the
  two formulations meet — and the 72.5-100 km stretch above it, where the
  temperature splines are anchored on a `gts7` evaluation at 72.5 km — had no
  reference values to compare against. 432 pymsis points from 72.5 to 99.9 km
  are now checked for density, temperature and all seven reported species; max
  density error 0.0020%, max temperature error 0.0005%. Shifting the split by one
  step fails the species check.
  ([#361](https://github.com/sksat/orts/pull/361))
- NRLMSISE-00 seasonal terms used a 2π/365.25 angular rate instead of the
  coefficient set's own fitted DR = 1.72142e-2 = 2π/365, shifting the seasonal
  phase by a quarter day at doy 365. Mean density error against pymsis over the
  1152-point thermosphere grid drops from 0.0886% to 0.0155%, and max
  temperature error from 0.0354% to 0.0005%.
  ([#361](https://github.com/sksat/orts/pull/361))
- `HarrisPriester` applied its public `u32` exponent through `powi(n as i32)`,
  which wraps negative for `n >= 2^31`: `n = 2^31` returned `+Inf` at the
  anti-bulge and `n = u32::MAX` about 1280x `rho_min`. The density now stays
  within `[rho_min, rho_max]` for every `u32`.
  ([#360](https://github.com/sksat/orts/pull/360))
- `CssiSpaceWeather` resolved the 3-hour Ap history and the previous day's F10.7
  by position in the record array, so a missing day shifted both in time — "3
  hours ago" became 27 hours ago across a one-day gap. Both are now looked up by
  calendar date, with the queried day's daily average as the fallback for a day
  the dataset does not cover. This repository's own CSSI test fixture has three
  such gaps. ([#360](https://github.com/sksat/orts/pull/360))

#### Changed
- `CssiData::truncate_after` returns `Result<CssiData, CssiParseError>`: a cutoff
  before the whole dataset used to yield an empty `CssiData` that
  `CssiSpaceWeather::new` accepted and every subsequent query panicked on. All
  `CssiData` construction now goes through `from_records`, which rejects an empty
  input and collapses duplicate days.
  ([#360](https://github.com/sksat/orts/pull/360))
- Renamed the CSSI space-weather download feature `fetch` to `fetch-cssi`,
  matching the `fetch-<source>` convention (`fetch-igrf`, and `arika`'s
  `fetch-horizons`). `fetch` is retained as an umbrella feature that enables
  every `fetch-*` source, so `features = ["fetch"]` keeps building (and now
  also pulls in `fetch-igrf`). ([#150](https://github.com/sksat/orts/pull/150))

### `tobari-wasm` (Rust)

#### Fixed
- `atmosphere_latlon_map`, `atmosphere_latlon_map_sw`, `atmosphere_volume`,
  `atmosphere_volume_sw`, `magnetic_field_latlon_map` and
  `magnetic_field_volume` multiplied their grid dimensions in `u32` before
  widening, so a large grid wrapped the allocation while the loop still walked
  every point. A zero dimension returned only the two-element volume header
  instead of the documented `n_alt × n_lat × n_lon + 2`. Every grid entry point
  now computes its total in `usize`, rejects a zero dimension, and throws a JS
  exception past `MAX_GRID_POINTS` (2^24) rather than attempting the allocation.
  ([#360](https://github.com/sksat/orts/pull/360))
- `magnetic_field_lines` accepted a `step_km` of zero or a non-finite one, which
  left the trace running its full `max_steps` — up to 2^32 iterations per seed —
  and it had no bound on `n_seeds x max_steps`. It now rejects such a `step_km`,
  caps the total against `MAX_FIELD_LINE_POINTS`, and appends the reversed
  backward leg once instead of inserting each of its points at the front, which
  was quadratic in the leg's length.
  ([#360](https://github.com/sksat/orts/pull/360))

### `viewer`

#### Added
- The attitude view draws atmospheric drag and solar radiation pressure on the
  spacecraft: turn on `Drag` or `SRP` under `Display`. An arrow outside the
  spacecraft shows the whole force, and one more at each panel the force on it, at
  the point it acts at. It works while the viewer follows `orts serve` and for a file
  from `orts run`, which has the force on each panel when the run was given
  `record_panel_forces = true`; the readout says so where it is not there. The arrows'
  lengths are proportional to the force, and the readout gives its value and what a
  full arrow stands for. `Panels` draws the panels the simulation uses, over a 3D
  model or in place of the marker, which shows whether they agree with the model.
  In the library, `AttitudeViewer` and `AttitudeScene` take `forces`, and
  `AttitudeBodyState` the `surface`, `forces` and `forceScale` to draw.
- `SatelliteState` and `AttitudeBodyState` take a `model`, which draws that
  spacecraft with your own glTF / GLB file. Until now only the app could, through
  its `satModel` URL parameter.
- Moving parts of a spacecraft's 3D model, such as a deploying solar array
  paddle, are drawn from the animation clips in its glTF file. In the app,
  `satModelClip=Deploy,600,30` in the URL plays the clip `Deploy` over the 30 s
  from t = 600 s, and seeking shows the model as it is at that time. In the
  library, `modelClipProgress` says how far through each clip a spacecraft is.
- The joints of `[[satellites.mechanisms]]` move the spacecraft's 3D model:
  `satModelJoint=Deploy,sap_hinge,0,90` in the URL has the clip `Deploy` follow the
  joint `sap_hinge` from 0 to 90 deg, so a solar array paddle opens when the flight
  software releases it and is drawn where it stops. The angle of each joint and the
  mechanisms that failed are listed, too, for the spacecraft in view. This works with
  `orts serve`, with a CSV or an `.rrd` of `orts run`, and with `orts replay`. The
  library has `jointClipProgress` for the same.
- The viewer can open on the Moon, Mars or the Sun as well as the Earth, with
  `?body=moon` in the URL or the Body choice in the frame panel. The Earth used
  to be drawn until a simulation or a file was loaded. The simulation config
  dialog has the same choice, for an orbit given by altitude and inclination
  about any of the four; the presets and TLEs stay Earth-only.
- The orbit view offers its Body-Fixed frame for the Earth only, as the attitude
  view does. About another body it turned the scene at the Earth's rate.
- What each satellite is drawn with can be chosen in the Display panel, under
  3D models: a built-in model, its marker, or the automatic choice.
  `satModel=hubble` sets a built-in model from the URL. In the library, `model`
  takes a built-in model's name or `"marker"`.
- 13 more spacecraft have a built-in 3D model, loaded from NASA when drawn:
  Hubble, Aqua, GPM, ICESat-2, Chandra, James Webb, Dawn, Juno, New Horizons,
  OSIRIS-REx, Europa Clipper, MRO and MAVEN. A satellite named after one, as `HST`
  is in its element set, gets the model on its own.
- The maker of a built-in 3D model is named on screen while the model is drawn.
  `OrbitScene` and `AttitudeScene`, which draw only inside your canvas, report it
  to `onModelCreditsChange`.
- The URL can set how the orbit view starts, for a display nobody clicks:
  - `center=satellite:<id>` centres it on a satellite, or on a recorded body such
    as `satellite:/world/celestial_body/moon`. `frame=eci` or `frame=lvlh` picks
    the axes. A centre and axes chosen in the viewer are written back to the URL.
  - `cameraFrom=sun` places the camera on the Sun side, and
    `cameraFrom=dir:<x>,<y>,<z>` along a direction. `OrbitScene` and
    `OrbitViewer` take the same as a `cameraFrom` prop.
  - `satModel=<url>` with `satModelNativeSpan` draws satellites with your own
    glTF / GLB model.

  ([#637](https://github.com/sksat/orts/pull/637))
- A file of 1,000,000 points or more is flagged under the file info: the
  viewer keeps every point of a file, about 0.5 KB each in the page's heap
  (measured in Chromium). ([#608](https://github.com/sksat/orts/pull/608))
- The simulation config dialog has a Speed choice: the server's default
  (named once the server's idle status says what it is), realtime, or
  accelerated. The dt and output interval follow it until the user types
  one: 0.1 s / 0.1 s for realtime, which sends a state per output interval of
  wall time, and the 1 s / 10 s they had for accelerated. A default next to a
  typed value is fitted around it, so the output interval stays at least dt
  as the server requires. The output interval
  now accepts values below 1 s. The playback bar's mode label names the server's pace while
  Live (`Live · realtime`), and its speed menu is labelled Replay and disabled
  while Live, where it never applied: it sets how fast Play steps through the
  history already received, not how fast the server simulates.
- The frame a recording was propagated in is read (`# frame` in CSV,
  `meta/sim/frame` in `.rrd`), and a recording in any frame but `simple-eci`
  is refused with a message instead of being drawn: the viewer applies the
  SimpleEci (ERA-only) Earth rotation to every state, so a `gcrs` recording
  would get wrong Earth-fixed positions and ground tracks silently. A
  recording without a frame predates the field and is `simple-eci`.
  ([#411](https://github.com/sksat/orts/issues/411))
- A torque chart per disturbance model, with the three body-frame components
  overlaid. What a disturbance torque gets wrong is its direction — a spacecraft
  turned the wrong way reads the same as one turned the right way in a
  magnitude — so the chart plots x, y and z as separate series rather than a
  norm. One chart appears per model the run carries (`gravity_gradient`,
  `panel_srp`, `panel_drag`), and in a fleet each satellite's three axes are
  labelled with its name, so a single satellite is read by isolating its series
  in the legend. A model the run does not carry leaves its columns empty rather
  than zero, which the chart draws as a gap instead of a measured torque of
  nothing.
  ([#471](https://github.com/sksat/orts/pull/471))
- Embeddable viewer library at a new `./lib` entry (`viewer/src/lib`), so the
  orbit viewer can be dropped into any React + `@react-three/fiber` app, not only
  the bundled SPA. Layered API:
  - `OrbitViewer` — batteries-included: renders its own sized `<div>` +
    `<Canvas>`; drive it with a `centralBody` and a `SatelliteState[]`.
  - `OrbitScene` — the scene graph to mount inside your own `<Canvas>`
    (bring-your-own Canvas), initialised with the exported `SCENE_UP`.
  - The viewer's own app is now built on the public `OrbitScene` API
    (dogfooded), so the library and the app cannot drift apart.
  ([#89](https://github.com/sksat/orts/pull/89), [#175](https://github.com/sksat/orts/pull/175), [#176](https://github.com/sksat/orts/pull/176))
- Distribution as a shadcn registry (`registry.json`, item `orbit-viewer`): the
  component and its primitives can be vendored into a consumer app via
  `shadcn add`. Ships a standalone consumer example (`viewer/examples/orbit-viewer/`)
  that installs and renders the registry item. ([#168](https://github.com/sksat/orts/pull/168), [#169](https://github.com/sksat/orts/pull/169))
- Extensible central bodies: custom definitions via the `bodies` prop
  (`BodyDefinitions`) merged over the built-in `DEFAULT_BODIES`
  (Earth / Moon / Sun / Mars). Exports `BodyDefinition` / `BodyDefinitions` /
  `BodyTexture` / `DEFAULT_BODIES`. ([#164](https://github.com/sksat/orts/pull/164))
- Injectable arika WASM: `initArika({ wasmUrl? })` / `isArikaReady()` are
  exported so an embedder can preload the module or point at an external `.wasm`
  URL. The arika WASM was extracted into its own workspace package (`arika-wasm`),
  imported by name (required for registry distribution). ([#159](https://github.com/sksat/orts/pull/159), [#167](https://github.com/sksat/orts/pull/167))
- Public `TrailBuffer` streaming primitive (`TrailBuffer` + `TrailBufferLike`): a
  caller can own a bounded trail buffer and mutate it outside React
  (`SatelliteState.trailBuffer`); the scene reads it each frame so streamed points
  reach the GPU without a React re-render. Exports `toTrailBuffer` /
  `trailPointToOrbitPoint` and the `OrbitPoint` / `TrailPoint` types. ([#176](https://github.com/sksat/orts/pull/176))
- Per-satellite display props on `SatelliteState`: `color`, `name`,
  `markerShape`, `trailDisplay` (`visibleCount` / `drawStart`, for playback
  scrubbing), and a per-satellite `time` so a frozen/scrubbed satellite keeps its
  marker aligned with its own body-fixed trail. ([#89](https://github.com/sksat/orts/pull/89), [#176](https://github.com/sksat/orts/pull/176))
- Satellites render from their current position, not only from trails — a
  position-only satellite still shows a marker. ([#89](https://github.com/sksat/orts/pull/89))
- Selectable marker shapes (`MarkerShape`: `"sphere"` | `"axes-cube"`), including
  a non-sphere XYZ orientation cube that shows attitude without a hosted 3D
  model; resolvable per-satellite or scene-wide, and declarable by the simulation
  over the wire (viewer-overridable). ([#158](https://github.com/sksat/orts/pull/158))
- Satellite-centred frames now honour the requested orientation: star-fixed
  `inertial` (axes don't co-rotate) or `localOrbital` (LVLH). Previously a
  satellite-centred view always collapsed to LVLH. ([#111](https://github.com/sksat/orts/pull/111), [#90](https://github.com/sksat/orts/issues/90))

#### Changed
- A satellite gets the ISS model on its own only when its whole name is `ISS`,
  with or without something in parentheses as in `ISS (ZARYA)`. Before, every name
  containing those letters did, `ISS DEB` and `MISSION` among them.
- A file that has finished loading pauses at its end and is replayed: the
  playback bar shows Replay with no `Go to live`, playback that reaches the end
  pauses there, and the chart is drawn from DuckDB. ([#608](https://github.com/sksat/orts/pull/608))
- The orbit and attitude views fill the window, with the panels over them. The
  frame, the display settings and the run's conditions open from the buttons at
  the left, and the charts from `Charts` at the right. Opening or closing one
  leaves the scene at the same size, where folding the charts used to resize it.
  In a window up to 900 px wide one of them is open at a time and the charts start
  closed; at 390 px, a phone's width, the charts used to leave the scene 29 px.
  ([#661](https://github.com/sksat/orts/pull/661))
- The buttons name what they act on. `Pause simulation` and `Stop simulation`
  act on the server's run, and `Pause playback` on what the viewer shows; the
  first and the last were both `Pause`. `Load File` is now `Open file`, and
  `Cancel` or Escape leaves the simulation form.
  ([#661](https://github.com/sksat/orts/pull/661))
- **Breaking:** `SatelliteState` says which of three things a satellite states
  about its orientation. `attitude` had no way to express "an orientation was
  claimed and cannot be used", so a caller holding that fact had to pass values
  the viewer happens to reject — NaN, or all zeros — a spelling that appears
  nowhere in the public type. A quaternion and a refusal are exclusive by type:
  `attitudeRefused: true` beside a `Quat` is an error, while `attitude:
  undefined` sits either side. Passing `attitude` alone, including as
  `Quat | undefined`, compiles unchanged. The scene resolves the state at the
  boundary and carries it beside the positions, so a refusal is not encoded
  into an `OrbitPoint`.
  ([#479](https://github.com/sksat/orts/pull/479))
- What a sample says about its orientation is resolved in one place.
  `resolveAttitude` answers `absent`, `refused` or `usable`, replacing a pair of
  predicates that six consumers combined — the structure behind six of the ten
  defects #451 lists, since each consequence (the rotation, the marker shape,
  whether the registered model is drawn, the amplification) re-derived the
  state. Three of its answers change, all at the edges of the domain, where the
  two predicates had disagreed with what the display frame did:
  - A quaternion written large enough that the norm itself overflows —
    `[MAX_VALUE, MAX_VALUE, 0, 0]`, whose `Math.hypot` is Infinity — now
    normalises, where it was refused. It names the same rotation as `[1, 1, 0, 0]`.
  - An interpolation across a sample whose claim is incomplete (`qw` without
    `qx`/`qy`/`qz`) now answers `refused` rather than `absent`, so the refusal
    survives playback instead of letting the registered spacecraft model be drawn
    from a claim the viewer would not use.
  - A sample keeps its own rotation when asked for at its own timestamp, even
    where the next sample carries none. `TrailBuffer.interpolateAt` reaches that
    case as fraction 0 of a pair, and the rotation the recording holds was
    dropped.
  ([#478](https://github.com/sksat/orts/pull/478))
- The `./lib` public barrel is intentionally narrow: the Three.js / r3f building
  blocks and the internal frame wiring are not exported. Supported surface:
  `OrbitViewer`, `OrbitScene`, `TrailBuffer` / `TrailBufferLike`, `toTrailBuffer`
  / `trailPointToOrbitPoint`, `initArika` / `isArikaReady`, `SCENE_UP`,
  `DEFAULT_BODIES`, `DEFAULT_VIEWER_FRAME`, and the supporting types. ([#177](https://github.com/sksat/orts/pull/177))
- DuckDB-wasm assets are self-hosted by the viewer (Vite `?url` imports passed to
  uneri's `initDuckDB({ bundles })`) instead of the jsDelivr CDN, removing a
  third-party-CDN runtime dependency. ([#171](https://github.com/sksat/orts/pull/171))
- Earth-specific rendering (day/night terminator, atmosphere, Earth spin) is
  gated to the `earth` body id, not "has a night texture"; custom bodies render
  via the generic textured-sphere path. ([#164](https://github.com/sksat/orts/pull/164))
- `OrbitScene` / `OrbitViewer` throw a clear error when the central body has no
  resolvable radius, instead of silently using radius 1 and a wrong scene scale. ([#164](https://github.com/sksat/orts/pull/164))
- The arika WASM loads only when an `epochJd` is supplied; epoch-less embedders
  pay no init cost (fixed Sun direction, no body rotation). ([#89](https://github.com/sksat/orts/pull/89))
- WS protocol types are now the `ts-rs`-generated bindings (see `orts-cli`),
  replacing the hand-written wire types and adding the `satellite_added` variant. ([#95](https://github.com/sksat/orts/pull/95))

#### Fixed
- The name of a Sun or nadir arrow is no longer drawn across the spacecraft when
  the arrow points away from you or towards you. It is moved beside the
  spacecraft, with a thin line from the arrow's tip.
- Starting a simulation after stopping one no longer adds its points to the last
  one's trail and charts. A restarted run counts time from 0 again, so a
  satellite with the same id got a trail that jumped back to the start and
  charts that mixed the two runs. The last run stays on screen until the next
  one starts, and is then replaced.
- Pausing a simulation of one satellite that was started from the viewer no
  longer leaves the charts empty. It did when the satellite's first sample
  arrived after the viewer had drawn the new simulation.
- Play on a loaded file that rests at its end starts it from the beginning. A
  file rests there once it has loaded, and Play then did nothing visible: the
  view reached the end again on the next frame and paused.
  ([#686](https://github.com/sksat/orts/pull/686))
- Pausing keeps the range a live chart is zoomed to. The chart of one satellite
  went back to the selected time range on a pause. To leave a zoom, double-click
  the chart, press a time range button, the selected one included, or go back
  to live from a pause. ([#672](https://github.com/sksat/orts/pull/672))
- With the charts limited to a time range such as `5 min`, seeking back shows the
  range before the time sought to. The chart of a single satellite came up empty,
  or without its left part: only the last seconds of the data were fetched,
  whatever the playback time was. ([#663](https://github.com/sksat/orts/pull/663))
- The chart of one satellite no longer goes blank for a moment after a file
  finishes loading (about 0.5 to 1 s for a short file), or after a seek with a
  time range selected. The chart waited for DuckDB to answer for the range
  shown; until it does, the chart now draws the points of that range the viewer
  already holds. ([#670](https://github.com/sksat/orts/pull/670))
- The orbit view shows the body axes of a satellite drawn with a 3D model, such as
  the ISS. They were about 4% of the model's size and hidden inside it.
- Opening a CSV of one satellite shows its altitude, specific energy, angular
  momentum and speed in the charts. They read 0 until the view was paused: a
  CSV has no columns for them, and the viewer now computes them from the position
  and velocity, as it does for a `.rrd`.
- Opening an `.rrd` or CSV that holds the Moon or a reference orbit listed and
  charted every one of them as a satellite. The entity path now says what each is:
  `/world/sat/` is a satellite, and `/world/celestial_body/` is a body, drawn as
  one and offered under Center by a name such as `Moon`. Any other entity is drawn
  as its trajectory alone. The Moon of an `.rrd` recorded at `/world/moon` by an
  earlier version is a trajectory too; record it again to see it as the Moon.
- A loaded CSV or RRD file is kept and shown whole. Its points went into the
  buffers a stream uses (the trail trims to 50,000 points past 75,000, the live
  chart buffer drops its older half at 50,000), and DuckDB was overwritten with
  the trimmed trail when the load ended: an 80,001-point file showed 55,000
  points, played back from t = 250,010 s and charted from t = 500,000 s. A
  file's trail and DuckDB tables now hold every point, the tables are not
  compacted, and a file with no points empties the previous file's chart. ([#608](https://github.com/sksat/orts/pull/608))
- The viewer dials a server whose simulation info it refuses (a central body
  whose `mu` or radius it cannot use) once, instead of redialling it in a loop.
  It closed the socket over the refused `info`, and auto-connect took the close
  for a dropped connection: the same server sent the same `info`, so each
  redial was refused again and cleared the received data. Against a mock
  server that refuses every `info`, the viewer dialled 82 times in 2 s. A
  WebSocket URL the browser rejects is reported on the console.
  ([#627](https://github.com/sksat/orts/pull/627))
- The viewer reconnects by itself when the server it was connected to comes
  back, for example after `orts serve` is restarted. It used to redial once,
  at the moment the connection was lost, and stay disconnected if the server
  was not up yet. It now keeps redialling, at intervals that double up to 30 s,
  until it connects, or until you press Cancel, change the URL or open a file.
  Meanwhile the status bar says "Reconnecting…" with a Retry now button, the
  playback bar says Offline instead of Live, and the data already received
  stays on screen until the server answers. It used to be cleared as soon as
  the connection was lost. A server that closes each socket as it opens is
  redialled at such intervals too, instead of in a tight loop.
  ([#627](https://github.com/sksat/orts/pull/627))
- The time slider no longer slides back on its own while the view is paused
  or replaying: it was measured against the newest state the server kept
  sending, so a paused thumb drifted left, and at a replay speed below the
  server's pace (dt = 0.1 s runs about 9 sim s per s) a playing one did too.
  The span is now fixed when the view leaves Live. T+ and the UTC time show
  the sim time itself instead of the time since the oldest buffered point,
  which jumped back by the span of the points the trail buffer dropped
  (25000 points, 2500 s at dt = 0.1 s).
- Opening a CSV reads its columns by the header it carries, so the per-model
  torque and the attitude reach the viewer. The columns were read by position
  and stopped at `nu`, and `orts run` writes the angular velocity, the torques
  and the quaternion after it, so all of them were dropped. An empty cell —
  what the writer leaves for a satellite that has none of a model, since the
  columns are the union over the fleet — stays unset rather than becoming the
  0 that `Number("")` gives, which would read as a torque measured to be zero.
  A file with no header is still read by position. Measured against a CSV of a
  tilted `diag(10, 40, 45)` at 400 km: 6.720e-5 N·m of gravity-gradient
  torque, the same value `.rrd` and the live wire report.
  ([#477](https://github.com/sksat/orts/pull/477))
- Opening an `.rrd` that carries per-model torque shows its torque charts. The
  recording holds the values (`orts run` writes them) and the decoder dropped
  them, so the charts appeared for a live run and not for the same run replayed
  from a file. A model counts as present where a whole torque triple was
  decoded for that satellite, so a fleet recording — whose columns are the
  union over its satellites — does not report a model to a satellite that has
  none. Measured against a recording of a tilted `diag(10, 40, 45)` at 400 km:
  the chart holds 6.720e-5 N·m of gravity-gradient torque, as the live wire
  reports for the same configuration.
  ([#476](https://github.com/sksat/orts/pull/476))
- A sample arriving just after a chunked file load finished was counted twice.
  The load hands each satellite's ingest buffer the trail's own array as the
  replacement dataset, and that buffer keeps the reference while later pushes
  queue separately, then returns the two concatenated — so a point arriving in
  between appeared in both halves. It is handed a snapshot now.
  ([#474](https://github.com/sksat/orts/pull/474))
- A satellite added to a running simulation brings its own charts. The
  `satellite_added` announcement reached the WebSocket hook and stopped there,
  so the added satellite never entered the Info snapshot the chart-visibility
  list is built from — its accelerations and torques had no chart of their own.
  ([#474](https://github.com/sksat/orts/pull/474))
- A source's central body constants are resolved from the body it names, or the
  source is refused. `mu` and the radius used to fall back to Earth's on their
  own, so a recording around Mars carrying neither was read as Mars' `mu` over
  Earth's radius — a body that does not exist, whose altitude (`r - radius`) is
  out by some 3000 km with nothing on the chart to say so. A default now belongs
  to a body the viewer has constants for, in `DEFAULT_BODY_CATALOG` (the ten
  `arika` propagates around); a body outside it is fine as long as the source
  carries both constants, since nothing is being invented then. A value the
  source does carry that cannot be one — a `mu` of zero or less, a radius of
  zero or less, either non-finite — is an error rather than a reason to
  substitute a default. A source naming no body at all is still read as Earth,
  which is what recordings predating the field are. Resolved once, when the
  metadata arrives, and shared by the derived values and the `SimInfo` the
  charts are built from: the file path used to resolve it per field at the end
  of the load, after its points had already reached the charts. The live
  WebSocket source resolves the same way, so it cannot be read against a body a
  file would be refused for. A consumer simulating around its own body passes
  its constants to the adapters ([#383](https://github.com/sksat/orts/pull/383))
- Opening a `.rrd` file derives the orbital values the recording does not carry.
  The decoder recovers position and velocity, and the Keplerian elements plus
  the altitude, specific energy and angular momentum the charts plot arrived as
  hardcoded zeros — so a recording of a 400 km orbit charted a semi-major axis
  of 0 km and an altitude of 0 km. The chart row reads those fields straight off
  the point rather than recomputing from the state vector, so the DuckDB derived
  columns did not cover for them. Opening a second recording resets the central
  body the values are derived against, so the new recording's constants apply
  however the decoder's messages happen to be ordered. A negative body radius
  falls back to Earth as an absent one does: altitude is `r - bodyRadius`, so it
  would chart as a height above the orbit rather than above the surface.
  ([#376](https://github.com/sksat/orts/pull/376))
- Multi-satellite charts follow a changed schema: the hook told the chart Worker
  its schema only at startup, so after a central-body change the rows were built
  under the new schema while the Worker read them under the old one, leaving the
  previous body radius and `mu` in the derived SQL. ([#341](https://github.com/sksat/orts/pull/341))
- Default WebSocket URL on static deploys falls back to `ws://localhost:9001/ws`
  instead of deriving an unreachable host from `window.location`. ([#143](https://github.com/sksat/orts/pull/143))
- High-resolution body textures restored in static deployment (server-only fetch,
  off-thread decode, bounded upgrade retries, in-flight guard). ([#88](https://github.com/sksat/orts/pull/88), [#113](https://github.com/sksat/orts/pull/113), [#105](https://github.com/sksat/orts/issues/105))
- LVLH (satellite-centred) central-body orientation corrected, with separate
  Earth (ERA) vs non-Earth (`body_orientation` + pole) paths. ([#51](https://github.com/sksat/orts/pull/51))
- Quaternion slerp guards on a complete quaternion (all of qw/qx/qy/qz) rather
  than `qw` alone; NaN passes through. Dropped a per-render allocation in the
  scene. ([#172](https://github.com/sksat/orts/pull/172))
- Trail-buffer mutations are applied in the commit phase; `satellites[]` is
  rebuilt on a trail-buffer reset; per-satellite position time is preserved for
  body-fixed markers; `SatelliteState.color` is honoured; file / RRD adapters
  reset cleanly on restart and tear down on fatal worker errors. ([#89](https://github.com/sksat/orts/pull/89), [#107](https://github.com/sksat/orts/pull/107), [#108](https://github.com/sksat/orts/pull/108), [#176](https://github.com/sksat/orts/pull/176))

#### Performance
- Trail-less satellites skip trail-buffer allocation and per-frame trail work. ([#107](https://github.com/sksat/orts/pull/107))

### `uneri` (npm: `@sksat/uneri`)

#### Added
- A `fetchWindow` option (`{ tMin, tMax }`) on `useTimeSeriesStoreWorker`, and the
  same argument to `ChartDataWorkerClient.configure()`, query that interval of the
  data instead of its last `timeRange` seconds, for a chart that shows a time other
  than the newest. ([#663](https://github.com/sksat/orts/pull/663))
- A `compaction` option on `useTimeSeriesStoreWorker` (the `set-compaction` /
  `multi-set-compaction` worker messages, `setCompaction()` on both clients)
  turns DuckDB compaction off for finite data, which then keeps every row. It
  may change while the worker lives. ([#608](https://github.com/sksat/orts/pull/608))
- `TimeSeriesChart` takes `xRange`, the interval of the x axis to show. Pass back
  what `onZoom` reports, and a zoom stays as new data arrives. `onZoomReset` is
  called on a double click, which shows all the data again. ([#672](https://github.com/sksat/orts/pull/672))
- `TimeSeriesChart` takes `spanGaps` (default `true`, the behaviour it had).
  Multi-series data carries a gap wherever one series has no sample at an
  instant another one does, and a line drawn across that gap is right. A
  caller whose gaps mean no value exists there — a column for a model the run
  does not carry — passes `false`, and the line breaks instead of stating a
  value that was never computed.
  ([#471](https://github.com/sksat/orts/pull/471))
- `update-schema` / `multi-update-schema` Worker messages and
  `ChartDataWorkerClient.updateSchema()` / `MultiChartDataWorkerClient.updateSchema()`,
  so a schema change reaches the Worker after it was initialized. ([#341](https://github.com/sksat/orts/pull/341))
- `withTransaction`, `insertRows`, `replaceRows` and `replacePoints` in the store:
  atomic writes that either land completely or not at all. ([#341](https://github.com/sksat/orts/pull/341))
- `DuckDBInitOptions` and `DuckDBBundleUrls`: the DuckDB-wasm worker and wasm
  URLs the app passes in, resolved by its own bundler (the README shows Vite).
  `getJsDelivrBundles()` gives the jsDelivr CDN URLs for the DuckDB-wasm
  version uneri is built against. ([#171](https://github.com/sksat/orts/pull/171), [#638](https://github.com/sksat/orts/pull/638))
- Resilient init: `initDuckDB` retries with linear backoff, fast-fails on a dead
  worker via an `error` listener instead of hanging, and drops the cached
  rejected promise after terminal failure so a later call retries. ([#76](https://github.com/sksat/orts/pull/76), [#70](https://github.com/sksat/orts/issues/70))

#### Changed
- `zoomQuery()` on both worker clients also returns the last sample before the
  range and the first one after it, so that the line crosses the whole range. To
  show just the range, pass it to `TimeSeriesChart` as `xRange`.
  ([#672](https://github.com/sksat/orts/pull/672))
- The multi-satellite chart worker queries DuckDB and sends chart data only when
  something changed since the last time; it did both every two seconds, also while
  the viewer was paused. `MultiChartDataWorkerClient.onData()` calls back right away
  with the current data if there already is any, as the worker no longer repeats
  it. ([#665](https://github.com/sksat/orts/pull/665))
- `insertPoints` is atomic: a failure in one of the 1,000-row batches leaves no
  rows behind instead of keeping the batches that succeeded. It opens its own
  transaction, so two concurrent calls on one connection now fail (DuckDB has
  no nested transactions); calls must be sequential. ([#341](https://github.com/sksat/orts/pull/341))
- **Breaking:** DuckDB-wasm loads only from the bundle URLs the caller passes,
  so uneri runs without internet access; it no longer loads from the jsDelivr
  CDN when none are given. Every API that starts DuckDB requires them:
  `initDuckDB(options)`, `useDuckDB(schema, options)` (new second argument),
  the `duckDB` option of `useTimeSeriesStoreWorker`, and the `init` options of
  `ChartDataWorkerClient` and `MultiChartDataWorkerClient`. Missing bundles
  fail before any fetch. To keep loading from the CDN, pass
  `{ bundles: getJsDelivrBundles() }`. ([#171](https://github.com/sksat/orts/pull/171), [#638](https://github.com/sksat/orts/pull/638))

#### Fixed
- `TimeSeriesChart` keeps what the user does with it when new data arrives. The
  chart was built again on every update, so on a live chart a drag to zoom was
  cut short and a series hidden from the legend came back. The time axis also
  rests during a drag, and a drag that ends just as new data is drawn is no
  longer ignored. `onZoom` is called for a drag only, not for the double click
  that shows all the data. ([#669](https://github.com/sksat/orts/pull/669), [#671](https://github.com/sksat/orts/pull/671))
- The single-satellite chart worker loads in the page that uses uneri. The
  build referred to the worker file it emits as `/assets/chartDataWorker-….js`,
  a path on the consumer's site where nothing of uneri's is, so the worker
  never started and the orts viewer's single-satellite chart was empty while
  paused or zoomed outside its live buffer. The reference is now relative to
  uneri's own module, and a consumer's bundler copies the file into its
  build. ([#607](https://github.com/sksat/orts/pull/607))
- `TimeSeriesChart` draws a single series whose first values are missing (`NaN`),
  for example a file whose first rows have no velocity. The whole line was left
  out, including the values after them. ([#608](https://github.com/sksat/orts/pull/608))
- The chart data Worker computed derived columns with the schema it was
  initialized with, so a later central-body change was ignored: switching from
  Earth to the Moon left `altitude` off by 4,640.737 km. The drain step now
  forwards a changed schema before any row produced with it. ([#341](https://github.com/sksat/orts/pull/341))
- Rebuilds and inserts ran as a bare delete plus N inserts, so a failure
  part-way through left an emptied or half-filled table and the retry
  duplicated rows already committed. They now share one transaction, are
  retried as a unit (bounded, matching the single-satellite Worker), and a
  rebuild that exhausts its retries empties the table and reports an error
  instead of leaving the old dataset to be spliced with newer rows. ([#341](https://github.com/sksat/orts/pull/341))
- `onmessage` was `async`, so a rebuild interleaved with the tick loop and
  cleared the ingest queue on completion, discarding rows that had arrived
  while it ran. Every command now runs on one serial queue, a newer rebuild
  supersedes an older one, and a query that started before a schema, window or
  dataset change no longer caches its stale answer. ([#341](https://github.com/sksat/orts/pull/341))
- An empty rebuild left the previous chart on screen indefinitely; the empty
  dataset is now broadcast once. ([#341](https://github.com/sksat/orts/pull/341))
- `IngestBuffer.markRebuild` did not lower `latestT` when the replacement
  dataset ends earlier, which anchored the chart window past the end of the
  data. ([#341](https://github.com/sksat/orts/pull/341))
- The multi-satellite Worker iterated snapshots of its per-satellite state, so
  rows that arrived for one satellite while another's insert was in flight were
  dropped; and its time window spanned satellites holding no rows. ([#341](https://github.com/sksat/orts/pull/341))
- Worker 404 / "invalid URL" on init: bundle URLs are absolutized against the
  worker origin inside `initDuckDB`, because DuckDB instantiates its worker from a
  `blob:` URL against which a root-relative path cannot resolve. ([#171](https://github.com/sksat/orts/pull/171))

### `rrd-wasm` (Rust, crates.io)

#### Added
- `RrdRow::forces` gives the force each model puts on the satellite
  (`<model>.force_body_{x,y,z}_N`), where all three axes are there, with the force
  on each panel where the run recorded it. `RrdMetadata::panels` gives the panels of
  each satellite, as the JSON `orts run` wrote.
- The decoder reports each model's body torque (`<model>.torque_body_{x,y,z}_Nm`)
  as one triple per model, for the models the viewer charts. A recording that
  logged only part of a triple reports none of it, as an incomplete attitude
  does — the missing component cannot be invented — and the torque columns join
  the ambiguity check, so a moment holding two values of one axis is not paired
  across columns.
  ([#476](https://github.com/sksat/orts/pull/476))

#### Fixed
- Scalar columns are joined on the recording's own time index rather than on a
  value's position within its column. Every scalar field lives on its own entity
  path (`<base>/x`, `<base>/y`, …), and the two agree only while every column
  carries a value at every step: a component logged at only some of them shifted
  its later values onto earlier rows. With `y` logged at t=10 alone, the t=0 row
  carried that value and the t=10 row read `y = 0.0`. A row is emitted only when
  the whole position triple — and the velocity triple, where the recording has
  one — is present at that time; an incomplete row is dropped rather than padded
  with zeros. `orts run --format rrd` logs the same components at every step of a
  run, so its output decodes to the same values as before; a sparse column
  reaches this join from `.rrd` files written elsewhere. `orts serve` history
  segments can hold one, their attitude being optional per state, but
  `save_as_rrd` writes a component's row `i` at the entity's timeline row `i`,
  so a late-starting attitude is already at the wrong time in the file: that
  needs the writer fixed first. A recording indexed by
  a timeline of its own naming joins on that timeline too, rather than falling
  back to column position as it did for every name but `sim_time` and `step`; one
  such name serves the whole recording, and it identifies a row alongside
  `sim_time` and `step`, so values that coincide on one index but sit at
  different values of another do not share a row.
  ([#366](https://github.com/sksat/orts/pull/366))

### Docs

#### Added
- `llms.txt`, `llms-full.txt`, and `llms-small.txt` are generated for the
  documentation site (via `starlight-llms-txt`), so coding agents and LLM
  tooling can ingest the docs — e.g. point an agent at
  <https://sksat.github.io/orts/llms.txt>. `llms-full.txt` is the complete
  corpus; `llms-small.txt` is a condensed overview that excludes the
  autogenerated rustdoc/typedoc API reference. ([#225](https://github.com/sksat/orts/pull/225))

#### Changed
- The documentation site uses the orts brand colours (ink / paper grounds,
  brand blue accent). Prose links get a thicker underline, and the current
  sidebar entry is a solid brand-blue fill in heavier weight. Every text
  colour, including the current entry's text on its fill, keeps at least the
  contrast Starlight's default had, in normal vision and in protanopia,
  deuteranopia and tritanopia simulations; the focus outline keeps 3:1.
- The documentation site's header is 72px tall instead of 96px and
  translucent. The wordmark keeps its size (about 84×48px drawn): the site's
  copy of the SVG has its viewBox cut down to the drawing, so the margin that
  needed the taller header is gone.
- On the documentation site, the page title has an orbit arc drawn under it,
  link buttons have 6px corners instead of a pill shape, and inline code has
  4px corners.

#### Fixed
- Code blocks on the documentation site keep their syntax highlighting in the
  light theme. Starlight's default light code theme painted commands and
  strings the same blue; the site now uses One Dark Pro / One Light, whose
  token colours stay at 4.5:1 or more against the code background in
  protanopia, deuteranopia and tritanopia simulations.

### Dependencies

- Rust toolchain → 1.96.0.
- The MSRV is now 1.98, up from 1.91: `wasmtime` 48 needs 1.95, and `rerun` 0.47
  needs 1.98. All crates declare the same one.
- Rust: `wasmtime` / `wasmtime-wasi` 44 (security), `rerun` 0.47,
  `tokio-tungstenite` 0.29, `nalgebra` 0.35, `tokio` 1.52, `axum` 0.8.9.
- `notalawyer` 0.3 — the embedded third-party license NOTICE is generated
  through the cargo-about *library* (an `orts-cli` build-dependency) instead
  of the `cargo about` binary, so no binary is installed in CI or baked into
  the cross build image.
- npm: `vite` 8, `@vitejs/plugin-react` 6, the React monorepo, `ws` 8.21
  (security), `mermaid` 11.15 (security).

## [0.2.0](https://github.com/sksat/orts/releases/tag/v0.2.0) - 2026-04-20

Release blog post: [orts: 人工衛星シミュレーションプラットフォームを作りました](https://sksat.hatenablog.com/entry/orts-release)

- `ARCHITECTURE.md` (EN / JA) with automatic cross-language link
  rewriting
- orts logo kit integrated across docs / viewer / README
- Brand name unified as `orts` (lowercase) across the repository,
  replacing `Orts`
- Notable dependency updates:
  - Rust: `nalgebra` 0.34, `clap` 4.6, `criterion` 0.8, `ureq` 3.3,
    `toml` 1.1, `proptest` 1.11, `rand` 0.9.4 (security)
  - npm: `@astrojs/starlight` 0.38.3, `@biomejs/biome` 2.4,
    `happy-dom` 20.8.9 (security, dev only)

### `orts` (Rust, crates.io)

#### Added
- SRP and sun sensor now consume `arika::eclipse` for continuous
  illumination scaling and eclipse detection through the conical
  penumbra
- Per-device actuator commands
  - MTQ and reaction wheels are individually addressable device lists
    with per-device command dispatch
- Multi-instance sensors: sensors are now `Vec`-based for arbitrary
  multiplicity
- Reaction wheel motor first-order lag model
- RW speed / torque command variants and `MtqCommand` variant
- Pseudo-inverse torque / dipole allocation for non-orthogonal RW / MTQ
  layouts
- Sun sensor model with fine / coarse measurement variants
- Controlled simulation attitude / command / telemetry logging
  - Dynamic CSV column generation
- `ThrusterSpec` shared between host-scheduled `Thruster` and
  plugin-commanded `ThrusterAssembly`, following the MTQ Core+Assembly
  pattern

#### Changed
- **BREAKING**: B-dot detumble controller renamed `BdotDetumbler` →
  `BdotCross` for naming consistency with `BdotFiniteDiff`. The
  rename makes the dB/dt estimation method (cross-product `-ω × B` vs
  finite difference) explicit
- Actuator telemetry restructured into a unified representation across
  actuator types
- `orts convert` extended to output full data including attitude,
  commands, and telemetry (not just orbital state)
- CSV metadata and satellite output unified via
  `SimMetadata::write_csv_header` / `write_satellite_csv`

### `orts-cli` (Rust, crates.io, binary)

#### Added
- `magnetorquers.rods = [{...}, {...}, {...}]` (x, y, z) sets each rod's
  `time_constant`, `remanence` or `remanence_curve`. A rod takes the
  magnetorquer's time constant unless it gives its own, and its remanence
  unless it gives either key; a list of another length is refused. The RK4
  step warning names the rod with the shortest time constant.
- `magnetorquers.remanence_relaxation = [[t, ratio], ...]`, also per rod in
  `rods`, makes the remanence decay after the command goes to 0, following
  the measured ratio `R(t)/R(0)` (`t` in s). A table the fitted decay misses
  by more than 0.05 is refused, and so is a table with no remanence to
  relax. A rod whose relaxation has a term faster than 10 times its
  `time_constant` is warned about.
- WASM plugin thruster throttle commands (`[0,1]` per device) are
  wired through the controlled simulation loop (Phase P4)

#### Changed
- **BREAKING**: `orts run` now requires an orbit specification. If none
  of `--sat` / `--tle` / `--norad-id` / `--config` / an `orts.toml` in
  CWD is provided, the command errors out. The previous silent default
  of a 400 km circular orbit was too implicit
- **BREAKING**: `--altitude` flag removed. Orbit specification is done
  via `--sat "altitude=400,inclination=51.6"` or a config file so the
  parameters are explicit
- `orts run` auto-detects `orts.toml` in CWD (resolution order:
  `--config` > CLI orbit args > `orts.toml` > error)

### `orts-plugin-sdk` (Rust, crates.io)

#### Added
- `no_std` support
  - Compilable without the standard library (no allocator required)
  - Optional `alloc` feature flag for heap usage under `no_std`
- WIT plugin interface gains a thruster throttle command (`[0,1]` per
  device). All example plugins updated for the new command field
- New example: `nos3-adcs` — NOS3 `generic_adcs` WASM plugin (SILS demo)
  - All-mode tests, IGRF integration, visualization scripts, CI workflow
- New example: `constellation-phasing` — satellite constellation phase
  control demo
- New example: `transfer-burn-with-tcm` — orbit transfer with
  trajectory correction maneuver demo

#### Changed
- **BREAKING**: WIT v0 sensor / actuator / command records restructured.
  Existing plugins must regenerate bindings and update tick handlers:
  - Sensors: `option<T>` → `list<T>` (magnetometer / gyroscope /
    star-tracker / sun-sensor are now multi-instance)
  - Actuators: `ActuatorState` → `ActuatorTelemetry` (RW is now a
    structured `RwTelemetry` record)
  - Commands: `commanded-magnetic-moment` / `commanded-rw-torque`
    replaced with `mtq-command` / `rw-command` variants, and
    `thruster-command` variant added
  - Sun sensor: `sun-fine-output.direction` is now an `option`
    (`None` during total eclipse); fine / coarse variants introduced
- Example plugins moved to `plugin-sdk/examples/` workspace
- WIT bindings generation migrated to `wit_bindgen::generate!()`,
  reducing the `cargo component` dependency surface
- `bdot-finite-diff` example revamped with a longer simulation and
  multi-model comparison layout

### `arika` (Rust, crates.io)

#### Added
- `eclipse` module — generic illumination API (observer / light /
  occulter) providing both cylindrical (binary) and conical
  (Montenbruck & Gill penumbra) shadow models
- `no_std` + `alloc` support (tiered feature hierarchy)
  - no alloc: core math (coordinate frames, epoch arithmetic, analytical
    ephemerides, geodetic conversions, IAU 2006 precession/nutation)
  - `+ alloc`: Horizons, EopTable, HorizonsMoonEphemeris
  - `+ std`: `Epoch::now()`, file I/O, fetch-horizons
  - `libm`-backed `F64Ext` trait for transcendental functions under
    no_std

#### Changed
- Browser-facing WASM facade split into a dedicated `arika-wasm` crate

### `utsuroi` (Rust, crates.io)

#### Added
- `no_std` support — pure math with no heap allocation, so no `alloc`
  feature is needed. Adds `libm`-backed `F64Ext` trait

### `tobari` (Rust, crates.io)

#### Added
- `no_std` + `alloc` support (tiered feature hierarchy)
  - no alloc: Exponential, Harris-Priester, TiltedDipole,
    SpaceWeather traits, ConstantWeather
  - `+ alloc`: NRLMSISE-00, IGRF, CSSI/GFZ parsing
  - `+ std`: file I/O, fetch, OnceLock

#### Changed
- Browser-facing WASM facade split into a dedicated `tobari-wasm` crate
- `Nrlmsise00` is now generic over `SpaceWeatherProvider` (alloc-free)
- IGRF / NRLMSISE-00 internal storage changed from `Vec` to fixed-size
  arrays (alloc-free)

### `starlight-rustdoc` (npm)

#### Added
- Display feature-gate badges on generated API documentation pages

### Docs

#### Added
- LaTeX math rendering on the Starlight docs site
  (`remark-math` + `rehype-katex`)
- Mermaid diagram rendering on the Starlight docs site via
  `astro-mermaid`
- Example READMEs auto-discovered via YAML frontmatter and published as
  docs pages

#### Changed
- Example control-law descriptions migrated to LaTeX math
- Crate sidebar groups expanded by default; API entries remain collapsed
  for navigation efficiency

## [0.1.1](https://github.com/sksat/orts/releases/tag/v0.1.1)

### `orts-cli` (Rust, crates.io, binary)

- Fix `include_bytes!` texture paths for `cargo install` from crates.io.
  Textures are now copied into `cli/textures/` by `build.rs` and referenced
  via `CARGO_MANIFEST_DIR`, matching the `viewer-dist/` pattern.

### `uneri` (npm: `@sksat/uneri`)

- Renamed from `uneri` to `@sksat/uneri` (scoped package). npm rejected
  the unscoped name as too similar to existing packages.

## [0.1.0](https://github.com/sksat/orts/releases/tag/v0.1.0)

### `orts` (Rust, crates.io)

- Core orbital mechanics simulation: `OrbitalState` (position + velocity),
  `AttitudeState` (quaternion + angular velocity), and `SpacecraftState`
  combining both. Capability-based model composition via `HasOrbit`,
  `HasAttitude`, `HasMass` trait bounds.
- Orbital dynamics: two-body, Brouwer mean-element propagator, gravity
  spherical harmonics (up to degree 16), and a TLE/SGP4-equivalent path.
- Perturbation force models: atmospheric drag (with pluggable density via
  `tobari`), solar radiation pressure with eclipse shadow, third-body
  gravity (Sun / Moon), and scheduled / constant-throttle thrust.
- Attitude dynamics and control: rigid-body dynamics, gravity-gradient and
  aerodynamic torques, reaction wheels, thrusters, surface panels, and
  controllers including B-dot detumbler, PD tracker, and nadir/inertial
  pointing references.
- Sensor models: magnetometer, gyroscope, and star tracker with optional
  noise injection.
- WebAssembly Component Model plugin runtime via wasmtime (`plugin-wasm`
  feature) for loading guest controllers at runtime, with an optional
  fiber-based async backend (`plugin-wasm-async`) for multiplexing many
  satellites on a single worker thread.
- Recording and telemetry to Rerun RRD with structured archetypes for
  position / velocity / attitude / angular velocity in multiple frames.
- Event detection and integration termination for spacecraft constraints
  (deorbit, apogee / perigee passage, ground contact).
- Optional features: `fetch-weather` (CSSI / GFZ space weather download,
  via `tobari/fetch`), `fetch-horizons` (JPL Horizons ephemeris HTTP fetch,
  via `arika/fetch-horizons`).
- Depends on workspace crates `arika` (frames / epochs / ephemerides),
  `utsuroi` (integrators), and `tobari` (atmosphere + magnetic field).
- Ships simulation examples under `orts/examples/`:
  - `apollo11` — full Apollo 11 trajectory propagation and 3D
    visualisation validated against JPL Horizons reference.
  - `artemis1` — NASA Artemis 1 coast feasibility spike (three major
    phases of the 2022-11-16 → 2022-12-11 mission) propagated with
    Earth-centric DOP853 and compared to Horizons Orion target `-1023`.
  - `orbital_lifetime` — long-arc decay simulation demonstrating drag +
    mean-element propagation.
  - `wasm_bdot_simulate` / `wasm_pd_rw_simulate` — host-side examples
    that load the `orts-example-plugin-*` WASM guests (see
    `orts-plugin-sdk` below) and run a detumbling / RW-control scenario
    end-to-end.

### `orts-cli` (Rust, crates.io, binary)

- `orts` binary with four primary subcommands:
  - `orts run` — batch simulation, writes `.rrd` (default) or `.csv`.
  - `orts serve` — WebSocket telemetry server on port 9001 plus the
    embedded 3D viewer SPA at `http://localhost:9001`.
  - `orts replay` — streams a recorded `.rrd` through the embedded viewer.
  - `orts convert` — transforms between `.rrd` and `.csv` formats.
- CLI flags cover altitude, central body (Earth / Moon / Mars), time step,
  output interval, epoch (ISO 8601), TLE input (file or
  `--tle-line1` / `--tle-line2`), YAML config, and WASM plugin controller
  specification.
- Embedded 3D viewer (`viewer` feature, on by default): React +
  Three.js + `@react-three/fiber` SPA bundled into the binary via
  `rust-embed`, served over the same WebSocket process for zero-setup
  visualization.
- Multi-satellite plugin backend: default thread-per-satellite (`sync`) or
  fiber-multiplexed (`async`) runtime, selectable at runtime for
  constellation-scale scenarios.
- `[package.metadata.binstall]` installed so
  `cargo binstall orts-cli` fetches the prebuilt GitHub Release tarball
  directly, no compilation required. Both `x86_64-unknown-linux-gnu` and
  `x86_64-unknown-linux-musl` (fully static) targets available.
- Single-binary distributable: ships the simulator, WebSocket server, and
  viewer SPA together.

### `orts-plugin-sdk` (Rust, crates.io)

- SDK for writing orts WASM plugin guests targeting the Component Model
  via `cargo component`.
- Callback-style `Plugin<I, C>` trait: implement `sample_period()`,
  `init(config)`, `update(input) -> Option<Command>`, and optional
  `current_mode()`; the `orts_plugin!(MyController)` macro wraps it into
  a world-conforming `Guest` impl (tick loop, mode reporting, error
  propagation).
- Main-loop style: call `wait_tick()` / `send_command()` from a custom
  `impl Guest` for sequential "phase 1 → wait → phase 2" controllers.
- `I` / `C` are generic and default to the WIT-generated `TickInput`
  (orbital / attitude state + sensor readings) and `Command`
  (thruster authority, magnetorquer dipole, reaction wheel torque).
- No runtime dependencies — the macro references the consumer's
  `bindings` module generated by `cargo component` from the orts plugin
  WIT world.
- Example plugin guest crates shipped under `plugins/` as independent
  cargo workspaces (not published to crates.io, reference implementations
  for users writing their own controllers):
  - `orts-example-plugin-bdot-finite-diff` — main-loop-style B-dot
    detumbling controller using a finite-difference `dB/dt` estimate from
    successive magnetometer samples.
  - `orts-example-plugin-pd-rw-control` — callback-style PD attitude
    tracker driving reaction wheels via left-invariant quaternion error.
  - `orts-example-plugin-pd-rw-unloading` — callback-style PD attitude
    control plus simultaneous magnetorquer-based reaction wheel momentum
    unloading.
  - `orts-example-plugin-detumble-nadir` — callback-style detumble →
    nadir-pointing mode transition with a user-defined convergence
    criterion.

### `arika` (Rust, crates.io)

- Phantom-typed frame system: `Vec3<F>` for frame-tagged 3D vectors and
  `Rotation<From, To>` for frame transforms. Frame markers include
  `SimpleEci`, `SimpleEcef` (ERA-only rotation), `Gcrs`, `Cirs`, `Tirs`,
  `Itrs` (IAU 2006 CIO chain), `Rsw` (local orbital
  radial / along-track / cross-track), and `Body` (spacecraft-fixed).
- IAU 2006 / 2000A_R06 CIO-based Earth rotation: precession, nutation,
  CIP X / Y / s series evaluators, and full `Rotation<Gcrs, Itrs>`
  composition with EOP provider traits.
- Scale-tagged `Epoch<S>` with `S ∈ {Utc, Tai, Tt, Ut1, Tdb}` — compile-time
  prevents silent mixing of time scales. Conversions between scales are
  explicit methods (`to_tai()`, `to_tt()`, etc.).
- Celestial body ephemerides via the `EphemerisProvider` trait: low-precision
  Meeus analytic models for Sun / Moon / planets, plus an optional JPL
  Horizons vector-table parser with Hermite interpolation and disk caching
  (`fetch-horizons` feature).
- WGS84 geodetic ↔ ECEF conversion, RSW orbital frame computation
  (`rsw_quaternion(pos, vel)`), and body-to-RSW attitude transforms.
- `wasm` feature: compiles to `wasm32-unknown-unknown` via `wasm-bindgen`
  so browser viewers can run ECI ↔ ECEF transforms and ephemeris lookups
  without a native round-trip.

### `utsuroi` (Rust, crates.io)

- Unified `Integrator` trait with multi-step integration, event detection,
  and NaN / Inf guards via `integrate_with_events()`.
- Fixed-step integrators: RK4 (4th-order Runge-Kutta), Störmer-Verlet
  (2nd-order symplectic, long-arc energy conservation), and Yoshida 4th /
  6th / 8th-order symplectic compositions.
- Adaptive step-size integrators: Dormand-Prince RK5(4)7M with FSAL
  (a.k.a. DP45) and DOP853 (Hairer / Nørsett / Wanner 8th-order RK8(5,3)).
- Trait-based problem definition: `DynamicalSystem` defines the derivative,
  `OdeState` provides BLAS-like operations (`axpy`, `scale`, `error_norm`),
  so solver code is generic over any state dimension.
- Pure Rust, no LAPACK / BLAS dependency.

### `tobari` (Rust, crates.io)

- Atmospheric density models behind the `AtmosphereModel` trait:
  `Exponential` (US Standard Atmosphere 1976, altitude-only),
  `HarrisPriester` (diurnal variation via Sun position), and
  `Nrlmsise00` (full NRLMSISE-00 empirical model with solar / geomagnetic
  activity inputs).
- Geomagnetic field via IGRF-14 spherical-harmonic expansion (`Igrf`,
  degree 1-13 configurable) with vendored 2020 DGRF + 2025 IGRF +
  secular variation coefficients. Custom coefficients can be injected at
  runtime. Tilted-dipole approximation also available.
- `SpaceWeatherProvider` trait with built-in providers: `ConstantWeather`
  (fixed F10.7 / Ap), `CssiSpaceWeather` (CelesTrak CSSI CSV parser),
  and `GfzSpaceWeather` (GFZ Kp / Ap / F10.7 parser).
- Default `fetch-igrf` feature builds against vendored coefficients; the
  optional `fetch` feature pulls live CSSI / GFZ data over HTTP.
- `wasm` feature exposes density and field lookups via `wasm-bindgen` for
  browser-side atmosphere / magnetic-field visualizers.
- Depends on `arika` for frame-tagged positions and geodetic conversions.
- Shipped demo: `tobari-example-web` (private npm workspace under
  `tobari/examples/web/`) — React + Three.js browser demo visualising
  atmosphere density, IGRF geomagnetic field, and space weather data
  entirely in-browser via the `tobari` + `arika` WASM builds. Not
  published to npm; used as an integration smoke test and as the
  embedded live demo on the docs site.

### `rrd-wasm` (Rust, crates.io)

- WebAssembly-friendly Rerun RRD decoder wrapping the decoder portion of
  the Rerun SDK (`re_log_encoding`, `re_chunk`, `re_log_types`,
  `re_sdk_types`).
- `wasm` feature exposes a `parse_rrd(bytes)` entry point returning a
  structured `{metadata, rows}` object serializable via
  `serde-wasm-bindgen`. Browser viewers can decode `.rrd` byte streams on
  a Web Worker without shelling out to the native Rerun Viewer.
- Metadata: epoch (Julian Date), gravitational parameter μ, body radius,
  body name, orbital altitude, period.
- Row payload: timestamp, position / velocity (km, km/s), entity path,
  and optional quaternion / angular velocity.
- Zero dependency on orts-specific simulation logic — pure data
  serialization layer.

### `uneri` (npm)

- React `<TimeSeriesChart />` component wrapping
  [uPlot](https://github.com/leeoniya/uPlot) for real-time time-series
  visualization, with series isolation in the legend.
- Schema-driven API: declare columns (`DOUBLE`, `INTEGER`, `FLOAT`,
  `BIGINT`) and derived SQL expressions; uneri handles table creation,
  ingestion, and query-time downsampling inside the browser.
- `IngestBuffer<T>` staging buffer with a drain pattern, decoupling
  stream arrival (WebSocket, file, etc.) from DuckDB insert cadence.
- `useTimeSeriesStore` hook for a realtime tick loop:
  accumulate → INSERT → periodic downsampled query with configurable
  refresh rates.
- Time-bucketed downsampling at query time so chart coverage remains
  proportional regardless of data density (sparse / dense mixtures stay
  visually balanced).
- `ChartDataWorkerClient` / `MultiChartDataWorkerClient` offload DuckDB
  operations onto a dedicated Web Worker so multiple charts stay
  non-blocking during ingestion and rendering.
- Subpath exports for advanced use: `uneri/align` (time-series alignment
  helpers), `uneri/multiWorkerClient` (multi-chart worker client), and
  `uneri/workerProtocol` (worker message types).
- Built on `@duckdb/duckdb-wasm` 1.32.0 for in-browser OLAP with `uplot`
  1.6 as the render layer. React ≥ 18 as peer dependency.

### `viewer`

- Web-based real-time 3D orbit viewer built on React + `@react-three/fiber`
  (Three.js) + Vite. Bundled into the `orts-cli` binary and served at
  `http://localhost:9001`, and also deployed as a standalone SPA.
- 3D scene: textured central bodies via a generic `CelestialBody` component
  (Earth / Moon / Sun / Mars), with custom GLSL shaders for Earth's day/night
  terminator and atmospheric scattering, plus an orbit-controls camera.
- Per-satellite visualization: 3D trajectory trails, 3D satellite models with
  a configurable display scale (true-scale sizing in the satellite-centered
  view), and body-frame attitude axes driven by the attitude quaternion.
- Reference-frame selection: a central-body-centered inertial (ECI) or
  body-fixed (ECEF) view, or recenter on a satellite to track it in its
  local-orbital (LVLH) frame. ECI ↔ ECEF transforms run in-browser via the
  `arika` WASM build.
- Data sources: CSV and `.rrd` orbit-file loading (`.rrd` decoded in-browser
  via `rrd-wasm`) and a live WebSocket mode (`useWebSocket`) streaming
  telemetry from `orts serve` for one or many satellites.
- In-browser simulation control: configure simulation parameters and
  pause / resume / terminate the running `orts serve` simulation from the UI.
- Replay / playback: a `useRealtimePlayback` hook drives time-based orbit replay
  with progressive trail drawing and a `PlaybackBar` scrubber
  (play / pause / seek).
- In-browser analytics: DuckDB-wasm + uPlot time-series charts (built on
  `uneri`) with drag-zoom and multi-satellite series.

### `starlight-rustdoc` (npm)

- Astro / Starlight integration that turns `cargo rustdoc --output-format
  json` output into auto-generated Markdown API pages.
- Generates per-item pages grouped by category (Traits, Structs, Enums,
  Functions, Type Aliases, Constants) and wires them into the Starlight
  sidebar automatically.
- Cross-crate link resolver: maintains a page registry and emits
  locale-agnostic relative URLs so the same generated Markdown works
  under `/en/...` and `/ja/...` without per-locale re-rendering.
- Multi-crate support with per-crate configuration: Cargo feature flags,
  default-features toggle, and Rust toolchain selection (defaults to
  `nightly`, which is currently required for stable `rustdoc -Z
  unstable-options --output-format json`).
- Configurable source-link integration (embeds `repository` + branch into
  generated pages) and skippable generation for preview builds.
- `sidebar: false` option to disable auto-appending sidebar entries, allowing
  full manual control over sidebar structure.
- Generic and reusable — not orts-specific despite living in this repo.
  Invoked as a Starlight `config:setup` hook plugin, so any Astro /
  Starlight site can adopt it to document Rust crates.

