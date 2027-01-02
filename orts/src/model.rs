//! Capability-based model trait for dynamics systems.
//!
//! Models declare their state requirements via capability bounds (`HasAttitude`,
//! `HasOrbit`, `HasMass`), and each dynamics system accepts models compatible
//! with its concrete state type:
//!
//! - `OrbitalSystem`: `dyn Model<OrbitalState>` — accepts `S: HasOrbit` models
//! - `AttitudeSystem`: `dyn Model<AttitudeState>` — accepts `S: HasAttitude` models
//! - `SpacecraftDynamics`: `dyn Model<SpacecraftState>` — accepts all models
//!
//! A model implemented as `impl<S: HasAttitude> Model<S> for PdController`
//! automatically works with both `AttitudeSystem` and `SpacecraftDynamics`.

use std::ops::{Add, AddAssign};

use arika::epoch::Epoch;
#[cfg(test)]
use arika::frame::SimpleEci;
use arika::frame::{self, Body, Rotation, Vec3};
use nalgebra::Vector3;
use utsuroi::SegmentContext;

use crate::OrbitalState;
use crate::attitude::AttitudeState;
use crate::spacecraft::MassPropertiesTable;

// Capability traits

/// The inertial frame a state is propagated in.
///
/// Both the orbit and the attitude of a given state are expressed against this
/// one frame, so it is declared once here rather than separately on
/// [`HasOrbit`] and [`HasAttitude`] — a state cannot claim its orbit is in
/// `Gcrs` while its attitude is in `SimpleEci`.
///
/// This is what drives frame-generic model dispatch: a model is written as
/// `impl<F: Cap, S: HasFrame<Frame = F> + HasOrbit> Model<S>`, bounded on the
/// minimal capability `Cap` it needs from the frame (e.g.
/// `EarthRotationPole`, `EarthFixedTransform`, `EphemerisFrameBridge`), so a
/// frame that cannot supply it is a compile error rather than a silent mislabel.
/// The frame the state is read in and the frame the model emits loads in are the
/// same type parameter, which is what keeps a model from reading a quaternion in
/// one frame and reporting the result in another (`SimpleEci` and `Gcrs` differ
/// by ~484 arcsec at 2024).
///
/// TODO: `Eci` bound は地心慣性系に限定している。月周回や深宇宙では
/// より general な `Frame` bound が必要になる (別 milestone)。
pub trait HasFrame {
    /// Inertial frame of this state.
    type Frame: arika::frame::Eci;
}

/// State type that provides attitude information (quaternion + angular velocity).
pub trait HasAttitude: HasFrame {
    fn attitude(&self) -> &AttitudeState;

    /// Rotation body → [`HasFrame::Frame`].
    ///
    /// Prefer this over [`AttitudeState::rotation_tagged_as`]: the frame comes
    /// from the state's own type rather than from a caller-supplied parameter.
    fn attitude_to_inertial(&self) -> Rotation<Body, Self::Frame> {
        self.attitude().rotation_tagged_as()
    }

    /// Rotation [`HasFrame::Frame`] → body.
    fn attitude_from_inertial(&self) -> Rotation<Self::Frame, Body> {
        self.attitude()
            .rotation_tagged_as::<Self::Frame>()
            .inverse()
    }
}

/// State type that provides orbital information (position + velocity).
pub trait HasOrbit: HasFrame {
    fn orbit(&self) -> &OrbitalState<Self::Frame>;
}

/// State type that provides translational mass.
///
/// Inertia tensor is held by the dynamics system, not by the state.
pub trait HasMass {
    fn mass(&self) -> f64;
}

// ExternalLoads

/// Acceleration (inertial frame) and torque (body frame) pair.
///
/// Parameterized by the inertial frame `F` (default `SimpleEci`).
/// - acceleration: inertial frame [km/s²] (for translational EOM)
/// - torque: body frame [N·m] (for rotational EOM)
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalLoads<F: frame::Eci = frame::SimpleEci> {
    /// Translational acceleration in inertial frame [km/s²].
    pub acceleration_inertial: Vec3<F>,
    /// Torque in body frame [N·m].
    pub torque_body: Vec3<Body>,
    /// Mass rate [kg/s] (negative for depletion, e.g. propellant consumption).
    pub mass_rate: f64,
}

impl<F: frame::Eci> ExternalLoads<F> {
    pub fn zeros() -> Self {
        Self {
            acceleration_inertial: Vec3::zeros(),
            torque_body: Vec3::zeros(),
            mass_rate: 0.0,
        }
    }

