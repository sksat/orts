mod coeff;

use core::ops::ControlFlow;

use coeff::*;

use crate::error::{validate_step_size, validate_time_span};
#[allow(unused_imports)]
use crate::math::F64Ext;
use crate::root::{RootOutcome, RootSet, StepRoots};
use crate::sampling::{SampleTimes, offer_samples};
use crate::{
    AdvanceOutcome, DynamicalSystem, IntegrationError, IntegrationOutcome, Integrator, OdeState,
    Tolerances,
};

/// Dormand-Prince 8(5,3) adaptive step-size integrator (DOP853).
///
/// Uses a 12-stage embedded Runge-Kutta pair. The 8th-order solution is
/// propagated (local extrapolation), and the step size is controlled using
/// Hairer, Nørsett & Wanner's (1993) composite norm combining the 5th-order
/// and 3rd-order embedded differences via [`OdeState::error_norm_composite`].
pub struct Dop853;

/// Internal DOP853 candidate computation: stages 2..12 (11 evaluations).
///
/// Returns `(y8, err5, err3, inner)` where:
/// - `y8`: 8th-order solution
/// - `err5`: 5th-order embedded difference `y8 - y5`
/// - `err3`: 3rd-order embedded difference `y8 - y3` (combined with `err5`
///   by [`OdeState::error_norm_composite`] for Hairer's `O(h⁸)` step control)
/// - `inner`: `[k6, ..., k12]`, for the interpolant
///
/// The 13th stage `k13 = f(t + dt, y8)` is *not* computed here. It plays no
/// part in the error estimate, so a rejected candidate never needs it, and an
/// accepted one needs it evaluated at the projected state rather than at the
/// raw candidate.
fn dop853_candidate<S: DynamicalSystem>(
    system: &S,
    t: f64,
    state: &S::State,
    dt: f64,
    k1: &S::State,
) -> (S::State, S::State, S::State, [S::State; 7]) {
    // Stage 2
    let s2 = state.axpy(dt * A21, k1);
    let k2 = system.derivatives(t + C2 * dt, &s2);

    // Stage 3
    let s3 = state.axpy(dt * A31, k1).axpy(dt * A32, &k2);
    let k3 = system.derivatives(t + C3 * dt, &s3);

    // Stage 4
    let s4 = state.axpy(dt * A41, k1).axpy(dt * A43, &k3);
    let k4 = system.derivatives(t + C4 * dt, &s4);

    // Stage 5
    let s5 = state
        .axpy(dt * A51, k1)
        .axpy(dt * A53, &k3)
        .axpy(dt * A54, &k4);
    let k5 = system.derivatives(t + C5 * dt, &s5);

    // Stage 6
    let s6 = state
        .axpy(dt * A61, k1)
        .axpy(dt * A64, &k4)
        .axpy(dt * A65, &k5);
    let k6 = system.derivatives(t + C6 * dt, &s6);

    // Stage 7
    let s7 = state
        .axpy(dt * A71, k1)
        .axpy(dt * A74, &k4)
        .axpy(dt * A75, &k5)
        .axpy(dt * A76, &k6);
    let k7 = system.derivatives(t + C7 * dt, &s7);

    // Stage 8
    let s8 = state
        .axpy(dt * A81, k1)
        .axpy(dt * A84, &k4)
        .axpy(dt * A85, &k5)
        .axpy(dt * A86, &k6)
        .axpy(dt * A87, &k7);
    let k8 = system.derivatives(t + C8 * dt, &s8);

    // Stage 9
    let s9 = state
        .axpy(dt * A91, k1)
        .axpy(dt * A94, &k4)
        .axpy(dt * A95, &k5)
        .axpy(dt * A96, &k6)
        .axpy(dt * A97, &k7)
        .axpy(dt * A98, &k8);
    let k9 = system.derivatives(t + C9 * dt, &s9);

    // Stage 10
    let s10 = state
        .axpy(dt * A101, k1)
        .axpy(dt * A104, &k4)
        .axpy(dt * A105, &k5)
        .axpy(dt * A106, &k6)
        .axpy(dt * A107, &k7)
        .axpy(dt * A108, &k8)
        .axpy(dt * A109, &k9);
    let k10 = system.derivatives(t + C10 * dt, &s10);

    // Stage 11
    let s11 = state
        .axpy(dt * A111, k1)
        .axpy(dt * A114, &k4)
        .axpy(dt * A115, &k5)
        .axpy(dt * A116, &k6)
        .axpy(dt * A117, &k7)
        .axpy(dt * A118, &k8)
        .axpy(dt * A119, &k9)
        .axpy(dt * A1110, &k10);
    let k11 = system.derivatives(t + C11 * dt, &s11);

    // Stage 12
    let s12 = state
        .axpy(dt * A121, k1)
        .axpy(dt * A124, &k4)
        .axpy(dt * A125, &k5)
        .axpy(dt * A126, &k6)
        .axpy(dt * A127, &k7)
        .axpy(dt * A128, &k8)
        .axpy(dt * A129, &k9)
        .axpy(dt * A1210, &k10)
        .axpy(dt * A1211, &k11);
    let k12 = system.derivatives(t + dt, &s12);

    // 8th-order solution (y8)
    let y8 = state
        .axpy(dt * B1, k1)
        .axpy(dt * B6, &k6)
        .axpy(dt * B7, &k7)
        .axpy(dt * B8, &k8)
        .axpy(dt * B9, &k9)
        .axpy(dt * B10, &k10)
        .axpy(dt * B11, &k11)
        .axpy(dt * B12, &k12);

    // Error estimation: the two embedded differences that
    // `error_norm_composite` combines.
    //
    // 5th-order error: dt * (er1*k1 + er6*k6 + ... + er12*k12)
    let err5 = k1
        .scale(ER1)
        .axpy(ER6, &k6)
        .axpy(ER7, &k7)
        .axpy(ER8, &k8)
        .axpy(ER9, &k9)
        .axpy(ER10, &k10)
        .axpy(ER11, &k11)
        .axpy(ER12, &k12)
        .scale(dt);

    // 3rd-order error: y8 - bhh solution
    // bhh solution = y + dt * (bhh1*k1 + bhh2*k9 + bhh3*k12)
    // err3 = y8 - y_bhh = dt*((b1-bhh1)*k1 + b6*k6 + ... - bhh2*k9 - ... + (b12-bhh3)*k12)
    let err3 = k1
        .scale(B1 - BHH1)
        .axpy(B6, &k6)
        .axpy(B7, &k7)
        .axpy(B8, &k8)
        .axpy(B9 - BHH2, &k9)
        .axpy(B10, &k10)
        .axpy(B11, &k11)
        .axpy(B12 - BHH3, &k12)
        .scale(dt);

    (y8, err5, err3, [k6, k7, k8, k9, k10, k11, k12])
}

/// Interpolant over one step.
struct Dense853<'a, Y> {
    start: &'a Y,
    /// The seven terms, lowest first.
    terms: [Y; 7],
    /// `f(t + dt, y8)`, at the raw candidate.
    k13: Y,
}