    /// Create an ExternalLoads with only torque (body frame) [N·m].
    pub fn torque(t: Vector3<f64>) -> Self {
        Self {
            acceleration_inertial: Vec3::zeros(),
            torque_body: Vec3::from_raw(t),
            mass_rate: 0.0,
        }
    }

    /// Create an ExternalLoads with only translational acceleration (inertial frame) [km/s²].
    pub fn acceleration(a: Vector3<f64>) -> Self {
        Self {
            acceleration_inertial: Vec3::from_raw(a),
            torque_body: Vec3::zeros(),
            mass_rate: 0.0,
        }
    }
}

impl<F: frame::Eci> Add for ExternalLoads<F> {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self {
            acceleration_inertial: self.acceleration_inertial + rhs.acceleration_inertial,
            torque_body: self.torque_body + rhs.torque_body,
            mass_rate: self.mass_rate + rhs.mass_rate,
        }
    }
}

impl<F: frame::Eci> AddAssign for ExternalLoads<F> {
    fn add_assign(&mut self, rhs: Self) {
        self.acceleration_inertial += rhs.acceleration_inertial;
        self.torque_body += rhs.torque_body;
        self.mass_rate += rhs.mass_rate;
    }
}

/// The force on one panel of a spacecraft's surface.
///
/// What [`Model::eval_with_surface_loads`] reports beside the total, for a
/// caller that shows where a force acts. The model's force is the sum of
/// `force_body`, and its torque the sum of `(point_body - c) × force_body` with
/// the centre of mass `c` of the spacecraft's [`MassPropertiesTable`], which is
/// zero for a spacecraft given an inertia tensor alone.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceLoad {
    /// The panel, as an index into the shape's list of panels.
    pub panel: usize,
    /// Where the force acts [m], from the point that the positions of the panels
    /// are from. The centroid of the part of the panel that is exposed, so it
    /// moves as a shadow does.
    pub point_body: Vec3<Body>,
    /// The force on the spacecraft [N].
    pub force_body: Vec3<Body>,
}

// Unified Model trait

/// A physical model that evaluates external loads on a spacecraft.
///
/// The loads come back in the frame the state is propagated in
/// ([`HasFrame::Frame`]) — there is no separate frame parameter to disagree
/// with it, so a model cannot read a state in one frame and report the result
/// in another.
///
/// Models declare their state requirements via generic bounds:
/// - `impl<S: HasFrame + HasAttitude> Model<S>` — attitude-only (e.g., PD controller)
/// - `impl<S: HasFrame + HasOrbit> Model<S>` — orbit-only (e.g., constant thrust)
/// - `impl<S: HasFrame + HasAttitude + HasOrbit + HasMass> Model<S>` — full state (e.g., thruster)
///
/// A model that carries a frame of its own binds it to the state's with an
/// equality bound, which is where such a bound says something: the model and the
/// state agree. That happens for two reasons.
///
/// - The model needs a *capability* of the frame:
///   `impl<F: EarthFixedTransform, S: HasFrame<Frame = F> + HasOrbit> Model<S>
///   for AtmosphericDrag<F>` resolves geodetic altitude through `F`'s
///   Earth-rotation chain.
/// - The model holds *frame-typed data*: `ConstantThrust<F>` stores its Δv as a
///   `Vec3<F>`, so the burn can only be flown in the frame it was specified in.
///
/// A model whose frame requirement is a property of the frame's axes rather than
/// a capability is written per frame instead. `ConstantThrust` holds its
/// direction fixed for the whole burn, which `Cirs` and `Teme` cannot honour
/// (their axes are of-date), so it implements `Model` for `SimpleEci` and `Gcrs`
/// rather than for every `F: Eci`.
///
/// `eval` must be a pure function with no side effects.
/// All models are evaluated against the same immutable state snapshot;
/// evaluation order must not affect results.
pub trait Model<S: HasFrame>: Send + Sync {
    /// Human-readable name for this model (e.g., "drag", "gravity_gradient").
    fn name(&self) -> &str;