impl<'a, Y: OdeState> Dense853<'a, Y> {
    /// Four derivative evaluations: `k13` and the three stages of its own.
    fn new<S: DynamicalSystem<State = Y>>(
        system: &S,
        t: f64,
        start: &'a Y,
        dt: f64,
        k1: &Y,
        inner: &[Y; 7],
        y8: &Y,
    ) -> Self {
        let [k6, k7, k8, k9, k10, k11, k12] = inner;
        let k13 = system.derivatives(t + dt, y8);
        let s14 = start
            .axpy(dt * A14_1, k1)
            .axpy(dt * A14_7, k7)
            .axpy(dt * A14_8, k8)
            .axpy(dt * A14_9, k9)
            .axpy(dt * A14_10, k10)
            .axpy(dt * A14_11, k11)
            .axpy(dt * A14_12, k12)
            .axpy(dt * A14_13, &k13);
        let k14 = system.derivatives(t + C14 * dt, &s14);
        let s15 = start
            .axpy(dt * A15_1, k1)
            .axpy(dt * A15_6, k6)
            .axpy(dt * A15_7, k7)
            .axpy(dt * A15_8, k8)
            .axpy(dt * A15_11, k11)
            .axpy(dt * A15_12, k12)
            .axpy(dt * A15_13, &k13)
            .axpy(dt * A15_14, &k14);
        let k15 = system.derivatives(t + C15 * dt, &s15);
        let s16 = start
            .axpy(dt * A16_1, k1)
            .axpy(dt * A16_6, k6)
            .axpy(dt * A16_7, k7)
            .axpy(dt * A16_8, k8)
            .axpy(dt * A16_9, k9)
            .axpy(dt * A16_13, &k13)
            .axpy(dt * A16_14, &k14)
            .axpy(dt * A16_15, &k15);
        let k16 = system.derivatives(t + C16 * dt, &s16);

        let delta = y8.axpy(-1.0, start);
        let high = D.map(|row| {
            let stages = [k6, k7, k8, k9, k10, k11, k12, &k13, &k14, &k15, &k16];
            stages
                .into_iter()
                .zip(&row[1..])
                .fold(k1.scale(dt * row[0]), |sum, (k, d)| sum.axpy(dt * d, k))
        });
        let [t4, t5, t6, t7] = high;
        let terms = [
            delta.clone(),
            k1.scale(dt).axpy(-1.0, &delta),
            delta.scale(2.0).axpy(-dt, &k13).axpy(-dt, k1),
            t4,
            t5,
            t6,
            t7,
        ];
        Self { start, terms, k13 }
    }

    /// The state at fraction `x` of the step.
    fn at(&self, x: f64) -> Y {
        // `y = start + x (t1 + (1 - x) (t2 + x (t3 + (1 - x) (...))))`, summed
        // with the product of the factors in front of each term.
        let mut y = self.start.clone();
        let mut weight = 1.0;
        for (i, term) in self.terms.iter().enumerate() {
            weight *= if i % 2 == 0 { x } else { 1.0 - x };
            y = y.axpy(weight, term);
        }
        y
    }
}

/// [`dop853_candidate`] plus the FSAL stage `k13 = f(t + dt, y8)`, evaluated
/// at the raw candidate.
///
/// The adaptive stepper does not use this: it evaluates the next first stage
/// at the *projected* state instead. This backs [`Dop853::step_full`], whose
/// published contract returns `(y8, err5, k13)`.
fn dop853_step_with_fsal<S: DynamicalSystem>(
    system: &S,
    t: f64,
    state: &S::State,
    dt: f64,
    k1: &S::State,
) -> (S::State, S::State, S::State) {
    let (y8, err5, _err3, _) = dop853_candidate(system, t, state, dt, k1);
    let k13 = system.derivatives(t + dt, &y8);
    (y8, err5, k13)
}

impl Integrator for Dop853 {
    fn step_unprojected<S: DynamicalSystem>(
        &self,
        system: &S,
        t: f64,
        state: &S::State,
        dt: f64,
    ) -> S::State {
        let k1 = system.derivatives(t, state);
        let (y8, _, _, _) = dop853_candidate(system, t, state, dt, &k1);
        y8
    }
}

/// Stateful adaptive stepper for DOP853.
///
/// Created via [`Dop853::stepper`]. Callers repeatedly call
/// [`advance_to`](AdaptiveStepper853::advance_to) to advance to successive
/// target times.
pub struct AdaptiveStepper853<'a, S: DynamicalSystem> {
    system: &'a S,
    state: S::State,
    t: f64,
    dt: f64,
    /// Cached first-stage derivative. `None` means "not known at the current
    /// state": the next step evaluates it. DOP853's FSAL stage
    /// `k13 = f(t + h, y_next)` is exactly that evaluation, so accepting a
    /// step simply leaves this `None` and the next step performs it — at the
    /// projected state, and only if there is a next step.
    k1: Option<S::State>,
    tol: Tolerances,
    /// Minimum step size below which integration fails.
    pub dt_min: f64,
    /// Whether the state this stepper starts from has already been checked
    /// for events.
    ///
    /// [`advance_to`](Self::advance_to) asks the predicate about the state it
    /// starts from, because a level-triggered event can already hold there. A
    /// propagation loop that splits its span at known boundaries hands each
    /// segment the state the previous segment ended on, and has already asked
    /// about it after that segment's last accepted step; asking again calls the
    /// predicate twice for one `(t, state)`, which a predicate counting its own
    /// calls would answer differently. Set through
    /// [`from_checked_state`](Self::from_checked_state).
    start_is_checked: bool,
    /// See [`sample_every`](Self::sample_every).
    sample_interval: Option<f64>,
}

impl<'a, S: DynamicalSystem> AdaptiveStepper853<'a, S> {
    /// Skip the event check on the state this stepper starts from.
    ///
    /// For a segment that continues where the previous one ended: the caller
    /// has asked its predicate about that state already. Checks after accepted
    /// steps are unaffected.
    pub fn from_checked_state(mut self) -> Self {
        self.start_is_checked = true;
        self
    }

    /// Also offer the states inside each step to the callback and the
    /// predicate, at every multiple of `interval` of the simulation time.
    ///
    /// The two are otherwise called at the ends of the accepted steps only, so
    /// what begins and ends inside one step is passed over, and how wide a step
    /// is follows from the tolerance. With this, a condition that holds for
    /// longer than `interval` is always seen. The states come from the solver's
    /// interpolant (7th order; three more derivative evaluations for a step that
    /// holds a sample), and are projected like the end of a step. They come in
    /// time order with the ends of the steps, and each gets the callback first
    /// and then the predicate.
    ///
    /// The steps taken stay the same. Where the predicate breaks on a state
    /// inside a step, the stepper stops there: that state and its time are what
    /// [`state`](Self::state) and [`t`](Self::t) then return.
    ///
    /// The multiples are counted from `t = 0`, so cutting a span into several
    /// targets does not move them. [`advance_to`](Self::advance_to) and
    /// [`advance_to_roots`](Self::advance_to_roots) return
    /// [`IntegrationError::InvalidStepSize`] for an `interval` that is not
    /// positive and finite.
    pub fn sample_every(mut self, interval: f64) -> Self {
        self.sample_interval = Some(interval);
        self
    }

    /// The sample times inside `(self.t, t_end)`, or `None` where there are none.
    fn sample_times(&self, t_end: f64) -> Option<SampleTimes> {
        let times = SampleTimes::new(self.sample_interval?, self.t, t_end);
        (!times.is_empty()).then_some(times)
    }

    /// Advance adaptively to `t_target`.
    ///
    /// - For a target that advances, `event_check` runs first on the state the
    ///   stepper currently holds, before any step. A level-triggered event can
    ///   already hold there, and reporting it after a step would name a state
    ///   the predicate itself rejects. Terminating there leaves the stepper
    ///   where it was and calls no callback, since the callback reports
    ///   accepted steps and none was taken. A later `advance_to` therefore
    ///   re-evaluates the state it stopped at: for a predicate that only reads
    ///   the state that is the same answer, but one carrying its own counters
    ///   sees the endpoint twice. A target the stepper has already reached
    ///   takes no step, so it asks nothing and reports `Reached`.
    /// - Each accepted step calls `callback(t, &state)`.
    /// - If `event_check` returns `Break(reason)`, returns `Event { reason }`.
    /// - On success returns `Reached` with internal state updated to `t_target`.
    pub fn advance_to<F, E, B>(
        &mut self,
        t_target: f64,
        mut callback: F,
        event_check: E,
    ) -> Result<AdvanceOutcome<B>, IntegrationError>
    where
        F: FnMut(f64, &S::State),
        E: Fn(f64, &S::State) -> ControlFlow<B>,
    {
        self.tol.validate()?;
        validate_step_size(self.dt)?;
        if let Some(interval) = self.sample_interval {
            validate_step_size(interval)?;
        }
        // Without this, a NaN or backward `t_target` makes `while self.t <
        // t_target` false on the first test and the stepper reports Reached
        // while sitting at its old time.
        validate_time_span(self.t, t_target)?;

        // The predicate is asked about the state the stepper holds, before
        // any step. A level-triggered event — "below the surface", "past this
        // altitude" — can already hold here, and stepping first reports it one
        // step late with a state the caller's own predicate calls invalid.
        // Only for a target that advances: `advance_to(self.t, ..)` takes no
        // step, so it reports nothing and asks nothing.
        if !self.start_is_checked
            && self.t < t_target
            && let ControlFlow::Break(reason) = event_check(self.t, &self.state)
        {
            return Ok(AdvanceOutcome::Event { reason });
        }

        while self.t < t_target {
            let h = self.dt.min(t_target - self.t);
            // `h > 0` holds, but for large `|self.t|` it can still be below
            // the spacing of representable f64 values around `self.t`.
            if self.t + h == self.t {
                return Err(IntegrationError::TimeStagnated { t: self.t, dt: h });
            }

            let k1 = match self.k1.take() {
                Some(k1) => k1,
                None => self.system.derivatives(self.t, &self.state),
            };
            let (y8, err5, err3, inner) =
                dop853_candidate(self.system, self.t, &self.state, h, &k1);

            // NaN/Inf check
            if !y8.is_finite() {
                return Err(IntegrationError::NonFiniteState { t: self.t + h });
            }

            // Accept/reject is decided on the raw candidate: the error vectors
            // belong to it, and comparing them against a projected state would
            // mix two different solutions.
            let err = self
                .state
                .error_norm_composite(&y8, &err5, &err3, &self.tol);
            // A NaN norm compares false against both the accept threshold and
            // the `dt_min` floor below, so without this guard the same step is
            // retried forever. `+Inf` is deliberately *not* rejected: it
            // shrinks the step (`Inf.powf(-ORDER_EXP) == 0` clamps to
            // `MIN_FACTOR`) and so either recovers or terminates via
            // `StepSizeTooSmall`.
            if err.is_nan() {
                return Err(IntegrationError::IndeterminateErrorNorm { t: self.t });
            }

            if err <= 1.0 {
                // Accept step
                let t_next = self.t + h;
                let mut k13 = None;
                // Before the end of the step is projected: a predicate that
                // breaks inside the step stops the walk short of it.
                if let Some(times) = self.sample_times(t_next) {
                    let (t0, start) = (self.t, &self.state);
                    let dense = Dense853::new(self.system, t0, start, h, &k1, &inner, &y8);
                    let state_at = |t: f64| dense.at((t - t0) / h);
                    if let Some((t, state, reason)) =
                        offer_samples(times, state_at, &mut callback, &event_check)?
                    {
                        self.state = state;
                        self.t = t;
                        return Ok(AdvanceOutcome::Event { reason });
                    }
                    k13 = Some(dense.k13);
                }
                let mut y = y8;
                // FSAL stage 13 is `f(t_next, y)`, which is exactly what the
                // next step's first stage evaluates: the cache stays empty and
                // the next step does it, at the projected state. Only sampling
                // evaluates it here, and then the cache keeps it.
                let projection = y.project(t_next);
                // A projection can also produce non-finite values (a division
                // by a zero norm, say); the raw check above cannot see that.
                if !y.is_finite() {
                    return Err(IntegrationError::NonFiniteState { t: t_next });
                }
                if !projection.changed() {
                    self.k1 = k13;
                }
                self.state = y;
                self.t = t_next;

                callback(self.t, &self.state);

                if let ControlFlow::Break(reason) = event_check(self.t, &self.state) {
                    return Ok(AdvanceOutcome::Event { reason });
                }

                // Grow step size (8th-order exponent)
                let factor = if err < 1e-15 {
                    MAX_FACTOR
                } else {
                    (SAFETY * err.powf(-ORDER_EXP)).clamp(MIN_FACTOR, MAX_FACTOR)
                };
                self.dt = h * factor;
            } else {
                // Reject step, shrink
                let factor = (SAFETY * err.powf(-ORDER_EXP)).clamp(MIN_FACTOR, 1.0);
                self.dt = h * factor;
                // The state did not move, so the first-stage derivative is
                // still the one for the retry.
                self.k1 = Some(k1);

                if self.dt < self.dt_min {
                    return Err(IntegrationError::StepSizeTooSmall {
                        t: self.t,
                        dt: self.dt,
                    });
                }
            }
        }

        Ok(AdvanceOutcome::Reached)
    }