    /// Evaluate the model at the given state and return external loads.
    ///
    /// `epoch` is the absolute time corresponding to integration time `t`.
    /// It is `None` when no initial epoch was provided.
    ///
    /// # The state can be outside the physical domain
    ///
    /// A boundary search re-steps an interval under the mode that held before
    /// the crossing, so it steps past a constraint on purpose: past a
    /// propellant floor, and with a wide enough step to a stage whose mass is
    /// zero or negative. Such a state is handed to every model the system
    /// evaluates. Return loads for it rather than panicking — `F / mass` there
    /// is an infinity, which is a number, and `SpacecraftDynamics` drops the
    /// acceleration it cannot use while keeping the mass rate the search reads
    /// the crossing from. What the bisection needs back from a state it is
    /// about to discard is a value, not a failure.
    fn eval(&self, t: f64, state: &S, epoch: Option<&Epoch>) -> ExternalLoads<S::Frame>;

    /// Take over the centre of mass and the inertia tensor of the spacecraft
    /// that the model is on.
    ///
    /// [`SpacecraftDynamics`](crate::spacecraft::SpacecraftDynamics) calls this
    /// when the model is registered, so that every torque is about the centre of
    /// mass that the equations of motion are about. A model whose torque depends
    /// on either keeps the table and reads it at the mass of the state it
    /// evaluates; one that holds other models passes it on. The default drops it.
    fn set_mass_properties(&mut self, _mass_properties: &MassPropertiesTable) {}

    /// [`eval`](Self::eval), and add the force on each panel to `surface`.
    ///
    /// A model that sums its loads over the panels of a surface implements this
    /// from the same loop as `eval`, so that what is shown of a force is what
    /// the trajectory felt. Panels with no force on them are left out. The
    /// default adds nothing, which is right for every other model.
    ///
    /// Telemetry calls this once per output sample. The right-hand side calls
    /// `eval`, and collects nothing.
    fn eval_with_surface_loads(
        &self,
        t: f64,
        state: &S,
        epoch: Option<&Epoch>,
        _surface: &mut Vec<SurfaceLoad>,
    ) -> ExternalLoads<S::Frame> {
        self.eval(t, state, epoch)
    }

    /// The next time after `t` at which this model's loads change
    /// discontinuously, if the model knows one in advance.
    ///
    /// A model that switches on a schedule — a thruster with burn windows — can
    /// report the next edge so a propagation loop can end its step there. A
    /// solver otherwise samples the loads at stage times of its own choosing,
    /// and a window that opens and closes between two stages contributes
    /// nothing at all.
    ///
    /// The contract matches
    /// [`DynamicalSystem::next_discontinuity_after`](utsuroi::DynamicalSystem::next_discontinuity_after):
    /// a finite time strictly greater than `t`, never `t` itself, and only for
    /// switches whose time is known without integrating. A load that changes
    /// when the trajectory reaches some limit is not one of those.
    ///
    /// The answer is in integration time, like `t`. `epoch` is the absolute time
    /// at `t`, as [`eval`](Self::eval) receives it, so that a model whose
    /// schedule is written in epochs can convert its edges: the system owns
    /// `epoch_0` and the model does not.
    fn next_discontinuity_after(&self, _t: f64, _epoch: Option<&Epoch>) -> Option<f64> {
        None
    }

    /// Evaluate the model for the segment a solver is stepping through.
    ///
    /// The stage on a segment's end has to read the loads that held inside the
    /// segment: a burn window `[a, b)` is over at `b`, but the stage there is
    /// the last one of the step that integrates the window, and RK4 weights it
    /// `1/6`. A model that switches on a schedule answers for
    /// [`segment.start`](EvalSegment::start) — and for
    /// [`segment.start_epoch`](EvalSegment::start_epoch) if its schedule is
    /// written in epochs — however late in the segment `t` falls.
    ///
    /// `t`, `state` and `epoch` still describe the stage, so a model whose
    /// loads vary continuously keeps using them. Only the switch is held.
    ///
    /// The default ignores the segment and forwards to [`eval`](Self::eval),
    /// which is right for every model that has no schedule to hold.
    /// Telemetry keeps calling `eval`, so a breakdown at a window's end reads
    /// the window as over.
    fn eval_in_segment(
        &self,
        _segment: &EvalSegment<'_>,
        t: f64,
        state: &S,
        epoch: Option<&Epoch>,
    ) -> ExternalLoads<S::Frame> {
        self.eval(t, state, epoch)
    }
}

/// The segment a model is being evaluated for, in both time bases.
///
/// `start` and `end` are integration times, as [`Model::eval`] receives `t`.
/// `start_epoch` is the absolute time at `start`, which a system holding
/// `epoch_0` can produce and a model cannot.
#[derive(Debug, Clone, Copy)]
pub struct EvalSegment<'a> {
    /// Integration time the segment starts at.
    pub start: f64,
    /// Integration time the segment ends at.
    pub end: f64,
    /// Absolute time at `start`, or `None` when no initial epoch was given.
    pub start_epoch: Option<&'a Epoch>,
}