    /// Advance to `t_target`, stopping at the first boundary a
    /// [`RootEvent`](crate::RootEvent) in `roots` describes.
    ///
    /// Each accepted step is examined on its raw candidate `y8`, before the
    /// projection: if an event changed sign over it, bisection re-steps from
    /// the step's own start with the same first-stage derivative until the
    /// bracket is narrower than
    /// [`RootSearch::t_tolerance`](crate::RootSearch::t_tolerance), and the
    /// state at the boundary is what the stepper commits. Neither the trials
    /// nor the state a root stopped at reach the callback, which sees ordinary
    /// committed steps only: a boundary state is not final until the caller has
    /// handled the root, so it reads that one from the stepper.
    ///
    /// The trials cannot move the step size: it is grown or shrunk from the
    /// error of the step that was accepted, exactly as in
    /// [`advance_to`](Self::advance_to).
    ///
    /// Reaching a boundary ends the walk whether or not the event is terminal:
    /// `terminal` in the outcome says what the events asked for, and a caller
    /// that resumes takes its next step from the boundary. The guards in
    /// `roots` are what keep that step from reporting the departure as a new
    /// crossing, so the same set has to be passed back.
    ///
    /// `event_check` is the one [`advance_to`](Self::advance_to) takes, and it
    /// is asked in the same places: about the state the walk starts from, and
    /// about each ordinary step it commits. A boundary is not one of those
    /// places — that state is the caller's to handle — so a caller whose
    /// condition can hold there asks it again once it has.
    ///
    /// A value that is already zero at the state the stepper starts from is the
    /// "before" of the first step, and that step reports a root as soon as the
    /// value leaves zero toward the side the event counts. What stops a
    /// resumption from reporting the root it is standing on is
    /// [`RootGuard`](crate::RootGuard), which the same `roots` carries: the step
    /// starting at that root's own time does not report that event again.
    pub fn advance_to_roots<F, E, B>(
        &mut self,
        t_target: f64,
        mut callback: F,
        event_check: E,
        roots: &mut RootSet<'_, S::State>,
    ) -> Result<RootOutcome<B>, IntegrationError>
    where
        F: FnMut(f64, &S::State),
        E: Fn(f64, &S::State) -> ControlFlow<B>,
    {
        self.tol.validate()?;
        validate_step_size(self.dt)?;
        if let Some(interval) = self.sample_interval {
            validate_step_size(interval)?;
        }
        validate_time_span(self.t, t_target)?;
        // The same question `advance_to` asks before it steps, for the same
        // reason: a level-triggered event can already hold on the state the
        // stepper holds, and stepping first would report it one step late.
        // Asked before the set reads its values, so a walk that stops here
        // leaves the guards and the roots of the last walk alone.
        if !self.start_is_checked
            && self.t < t_target
            && let ControlFlow::Break(reason) = event_check(self.t, &self.state)
        {
            return Ok(RootOutcome::Event { reason });
        }
        roots.begin(self.t, &self.state)?;

        while self.t < t_target {
            let h = self.dt.min(t_target - self.t);
            if self.t + h == self.t {
                return Err(IntegrationError::TimeStagnated { t: self.t, dt: h });
            }

            let k1 = match self.k1.take() {
                Some(k1) => k1,
                None => self.system.derivatives(self.t, &self.state),
            };
            let (y8, err5, err3, inner) =
                dop853_candidate(self.system, self.t, &self.state, h, &k1);

            if !y8.is_finite() {
                return Err(IntegrationError::NonFiniteState { t: self.t + h });
            }

            let err = self
                .state
                .error_norm_composite(&y8, &err5, &err3, &self.tol);
            if err.is_nan() {
                return Err(IntegrationError::IndeterminateErrorNorm { t: self.t });
            }

            if err <= 1.0 {
                let t_next = self.t + h;
                let located = {
                    let system = self.system;
                    let start = &self.state;
                    let tol = &self.tol;
                    let t0 = self.t;
                    // Every trial starts from the state this step started from,
                    // so it reuses that step's first stage rather than
                    // re-evaluating the derivative there.
                    let raw_step = |width: f64| {
                        let (y, err5, err3, _) = dop853_candidate(system, t0, start, width, &k1);
                        if !y.is_finite() {
                            return Err(IntegrationError::NonFiniteState { t: t0 + width });
                        }
                        let err = start.error_norm_composite(&y, &err5, &err3, tol);
                        if err.is_nan() {
                            return Err(IntegrationError::IndeterminateErrorNorm { t: t0 });
                        }
                        if err > 1.0 {
                            return Err(IntegrationError::RootTrialRejected {
                                t: t0,
                                h: width,
                                err,
                            });
                        }
                        Ok(y)
                    };
                    roots.scan_step(t0, h, &y8, raw_step)?
                };

                // Before the end of the step is projected: a predicate that
                // breaks inside the step stops the walk short of it.
                let t_located = match &located {
                    StepRoots::None => t_next,
                    StepRoots::Found { t, .. } => *t,
                };
                let mut k13 = None;
                if let Some(times) = self.sample_times(t_located) {
                    let (t0, start) = (self.t, &self.state);
                    // The whole step's interpolant, also where a root cut the
                    // step short: it was accepted, and the root lies inside it.
                    let dense = Dense853::new(self.system, t0, start, h, &k1, &inner, &y8);
                    let state_at = |t: f64| dense.at((t - t0) / h);
                    match offer_samples(times, state_at, &mut callback, &event_check) {
                        Ok(None) => {}
                        // The walk stops before a root the search may have
                        // found, so that one is not reached.
                        Ok(Some((t, state, reason))) => {
                            roots.discard_hits();
                            roots.check(t, &state)?;
                            self.state = state;
                            self.t = t;
                            roots.apply(self.t, &self.state);
                            return Ok(RootOutcome::Event { reason });
                        }
                        Err(e) => {
                            roots.discard_hits();
                            return Err(e);
                        }
                    }
                    k13 = Some(dense.k13);
                }

                let (mut y, t_committed, outcome) = match located {
                    StepRoots::None => (y8, t_next, None),
                    StepRoots::Found {
                        t,
                        state,
                        bracket,
                        terminal,
                    } => (
                        state,
                        t,
                        Some(RootOutcome::Roots {
                            t,
                            bracket,
                            terminal,
                        }),
                    ),
                };
                // The cache stays empty unless sampling evaluates stage 13,
                // `f(t_next, y8)`: the next step evaluates it for itself at the
                // projected state.
                let projection = y.project(t_committed);
                if !y.is_finite() {
                    roots.discard_hits();
                    return Err(IntegrationError::NonFiniteState { t: t_committed });
                }
                // Read before the stepper moves: a projection can put a root
                // value out of range that the raw candidate had in range, and a
                // walk that fails must leave the caller on the last state it
                // accepted.
                roots.check(t_committed, &y)?;
                if outcome.is_none() && !projection.changed() {
                    self.k1 = k13;
                }
                self.state = y;
                self.t = t_committed;
                roots.apply(self.t, &self.state);

                // A state the walk stopped at a boundary is not the final one:
                // the caller updates the mode it just crossed into, and corrects
                // whatever the overshoot took, before anything records it. So the
                // callback runs for ordinary steps only, and a caller handling a
                // root reads the state from the stepper.
                if outcome.is_none() {
                    callback(self.t, &self.state);
                    if let ControlFlow::Break(reason) = event_check(self.t, &self.state) {
                        return Ok(RootOutcome::Event { reason });
                    }
                }

                // From the error of the step that was accepted, whether or not a
                // root cut it short: the trials never touch this, and a walk
                // resumed from a boundary starts with the size the full step
                // earned.
                let factor = if err < 1e-15 {
                    MAX_FACTOR
                } else {
                    (SAFETY * err.powf(-ORDER_EXP)).clamp(MIN_FACTOR, MAX_FACTOR)
                };
                self.dt = h * factor;

                if let Some(outcome) = outcome {
                    return Ok(outcome);
                }
            } else {
                let factor = (SAFETY * err.powf(-ORDER_EXP)).clamp(MIN_FACTOR, 1.0);
                self.dt = h * factor;
                self.k1 = Some(k1);

                if self.dt < self.dt_min {
                    return Err(IntegrationError::StepSizeTooSmall {
                        t: self.t,
                        dt: self.dt,
                    });
                }
            }
        }

        Ok(RootOutcome::Reached)
    }

    /// Current state.
    pub fn state(&self) -> &S::State {
        &self.state
    }

    /// Current time.
    pub fn t(&self) -> f64 {
        self.t
    }

    /// Current adaptive step size.
    pub fn dt(&self) -> f64 {
        self.dt
    }

    /// Consume the stepper and return the final state.
    pub fn into_state(self) -> S::State {
        self.state
    }
}