impl<'a> EvalSegment<'a> {
    /// The segment `times` spans, with the absolute time at its start.
    pub fn new(times: &SegmentContext, start_epoch: Option<&'a Epoch>) -> Self {
        Self {
            start: times.start,
            end: times.end,
            start_epoch,
        }
    }
}

/// Loads from `model`, for the segment when there is one.
///
/// Every system that holds models evaluates them through this, so the segment
/// reaches the models it holds instead of stopping at the system.
pub(crate) fn eval_maybe_in_segment<S: HasFrame>(
    model: &(impl Model<S> + ?Sized),
    segment: Option<&EvalSegment<'_>>,
    t: f64,
    state: &S,
    epoch: Option<&Epoch>,
) -> ExternalLoads<S::Frame> {
    match segment {
        Some(segment) => model.eval_in_segment(segment, t, state, epoch),
        None => model.eval(t, state, epoch),
    }
}

// Blanket impl so Box<dyn Model<S>> also satisfies Model<S>.
// This allows with_model() to accept both concrete types and boxed trait objects.
impl<S: HasFrame> Model<S> for Box<dyn Model<S>> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn eval(&self, t: f64, state: &S, epoch: Option<&Epoch>) -> ExternalLoads<S::Frame> {
        (**self).eval(t, state, epoch)
    }

    fn set_mass_properties(&mut self, mass_properties: &MassPropertiesTable) {
        (**self).set_mass_properties(mass_properties)
    }

    fn eval_with_surface_loads(
        &self,
        t: f64,
        state: &S,
        epoch: Option<&Epoch>,
        surface: &mut Vec<SurfaceLoad>,
    ) -> ExternalLoads<S::Frame> {
        (**self).eval_with_surface_loads(t, state, epoch, surface)
    }

    fn next_discontinuity_after(&self, t: f64, epoch: Option<&Epoch>) -> Option<f64> {
        (**self).next_discontinuity_after(t, epoch)
    }

    fn eval_in_segment(
        &self,
        segment: &EvalSegment<'_>,
        t: f64,
        state: &S,
        epoch: Option<&Epoch>,
    ) -> ExternalLoads<S::Frame> {
        (**self).eval_in_segment(segment, t, state, epoch)
    }
}

#[cfg(test)]
mod external_loads_tests {
    use super::*;

    fn loads(ax: f64, ay: f64, az: f64, tx: f64, ty: f64, tz: f64, mr: f64) -> ExternalLoads {
        ExternalLoads {
            acceleration_inertial: Vec3::<SimpleEci>::new(ax, ay, az),
            torque_body: Vec3::<Body>::new(tx, ty, tz),
            mass_rate: mr,
        }
    }

    #[test]
    fn add_component_wise() {
        let a = loads(1.0, 2.0, 3.0, 0.1, 0.2, 0.3, -0.5);
        let b = loads(10.0, 20.0, 30.0, 1.0, 2.0, 3.0, -0.3);
        let sum = a + b;
        assert_eq!(
            sum.acceleration_inertial,
            Vec3::<SimpleEci>::new(11.0, 22.0, 33.0)
        );
        assert_eq!(sum.torque_body, Vec3::<Body>::new(1.1, 2.2, 3.3));
        assert!((sum.mass_rate - (-0.8)).abs() < 1e-15);
    }

    #[test]
    fn add_assign_component_wise() {
        let mut a = loads(1.0, 2.0, 3.0, 0.1, 0.2, 0.3, -0.5);
        let b = loads(10.0, 20.0, 30.0, 1.0, 2.0, 3.0, -0.3);
        a += b;
        assert_eq!(
            a.acceleration_inertial,
            Vec3::<SimpleEci>::new(11.0, 22.0, 33.0)
        );
        assert_eq!(a.torque_body, Vec3::<Body>::new(1.1, 2.2, 3.3));
        assert!((a.mass_rate - (-0.8)).abs() < 1e-15);
    }

    #[test]
    fn add_zeros_identity() {
        let w = loads(1.0, 2.0, 3.0, 0.1, 0.2, 0.3, -0.1);
        let sum = w.clone() + ExternalLoads::zeros();
        assert_eq!(sum, w);
    }
}