impl Dop853 {
    /// Create an [`AdaptiveStepper853`] for the given system and initial conditions.
    pub fn stepper<'a, S: DynamicalSystem>(
        &self,
        system: &'a S,
        initial: S::State,
        t0: f64,
        dt: f64,
        tol: Tolerances,
    ) -> AdaptiveStepper853<'a, S> {
        let dt_min = 1e-12 * (dt * 100.0).abs().max(1.0);
        AdaptiveStepper853 {
            system,
            state: initial,
            t: t0,
            dt,
            // Evaluated by the first step rather than here, so a stepper that
            // never advances costs nothing.
            k1: None,
            tol,
            dt_min,
            start_is_checked: false,
            sample_interval: None,
        }
    }

    /// Perform a single DOP853 step with full output.
    ///
    /// Returns `(y8, error, k13)` where:
    /// - `y8`: the raw 8th-order candidate, **not projected**
    /// - `error`: error estimate, belonging to that raw candidate
    /// - `k13`: 13th-stage derivative, `f(t + dt, y8)`
    ///
    /// This is the low-level building block for a caller running its own
    /// step-size control, so it stops short of the projection: `error` pairs
    /// with the raw candidate, and mixing it with a projected state is
    /// inconsistent. A caller that accepts the step owes the state its
    /// [`OdeState::project`] call, and may reuse `k13` as the next first stage
    /// only while that projection reports [`Projection::Unchanged`]
    /// (`Projection::Changed` means `k13` was evaluated at a state that no
    /// longer exists). [`Integrator::step`] and [`AdaptiveStepper853`] do this
    /// for you — the stepper re-evaluates the first stage at the projected
    /// state instead of carrying `k13` over.
    ///
    /// [`Projection::Unchanged`]: crate::Projection::Unchanged
    pub fn step_full<S: DynamicalSystem>(
        &self,
        system: &S,
        t: f64,
        state: &S::State,
        dt: f64,
    ) -> (S::State, S::State, S::State) {
        let k1 = system.derivatives(t, state);
        dop853_step_with_fsal(system, t, state, dt, &k1)
    }

    /// Integrate adaptively with event detection and NaN/Inf checking.
    #[allow(clippy::too_many_arguments)]
    pub fn integrate_adaptive_with_events<S, F, E, B>(
        &self,
        system: &S,
        initial: S::State,
        t0: f64,
        t_end: f64,
        dt_initial: f64,
        tol: &Tolerances,
        callback: F,
        event_check: E,
    ) -> IntegrationOutcome<S::State, B>
    where
        S: DynamicalSystem,
        F: FnMut(f64, &S::State),
        E: Fn(f64, &S::State) -> ControlFlow<B>,
    {
        let mut stepper =
            self.stepper(system, initial, t0, dt_initial.min(t_end - t0), tol.clone());
        stepper.dt_min = 1e-12 * (t_end - t0).abs().max(1.0);

        match stepper.advance_to(t_end, callback, event_check) {
            Ok(AdvanceOutcome::Reached) => IntegrationOutcome::Completed(stepper.into_state()),
            Ok(AdvanceOutcome::Event { reason }) => {
                let t = stepper.t();
                IntegrationOutcome::Terminated {
                    state: stepper.into_state(),
                    t,
                    reason,
                }
            }
            Err(e) => IntegrationOutcome::Error(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::ops::ControlFlow;

    use nalgebra::vector;

    use crate::test_systems::*;
    use crate::{IntegrationError, IntegrationOutcome, Integrator, State, Tolerances};

    use super::*;

    // Single step tests

    #[test]
    fn step_uniform_motion_exact() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let state = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let (y8, _error, _k13) = Dop853.step_full(&system, 0.0, &state, 1.0);
        let eps = 1e-12;
        assert!((y8.y().x - 1.0).abs() < eps, "y8 pos: {}", y8.y().x);
        assert!((y8.dy().x - 1.0).abs() < eps, "y8 vel: {}", y8.dy().x);
    }

    #[test]
    fn step_constant_acceleration_exact() {
        let system = ConstantAcceleration {
            acceleration: vector![0.0, -9.8, 0.0],
        };
        let state = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![10.0, 20.0, 0.0]);
        let dt = 1.0;
        let (y8, _error, _k13) = Dop853.step_full(&system, 0.0, &state, dt);

        let expected_px = 10.0;
        let expected_py = 20.0 + 0.5 * (-9.8) * 1.0;
        let expected_vy = 20.0 + (-9.8) * 1.0;

        let eps = 1e-12;
        assert!((y8.y().x - expected_px).abs() < eps);
        assert!((y8.y().y - expected_py).abs() < eps);
        assert!((y8.dy().y - expected_vy).abs() < eps);
    }

    #[test]
    fn step_error_estimate_reasonable() {
        let system = HarmonicOscillator;
        let state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let dt = 0.5;
        let (y8, error, _k13) = Dop853.step_full(&system, 0.0, &state, dt);

        let analytical_x = dt.cos();
        let actual_err = (y8.y().x - analytical_x).abs();
        let estimated_err = error.y().x.abs();

        assert!(actual_err > 0.0, "Actual error should be nonzero");
        assert!(estimated_err > 0.0, "Estimated error should be nonzero");

        // Error estimate should be a reasonable predictor
        let ratio = actual_err / estimated_err;
        assert!(
            ratio > 1e-4 && ratio < 1e4,
            "Error estimate ratio: actual={actual_err:.2e}, estimated={estimated_err:.2e}, ratio={ratio:.2}"
        );
    }

    #[test]
    fn step_fsal_property() {
        let system = HarmonicOscillator;
        let state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let dt = 0.1;
        let (y8, _error, k13) = Dop853.step_full(&system, 0.0, &state, dt);

        let k1_next = system.derivatives(dt, &y8);

        let eps = 1e-14;
        assert!(
            (k13.y() - k1_next.y()).magnitude() < eps,
            "FSAL velocity mismatch: {:?} vs {:?}",
            k13.y(),
            k1_next.y()
        );
        assert!(
            (k13.dy() - k1_next.dy()).magnitude() < eps,
            "FSAL acceleration mismatch: {:?} vs {:?}",
            k13.dy(),
            k1_next.dy()
        );
    }

    #[test]
    fn step_local_truncation_order() {
        // For an 8th-order method, local truncation error ~ O(h^9)
        // Halving h should reduce error by ~2^9 = 512
        // Use larger step sizes to avoid machine-precision floor
        let system = HarmonicOscillator;
        let state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);

        let dt1 = 0.5;
        let dt2 = 0.25;

        let (y8_coarse, _, _) = Dop853.step_full(&system, 0.0, &state, dt1);
        let (y8_fine, _, _) = Dop853.step_full(&system, 0.0, &state, dt2);

        let err_coarse = (y8_coarse.y().x - dt1.cos()).abs();
        let err_fine = (y8_fine.y().x - dt2.cos()).abs();

        let ratio = err_coarse / err_fine;
        // Expected ~512 for 9th-order local truncation
        assert!(
            ratio > 200.0 && ratio < 1500.0,
            "Local truncation order ratio = {ratio:.2}, expected ~512 (err_coarse={err_coarse:.2e}, err_fine={err_fine:.2e})"
        );
    }

    // Fixed-step integration tests

    #[test]
    fn integrate_uniform_motion() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let initial = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let final_state = Dop853.integrate(&system, initial, 0.0, 1.0, 0.1, |_, _| {});
        assert!((final_state.y().x - 1.0).abs() < 1e-12);
    }

    #[test]
    fn integrate_harmonic_full_period() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let dt = 0.01;
        let final_state = Dop853.integrate(&system, initial, 0.0, t_end, dt, |_, _| {});

        // 8th-order should be extremely accurate even with dt=0.01
        let eps = 1e-13;
        assert!(
            (final_state.y().x - 1.0).abs() < eps,
            "After full period, x should be ~1.0, got {} (err={:.2e})",
            final_state.y().x,
            (final_state.y().x - 1.0).abs()
        );
        assert!(
            final_state.dy().x.abs() < eps,
            "After full period, vx should be ~0.0, got {} (err={:.2e})",
            final_state.dy().x,
            final_state.dy().x.abs()
        );
    }

    #[test]
    fn integrate_8th_order_convergence() {
        // Global error ~ O(h^8): halving h should reduce error by ~2^8 = 256
        // Use larger step sizes to stay above machine precision floor
        fn harmonic_error(dt: f64, steps: usize) -> f64 {
            let system = HarmonicOscillator;
            let mut state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
            let mut t = 0.0;
            for _ in 0..steps {
                let (y8, _, _) = Dop853.step_full(&system, t, &state, dt);
                state = y8;
                t += dt;
            }
            let x_error = (state.y().x - t.cos()).abs();
            let v_error = (state.dy().x + t.sin()).abs();
            x_error.max(v_error)
        }

        let err_coarse = harmonic_error(0.5, 20);
        let err_fine = harmonic_error(0.25, 40);

        let ratio = err_coarse / err_fine;
        // Expected ~256 for 8th-order global convergence
        assert!(
            ratio > 100.0 && ratio < 700.0,
            "DOP853 global convergence ratio = {ratio:.2}, expected ~256 (err_coarse={err_coarse:.2e}, err_fine={err_fine:.2e})"
        );
    }

    // Adaptive integration tests

    #[test]
    fn adaptive_completes_normally() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let initial = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let tol = Tolerances::default();
        let outcome: IntegrationOutcome<State<3, 2>, ()> = Dop853.integrate_adaptive_with_events(
            &system,
            initial,
            0.0,
            1.0,
            0.1,
            &tol,
            |_t, _state| {},
            |_t, _state| ControlFlow::Continue(()),
        );
        match outcome {
            IntegrationOutcome::Completed(state) => {
                assert!(
                    (state.y().x - 1.0).abs() < 1e-8,
                    "Expected position ~1.0, got {}",
                    state.y().x
                );
            }
            other => panic!("Expected Completed, got {other:?}"),
        }
    }

    #[test]
    fn adaptive_harmonic_full_period() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<3, 2>, ()> = Dop853.integrate_adaptive_with_events(
            &system,
            initial,
            0.0,
            t_end,
            0.1,
            &tol,
            |_t, _state| {},
            |_t, _state| ControlFlow::Continue(()),
        );
        match outcome {
            IntegrationOutcome::Completed(state) => {
                let eps = 1e-6;
                assert!(
                    (state.y().x - 1.0).abs() < eps,
                    "After full period, x={} (err={:.2e})",
                    state.y().x,
                    (state.y().x - 1.0).abs()
                );
                assert!(
                    state.dy().x.abs() < eps,
                    "After full period, vx={} (err={:.2e})",
                    state.dy().x,
                    state.dy().x.abs()
                );
            }
            other => panic!("Expected Completed, got {other:?}"),
        }
    }

    #[test]
    fn adaptive_energy_conservation() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let initial_energy = 0.5 * (initial.dy().norm_squared() + initial.y().norm_squared());
        let mut max_energy_drift: f64 = 0.0;

        let t_end = 2.0 * std::f64::consts::PI;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<3, 2>, ()> = Dop853.integrate_adaptive_with_events(
            &system,
            initial,
            0.0,
            t_end,
            0.1,
            &tol,
            |_t, state| {
                let energy = 0.5 * (state.dy().norm_squared() + state.y().norm_squared());
                let drift = (energy - initial_energy).abs();
                max_energy_drift = max_energy_drift.max(drift);
            },
            |_t, _state| ControlFlow::Continue(()),
        );
        assert!(matches!(outcome, IntegrationOutcome::Completed(_)));
        assert!(
            max_energy_drift < 1e-7,
            "Energy drift {max_energy_drift:.2e} too large"
        );
    }

    #[test]
    fn adaptive_lands_on_t_end() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 1.234;
        let tol = Tolerances::default();
        let mut last_t = 0.0;
        let outcome: IntegrationOutcome<State<3, 2>, ()> = Dop853.integrate_adaptive_with_events(
            &system,
            initial,
            0.0,
            t_end,
            0.1,
            &tol,
            |t, _state| {
                last_t = t;
            },
            |_t, _state| ControlFlow::Continue(()),
        );
        assert!(matches!(outcome, IntegrationOutcome::Completed(_)));
        assert!(
            (last_t - t_end).abs() < 1e-12,
            "Last callback t={last_t}, expected t_end={t_end}"
        );
    }

    #[test]
    fn adaptive_terminates_on_event() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let initial = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let tol = Tolerances::default();
        let outcome = Dop853.integrate_adaptive_with_events(
            &system,
            initial,
            0.0,
            10.0,
            0.1,
            &tol,
            |_t, _state| {},
            |_t, state| {
                if state.y().x > 0.5 {
                    ControlFlow::Break("crossed threshold")
                } else {
                    ControlFlow::Continue(())
                }
            },
        );
        match outcome {
            IntegrationOutcome::Terminated { t, reason, .. } => {
                assert!(t < 10.0);
                assert!(
                    t > 0.4 && t < 1.5,
                    "Expected termination near 0.5, got t={t}"
                );
                assert_eq!(reason, "crossed threshold");
            }
            other => panic!("Expected Terminated, got {other:?}"),
        }
    }

    #[test]
    fn adaptive_detects_nan() {
        use crate::DynamicalSystem;

        struct ExplodingSystem;
        impl DynamicalSystem for ExplodingSystem {
            type State = State<3, 2>;
            fn derivatives(&self, t: f64, state: &State<3, 2>) -> State<3, 2> {
                let accel = if t > 0.3 {
                    vector![f64::INFINITY, 0.0, 0.0]
                } else {
                    vector![0.0, 0.0, 0.0]
                };
                State::<3, 2>::from_derivative(*state.dy(), accel)
            }
        }

        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let tol = Tolerances::default();
        let outcome: IntegrationOutcome<State<3, 2>, ()> = Dop853.integrate_adaptive_with_events(
            &ExplodingSystem,
            initial,
            0.0,
            10.0,
            0.1,
            &tol,
            |_t, _state| {},
            |_t, _state| ControlFlow::Continue(()),
        );
        match outcome {
            IntegrationOutcome::Error(IntegrationError::NonFiniteState { t }) => {
                assert!(t > 0.3, "NaN detected at t={t}, expected after 0.3");
            }
            other => panic!("Expected NonFiniteState error, got {other:?}"),
        }
    }

    #[test]
    fn adaptive_detects_step_too_small() {
        use crate::DynamicalSystem;

        struct VeryStiffSystem;
        impl DynamicalSystem for VeryStiffSystem {
            type State = State<3, 2>;
            fn derivatives(&self, _t: f64, state: &State<3, 2>) -> State<3, 2> {
                // ω = 1e13 rad/s ⇒ ω · dt_min = 1e13 · 1e-11 = 100 ≫ 1, so even
                // an 8th-order method cannot resolve the oscillation above dt_min.
                State::<3, 2>::from_derivative(*state.dy(), -1e26 * state.y())
            }
        }

        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let tol = Tolerances {
            atol: 1e-12,
            rtol: 1e-12,
        };
        let outcome: IntegrationOutcome<State<3, 2>, ()> = Dop853.integrate_adaptive_with_events(
            &VeryStiffSystem,
            initial,
            0.0,
            10.0,
            1.0,
            &tol,
            |_t, _state| {},
            |_t, _state| ControlFlow::Continue(()),
        );
        assert!(
            matches!(
                outcome,
                IntegrationOutcome::Error(IntegrationError::StepSizeTooSmall { .. })
            ),
            "Expected StepSizeTooSmall, got {outcome:?}"
        );
    }

    /// Issue #410: with Hairer's composite norm (O(h⁸)), tightening tolerance
    /// by 100× increases accepted steps by ~100^(1/8) ≈ 1.78× (rather than
    /// ~100^(1/6) ≈ 2.15× with err5 alone) while keeping accuracy within tol.
    #[test]
    fn composite_norm_scales_steps_at_eighth_order() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 1.0, 0.0]);
        let period = 2.0 * core::f64::consts::PI;

        let mut counts = Vec::new();
        for &t_val in &[1e-6, 1e-8, 1e-10, 1e-12] {
            let tol = Tolerances {
                atol: t_val,
                rtol: t_val,
            };
            let mut steps = 0usize;
            let outcome = Dop853.integrate_adaptive_with_events(
                &system,
                initial.clone(),
                0.0,
                period,
                0.1,
                &tol,
                |_t, _s| steps += 1,
                |_t, _s| ControlFlow::<()>::Continue(()),
            );
            let final_state = match outcome {
                IntegrationOutcome::Completed(s) => s,
                other => panic!("unexpected outcome at tol={t_val:e}: {other:?}"),
            };
            let pos_err = (final_state.y() - initial.y()).norm();
            assert!(
                pos_err < t_val * 20.0,
                "tol={t_val:e}: pos_err={pos_err:e} too large"
            );
            counts.push(steps);
        }

        // With err5 alone (#410), counts were [11, 21, 44, 92] (ratios up to 2.10).
        // With Hairer's composite norm, steps drop significantly and ratio stays ~1.78.
        assert!(
            counts[3] < 60,
            "expected far fewer than 92 steps at tol=1e-12, got {counts:?}"
        );
        let ratio_high = counts[3] as f64 / counts[2] as f64;
        assert!(
            ratio_high < 1.95,
            "expected ~100^(1/8)=1.78 scaling, got ratio {ratio_high:.2} ({counts:?})"
        );
    }

    /// One step's error norm against SciPy's `DOP853`, an independent port of
    /// Hairer's dop853.f. Reference: `tools/generate_dop853_norm_fixtures.py`.
    #[test]
    fn composite_norm_matches_scipy() {
        /// Kepler motion (`mu = 1`) with a time-dependent drive on each axis.
        struct DrivenKepler;
        impl DynamicalSystem for DrivenKepler {
            type State = State<3, 2>;
            fn derivatives(&self, t: f64, s: &State<3, 2>) -> State<3, 2> {
                let drive = vector![
                    0.02 * (3.0 * t).sin(),
                    0.01 * (2.0 * t).cos(),
                    0.03 * t.sin()
                ];
                State::from_derivative(*s.dy(), -s.y() / s.y().norm().powi(3) + drive)
            }
        }

        let t0 = 0.3;
        let y0 = State::<3, 2>::new(vector![1.0, 0.1, -0.2], vector![0.05, 1.1, 0.3]);
        let tol = Tolerances {
            atol: 1e-9,
            rtol: 1e-7,
        };
        // (step width, SciPy's norm)
        let reference = [
            (0.8, 1.2668191509e+01),
            (0.4, 1.3272161918e-01),
            (0.2, 7.9617009456e-04),
        ];
        for (h, expected) in reference {
            let k1 = DrivenKepler.derivatives(t0, &y0);
            let (y8, err5, err3, _) = dop853_candidate(&DrivenKepler, t0, &y0, h, &k1);
            let norm = y0.error_norm_composite(&y8, &err5, &err3, &tol);
            // Narrower steps lose digits to cancellation in `err5`: at h = 0.2
            // the two implementations agree to 5e-8.
            assert!(
                (norm - expected).abs() < 1e-6 * expected,
                "h={h}: got {norm:e}, SciPy gives {expected:e}"
            );
        }
    }

    #[test]
    fn adaptive_fewer_steps_than_dp45() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };

        // Count DOP853 steps
        let mut dop853_steps = 0u64;
        let outcome853: IntegrationOutcome<State<3, 2>, ()> = Dop853
            .integrate_adaptive_with_events(
                &system,
                initial.clone(),
                0.0,
                t_end,
                1.0,
                &tol,
                |_t, _state| {
                    dop853_steps += 1;
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        assert!(matches!(outcome853, IntegrationOutcome::Completed(_)));

        // Count DP45 steps
        let mut dp45_steps = 0u64;
        let outcome45: IntegrationOutcome<State<3, 2>, ()> = crate::DormandPrince
            .integrate_adaptive_with_events(
                &system,
                initial,
                0.0,
                t_end,
                1.0,
                &tol,
                |_t, _state| {
                    dp45_steps += 1;
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        assert!(matches!(outcome45, IntegrationOutcome::Completed(_)));

        assert!(
            dop853_steps <= dp45_steps,
            "DOP853 should use fewer or equal steps: dop853={dop853_steps}, dp45={dp45_steps}"
        );
    }

    // Discriminating tests: problems where lower-order methods fail

    /// With a coarse fixed step (dt=0.5), DOP853's 8th-order accuracy yields
    /// good results on a harmonic oscillator full period, while RK4 (4th-order)
    /// accumulates ~1000x more error.
    #[test]
    fn coarse_step_dop853_accurate_rk4_fails() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let dt = 0.5; // Deliberately coarse

        let n_steps = (t_end / dt).ceil() as usize;
        let actual_dt = t_end / n_steps as f64;

        // DOP853
        let dop853_final =
            Dop853.integrate(&system, initial.clone(), 0.0, t_end, actual_dt, |_, _| {});
        let dop853_err = (dop853_final.y().x - 1.0).abs();

        // RK4
        let rk4_final = crate::Rk4.integrate(&system, initial, 0.0, t_end, actual_dt, |_, _| {});
        let rk4_err = (rk4_final.y().x - 1.0).abs();

        // DOP853 should be dramatically more accurate
        assert!(
            dop853_err < 1e-8,
            "DOP853 error {dop853_err:.2e} should be < 1e-8 with dt={actual_dt:.3}"
        );
        assert!(
            rk4_err > dop853_err * 100.0,
            "RK4 error {rk4_err:.2e} should be >100x DOP853 error {dop853_err:.2e}"
        );
    }

    /// Over 100 oscillation periods, DOP853 preserves energy far better than
    /// DP45 at the same adaptive tolerance.
    #[test]
    fn long_integration_dop853_better_energy_than_dp45() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 100.0 * 2.0 * std::f64::consts::PI; // 100 periods
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-10,
        };

        let energy = |s: &State<3, 2>| 0.5 * (s.y().norm_squared() + s.dy().norm_squared());
        let e0 = energy(&initial);

        // DOP853
        let mut max_drift_853: f64 = 0.0;
        let outcome853: IntegrationOutcome<State<3, 2>, ()> = Dop853
            .integrate_adaptive_with_events(
                &system,
                initial.clone(),
                0.0,
                t_end,
                1.0,
                &tol,
                |_t, state| {
                    max_drift_853 = max_drift_853.max((energy(state) - e0).abs());
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        assert!(matches!(outcome853, IntegrationOutcome::Completed(_)));

        // DP45
        let mut max_drift_dp45: f64 = 0.0;
        let outcome45: IntegrationOutcome<State<3, 2>, ()> = crate::DormandPrince
            .integrate_adaptive_with_events(
                &system,
                initial,
                0.0,
                t_end,
                1.0,
                &tol,
                |_t, state| {
                    max_drift_dp45 = max_drift_dp45.max((energy(state) - e0).abs());
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        assert!(matches!(outcome45, IntegrationOutcome::Completed(_)));

        // DOP853 should have noticeably less energy drift
        assert!(
            max_drift_853 < max_drift_dp45,
            "DOP853 energy drift {max_drift_853:.2e} should be less than DP45 {max_drift_dp45:.2e}"
        );
    }

    /// At tight tolerances, DOP853 requires fewer total function evaluations
    /// than DP45: it spends more per trial (11 stages against DP45's 6, both
    /// with FSAL) but its larger stable step size more than compensates.
    ///
    /// The evaluations are counted at the source. The accepted-step callback
    /// cannot stand in for them: it never fires for a rejected trial, and a
    /// per-step stage count double-counts the derivative that FSAL reuses.
    #[test]
    fn tight_tolerance_dop853_fewer_evaluations() {
        let system = crate::projection::Counting::new(&HarmonicOscillator);
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 10.0 * 2.0 * std::f64::consts::PI; // 10 periods
        let tol = Tolerances {
            atol: 1e-13,
            rtol: 1e-13,
        };

        let mut dop853_steps = 0u64;
        let mut dop853_last_t = 0.0;
        let dop853_outcome: IntegrationOutcome<State<3, 2>, ()> = Dop853
            .integrate_adaptive_with_events(
                &system,
                initial.clone(),
                0.0,
                t_end,
                1.0,
                &tol,
                |t, _state| {
                    dop853_steps += 1;
                    dop853_last_t = t;
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        let dop853_evals = system.count();

        let system = crate::projection::Counting::new(&HarmonicOscillator);
        let mut dp45_steps = 0u64;
        let mut dp45_last_t = 0.0;
        let dp45_outcome: IntegrationOutcome<State<3, 2>, ()> = crate::DormandPrince
            .integrate_adaptive_with_events(
                &system,
                initial,
                0.0,
                t_end,
                1.0,
                &tol,
                |t, _state| {
                    dp45_steps += 1;
                    dp45_last_t = t;
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        let dp45_evals = system.count();

        // Cheaper only counts if both got there. With the outcomes dropped,
        // an integration that gave up early was the cheapest of all.
        let IntegrationOutcome::Completed(dop853_final) = dop853_outcome else {
            panic!("DOP853 must complete the span, got {dop853_outcome:?}");
        };
        let IntegrationOutcome::Completed(dp45_final) = dp45_outcome else {
            panic!("DP45 must complete the span, got {dp45_outcome:?}");
        };
        for (label, last_t) in [("DOP853", dop853_last_t), ("DP45", dp45_last_t)] {
            assert!(
                (last_t - t_end).abs() < 1e-9,
                "{label} must report its last state at t_end: {last_t} vs {t_end}"
            );
        }
        // Ten whole periods, so the oscillator is back where it started, at
        // rest. Velocity too: a phase error shows up linearly there and only
        // quadratically in position, so a position-only check at a period
        // boundary would admit a phase error of about 4e-5.
        for (label, final_state) in [("DOP853", &dop853_final), ("DP45", &dp45_final)] {
            let position_error = (final_state.y() - vector![1.0, 0.0, 0.0]).norm();
            let velocity_error = final_state.dy().norm();
            assert!(
                position_error < 1e-9,
                "{label} ends a whole number of periods back at x = (1,0,0), \
                 off by {position_error:e}"
            );
            assert!(
                velocity_error < 1e-9,
                "{label} ends a whole number of periods back at rest, off by \
                 {velocity_error:e}"
            );
        }

        // Pin the stage structure: DOP853 spends 11 evaluations per trial plus
        // one first-stage evaluation per accepted step; DP45 spends 6 per
        // trial plus a single one at the very start (FSAL covers the rest).
        assert_eq!(
            (dop853_evals - dop853_steps) % 11,
            0,
            "DOP853 evaluations {dop853_evals} do not decompose into 11 per trial \
             plus one per accepted step ({dop853_steps} steps)"
        );
        assert_eq!(
            (dp45_evals - 1) % 6,
            0,
            "DP45 evaluations {dp45_evals} do not decompose into 6 per trial \
             plus the initial one"
        );

        assert!(
            dop853_evals < dp45_evals,
            "DOP853 evals {dop853_evals} ({dop853_steps} accepted steps) should be < \
             DP45 evals {dp45_evals} ({dp45_steps} accepted steps)"
        );
    }

    /// Over a very long integration (1000 periods) with a moderate fixed step,
    /// RK4's accumulated phase error becomes large while DOP853 remains
    /// orders of magnitude more accurate.
    #[test]
    fn long_fixed_step_rk4_drifts_dop853_accurate() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 1000.0 * 2.0 * std::f64::consts::PI; // 1000 periods
        let dt = 0.3;

        let rk4_final = crate::Rk4.integrate(&system, initial.clone(), 0.0, t_end, dt, |_, _| {});
        let dop853_final = Dop853.integrate(&system, initial, 0.0, t_end, dt, |_, _| {});

        let rk4_err = (rk4_final.y().x - 1.0).abs();
        let dop853_err = (dop853_final.y().x - 1.0).abs();

        // DOP853 should be dramatically more accurate
        assert!(
            dop853_err < rk4_err * 1e-4,
            "DOP853 err {dop853_err:.2e} should be >10000x better than RK4 err {rk4_err:.2e}"
        );
        // RK4 should have noticeable accumulated error
        assert!(
            rk4_err > 1e-2,
            "RK4 error {rk4_err:.2e} should be noticeable after 1000 periods with dt=0.3"
        );
    }

    // Guards against non-terminating adaptive loops (mirrors the DP45 set:
    // `advance_to` is structurally identical in both steppers).

    fn advance853(
        initial: State<3, 2>,
        dt: f64,
        tol: Tolerances,
        t_target: f64,
    ) -> Result<(), IntegrationError> {
        let system = HarmonicOscillator;
        let mut stepper = Dop853.stepper(&system, initial, 0.0, dt, tol);
        stepper
            .advance_to::<_, _, ()>(t_target, |_, _| {}, |_, _| ControlFlow::Continue(()))
            .map(|_| ())
    }

    fn nonzero_state() -> State<3, 2> {
        State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0])
    }

    #[test]
    fn advance_to_rejects_both_zero_tolerances() {
        let err = advance853(
            nonzero_state(),
            0.1,
            Tolerances {
                atol: 0.0,
                rtol: 0.0,
            },
            1.0,
        )
        .unwrap_err();
        assert_eq!(
            err,
            IntegrationError::InvalidTolerances {
                atol: 0.0,
                rtol: 0.0
            }
        );
    }

    #[test]
    fn advance_to_rejects_non_positive_step() {
        for dt in [0.0, -0.1, f64::NAN] {
            let err = advance853(nonzero_state(), dt, Tolerances::default(), 1.0).unwrap_err();
            assert!(
                matches!(err, IntegrationError::InvalidStepSize { .. }),
                "dt = {dt} gave {err:?}"
            );
        }
    }

    /// `atol == 0` with an all-zero state gives `0 / 0` in the error norm.
    #[test]
    fn advance_to_rejects_non_finite_error_norm() {
        let zero = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let tol = Tolerances {
            atol: 0.0,
            rtol: 1e-8,
        };
        let err = advance853(zero, 0.1, tol, 1.0).unwrap_err();
        assert_eq!(err, IntegrationError::IndeterminateErrorNorm { t: 0.0 });
    }

    #[test]
    fn advance_to_detects_time_stagnation() {
        let system = HarmonicOscillator;
        let t0 = 9007199254740992.0_f64; // 2^53
        let mut stepper = Dop853.stepper(&system, nonzero_state(), t0, 0.5, Tolerances::default());
        let err = stepper
            .advance_to::<_, _, ()>(t0 + 2.0, |_, _| {}, |_, _| ControlFlow::Continue(()))
            .map(|_| ())
            .unwrap_err();
        assert!(matches!(err, IntegrationError::TimeStagnated { t, .. } if t == t0));
    }

    #[test]
    fn advance_to_still_succeeds_for_valid_input() {
        assert!(advance853(nonzero_state(), 0.1, Tolerances::default(), 1.0).is_ok());
    }

    /// An event that already holds at `t0` stops there, without a step.
    ///
    /// A level-triggered predicate — "below the surface", "past this
    /// altitude" — can be true of the state the caller hands in. This loop
    /// stepped once before asking, so it reported the event one step late, at
    /// a state the predicate itself calls invalid. Measured through the CLI
    /// before the fix: `orts run --sat altitude=50 --duration 100` (Earth's
    /// atmosphere boundary is the 100 km Karman line) reported "atmospheric
    /// entry at 50.0 km" at t = 10 s and wrote a sample there, 78 km of arc
    /// after the entry it was reporting.
    #[test]
    fn an_event_true_at_t0_stops_before_stepping() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![7000.0, 0.0, 0.0], vector![0.0, 7.5, 0.0]);
        let tol = Tolerances::default();
        let mut callbacks = 0usize;
        let outcome = Dop853.integrate_adaptive_with_events(
            &system,
            initial.clone(),
            0.0,
            100.0,
            1.0,
            &tol,
            |_, _| callbacks += 1,
            // True of anything, so it is true of the initial state.
            |_, _| ControlFlow::Break("already there"),
        );
        let IntegrationOutcome::Terminated { state, t, reason } = outcome else {
            panic!("an event true at t0 terminates, got {outcome:?}");
        };
        assert_eq!(reason, "already there");
        assert_eq!(t, 0.0, "it stops at t0, not a step later");
        assert_eq!(*state.y(), *initial.y(), "the state is the one handed in");
        assert_eq!(*state.dy(), *initial.dy());
        assert_eq!(callbacks, 0, "no step was taken, so nothing to report");
    }

    /// A target the stepper already reached asks the predicate nothing.
    ///
    /// The initial check is for a target that advances. Driven through the
    /// stepper rather than the wrapper: the wrapper sizes its first step as
    /// `dt.min(t_end - t0)`, which is zero for an empty span, so it answers
    /// with the step-size error before reaching this check.
    #[test]
    fn a_target_already_reached_does_not_consult_the_event_check() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![7000.0, 0.0, 0.0], vector![0.0, 7.5, 0.0]);
        let tol = Tolerances::default();
        let asked = std::cell::Cell::new(0usize);
        let mut stepper = Dop853.stepper(&system, initial, 5.0, 1.0, tol);
        let outcome = stepper
            .advance_to(
                5.0,
                |_, _| {},
                |_, _| {
                    asked.set(asked.get() + 1);
                    ControlFlow::Break("would fire")
                },
            )
            .expect("a target already reached is valid");
        assert!(
            matches!(outcome, AdvanceOutcome::Reached),
            "nothing to advance to, so the stepper reports Reached"
        );
        assert_eq!(asked.get(), 0, "no step was taken, so nothing was asked");
        assert_eq!(stepper.t(), 5.0, "the clock did not move");
    }
}
