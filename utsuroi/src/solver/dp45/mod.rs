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

/// Dormand-Prince RK5(4)7M adaptive step-size integrator.
///
/// Uses a 7-stage embedded Runge-Kutta pair. The 5th-order solution is
/// propagated (local extrapolation); the 4th-order solution is used only
/// for error estimation. The FSAL (First Same As Last) property allows
/// reuse of the 7th stage derivative as the 1st stage of the next step.
pub struct DormandPrince;

/// Internal 7-stage Dormand-Prince computation.
///
/// Returns `(y5, error, k7, inner)` where:
/// - `y5`: 5th-order solution
/// - `error`: embedded error estimate
/// - `k7`: 7th-stage derivative (FSAL, reusable as k1 of next step)
/// - `inner`: `[k3, k4, k5, k6]`, for the interpolant
fn dp_step_impl<S: DynamicalSystem>(
    system: &S,
    t: f64,
    state: &S::State,
    dt: f64,
    k1: &S::State,
) -> (S::State, S::State, S::State, [S::State; 4]) {
    // Stage 2
    let s2 = state.axpy(dt * DP_A21, k1);
    let k2 = system.derivatives(t + DP_C2 * dt, &s2);

    // Stage 3
    let s3 = state.axpy(dt * DP_A31, k1).axpy(dt * DP_A32, &k2);
    let k3 = system.derivatives(t + DP_C3 * dt, &s3);

    // Stage 4
    let s4 = state
        .axpy(dt * DP_A41, k1)
        .axpy(dt * DP_A42, &k2)
        .axpy(dt * DP_A43, &k3);
    let k4 = system.derivatives(t + DP_C4 * dt, &s4);

    // Stage 5
    let s5 = state
        .axpy(dt * DP_A51, k1)
        .axpy(dt * DP_A52, &k2)
        .axpy(dt * DP_A53, &k3)
        .axpy(dt * DP_A54, &k4);
    let k5 = system.derivatives(t + DP_C5 * dt, &s5);

    // Stage 6
    let s6 = state
        .axpy(dt * DP_A61, k1)
        .axpy(dt * DP_A62, &k2)
        .axpy(dt * DP_A63, &k3)
        .axpy(dt * DP_A64, &k4)
        .axpy(dt * DP_A65, &k5);
    let k6 = system.derivatives(t + dt, &s6);

    // 5th-order solution (y5)
    let y5 = state
        .axpy(dt * DP_B1, k1)
        .axpy(dt * DP_B3, &k3)
        .axpy(dt * DP_B4, &k4)
        .axpy(dt * DP_B5, &k5)
        .axpy(dt * DP_B6, &k6);

    // Stage 7 (FSAL: evaluated at y5)
    let k7 = system.derivatives(t + dt, &y5);

    // Error estimate: dt * (e1*k1 + e3*k3 + e4*k4 + e5*k5 + e6*k6 + e7*k7)
    let error = k1
        .scale(DP_E1)
        .axpy(DP_E3, &k3)
        .axpy(DP_E4, &k4)
        .axpy(DP_E5, &k5)
        .axpy(DP_E6, &k6)
        .axpy(DP_E7, &k7)
        .scale(dt);

    (y5, error, k7, [k3, k4, k5, k6])
}

/// The state at fraction `x` of the step of width `dt` from `start`.
fn dp_interpolate<Y: OdeState>(start: &Y, dt: f64, k1: &Y, inner: &[Y; 4], k7: &Y, x: f64) -> Y {
    let [k3, k4, k5, k6] = inner;
    let mut y = start.clone();
    for (k, p) in [k1, k3, k4, k5, k6, k7].into_iter().zip(&DP_P) {
        let weight = x * (p[0] + x * (p[1] + x * (p[2] + x * p[3])));
        y = y.axpy(dt * weight, k);
    }
    y
}

impl Integrator for DormandPrince {
    fn step_unprojected<S: DynamicalSystem>(
        &self,
        system: &S,
        t: f64,
        state: &S::State,
        dt: f64,
    ) -> S::State {
        let k1 = system.derivatives(t, state);
        let (y5, _, _, _) = dp_step_impl(system, t, state, dt, &k1);
        y5
    }
}

/// Stateful adaptive stepper that encapsulates FSAL k1/dt management.
///
/// Created via [`DormandPrince::stepper`]. Callers repeatedly call
/// [`advance_to`](AdaptiveStepper::advance_to) to advance to successive
/// target times (e.g. output interval boundaries), without needing to
/// manage k1 reuse or step-size adaptation themselves.
pub struct AdaptiveStepper<'a, S: DynamicalSystem> {
    system: &'a S,
    state: S::State,
    t: f64,
    dt: f64,
    /// Cached first-stage derivative (FSAL). `None` means "not known at the
    /// current state": the next step evaluates it. It is cleared whenever a
    /// projection changes the accepted state, so the stale derivative taken at
    /// the unprojected candidate is never reused.
    k1: Option<S::State>,
    tol: Tolerances,
    /// Minimum step size below which integration fails. Can be overridden
    /// after construction to match the total integration interval.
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

impl<'a, S: DynamicalSystem> AdaptiveStepper<'a, S> {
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
    /// interpolant (4th order, no extra derivative evaluations), and are
    /// projected like the end of a step. They come in time order with the ends
    /// of the steps, and each gets the callback first and then the predicate.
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
            let (y5, error, k7, inner) = dp_step_impl(self.system, self.t, &self.state, h, &k1);

            // NaN/Inf check
            if !y5.is_finite() {
                return Err(IntegrationError::NonFiniteState { t: self.t + h });
            }

            // Accept/reject is decided on the raw candidate: the error vector
            // belongs to it, and comparing it against a projected state would
            // mix two different solutions.
            let err = self.state.error_norm(&y5, &error, &self.tol);
            // A NaN norm compares false against both the accept threshold and
            // the `dt_min` floor below, so without this guard the same step is
            // retried forever. `+Inf` is deliberately *not* rejected: it
            // shrinks the step (`Inf.powf(-0.2) == 0` clamps to
            // `DP_MIN_FACTOR`) and so either recovers or terminates via
            // `StepSizeTooSmall`.
            if err.is_nan() {
                return Err(IntegrationError::IndeterminateErrorNorm { t: self.t });
            }

            if err <= 1.0 {
                // Accept step
                let t_next = self.t + h;
                // Before the end of the step is projected: a predicate that
                // breaks inside the step stops the walk short of it.
                if let Some(times) = self.sample_times(t_next) {
                    let (t0, start) = (self.t, &self.state);
                    let state_at =
                        |t: f64| dp_interpolate(start, h, &k1, &inner, &k7, (t - t0) / h);
                    if let Some((t, state, reason)) =
                        offer_samples(times, state_at, &mut callback, &event_check)?
                    {
                        self.state = state;
                        self.t = t;
                        return Ok(AdvanceOutcome::Event { reason });
                    }
                }
                let mut y = y5;
                let projection = y.project(t_next);
                // A projection can also produce non-finite values (a division
                // by a zero norm, say); the raw check above cannot see that.
                if !y.is_finite() {
                    return Err(IntegrationError::NonFiniteState { t: t_next });
                }
                self.state = y;
                self.t = t_next;
                // FSAL: k7 = f(t+h, y5) is the next first stage only while the
                // projection left y5 alone. Otherwise drop it and let the next
                // step evaluate f at the projected state (one extra evaluation
                // per changed step, none when nothing changed).
                self.k1 = if projection.changed() { None } else { Some(k7) };

                callback(self.t, &self.state);

                if let ControlFlow::Break(reason) = event_check(self.t, &self.state) {
                    return Ok(AdvanceOutcome::Event { reason });
                }

                // Grow step size
                let factor = if err < 1e-15 {
                    DP_MAX_FACTOR
                } else {
                    (DP_SAFETY * err.powf(-0.2)).clamp(DP_MIN_FACTOR, DP_MAX_FACTOR)
                };
                self.dt = h * factor;
            } else {
                // Reject step, shrink
                let factor = (DP_SAFETY * err.powf(-0.2)).clamp(DP_MIN_FACTOR, 1.0);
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
    /// Each accepted step is examined on its raw candidate `y5`, before the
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
    /// [`advance_to`](Self::advance_to). The FSAL cache is dropped at a root,
    /// because the committed state is the one at the boundary and the cached
    /// derivative belongs to the end of the full step.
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
            let (y5, error, k7, inner) = dp_step_impl(self.system, self.t, &self.state, h, &k1);

            if !y5.is_finite() {
                return Err(IntegrationError::NonFiniteState { t: self.t + h });
            }

            let err = self.state.error_norm(&y5, &error, &self.tol);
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
                        let (y, error, _, _) = dp_step_impl(system, t0, start, width, &k1);
                        if !y.is_finite() {
                            return Err(IntegrationError::NonFiniteState { t: t0 + width });
                        }
                        let err = start.error_norm(&y, &error, tol);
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
                    roots.scan_step(t0, h, &y5, raw_step)?
                };

                // Before the end of the step is projected: a predicate that
                // breaks inside the step stops the walk short of it.
                let t_located = match &located {
                    StepRoots::None => t_next,
                    StepRoots::Found { t, .. } => *t,
                };
                if let Some(times) = self.sample_times(t_located) {
                    let (t0, start) = (self.t, &self.state);
                    // The whole step's interpolant, also where a root cut the
                    // step short: it was accepted, and the root lies inside it.
                    let state_at =
                        |t: f64| dp_interpolate(start, h, &k1, &inner, &k7, (t - t0) / h);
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
                }

                let (mut y, t_committed, outcome) = match located {
                    StepRoots::None => (y5, t_next, None),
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
                self.state = y;
                self.t = t_committed;
                // `k7 = f(t_next, y5)` is the next first stage only while the
                // step ran to its end and the projection left `y5` alone.
                self.k1 = if outcome.is_some() || projection.changed() {
                    None
                } else {
                    Some(k7)
                };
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
                    DP_MAX_FACTOR
                } else {
                    (DP_SAFETY * err.powf(-0.2)).clamp(DP_MIN_FACTOR, DP_MAX_FACTOR)
                };
                self.dt = h * factor;

                if let Some(outcome) = outcome {
                    return Ok(outcome);
                }
            } else {
                let factor = (DP_SAFETY * err.powf(-0.2)).clamp(DP_MIN_FACTOR, 1.0);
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

impl DormandPrince {
    /// Create an [`AdaptiveStepper`] for the given system and initial conditions.
    pub fn stepper<'a, S: DynamicalSystem>(
        &self,
        system: &'a S,
        initial: S::State,
        t0: f64,
        dt: f64,
        tol: Tolerances,
    ) -> AdaptiveStepper<'a, S> {
        let dt_min = 1e-12 * (dt * 100.0).abs().max(1.0);
        AdaptiveStepper {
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

    /// Perform a single Dormand-Prince step with full output.
    ///
    /// Returns `(y5, error, k7)` where:
    /// - `y5`: the raw 5th-order candidate, **not projected**
    /// - `error`: embedded error estimate, belonging to that raw candidate
    /// - `k7`: 7th-stage derivative, `f(t + dt, y5)`
    ///
    /// This is the low-level building block for a caller running its own
    /// step-size control, so it stops short of the projection: `error` pairs
    /// with the raw candidate, and mixing it with a projected state is
    /// inconsistent. A caller that accepts the step owes the state its
    /// [`OdeState::project`] call, and may reuse `k7` as the next first stage
    /// only while that projection reports [`Projection::Unchanged`]
    /// (`Projection::Changed` means `k7` was evaluated at a state that no
    /// longer exists). [`Integrator::step`] and [`AdaptiveStepper`] do this
    /// for you.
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
        let (y5, error, k7, _) = dp_step_impl(system, t, state, dt, &k1);
        (y5, error, k7)
    }

    /// Integrate adaptively with event detection and NaN/Inf checking.
    ///
    /// Uses the Dormand-Prince RK5(4) method with automatic step-size control.
    /// The `dt_initial` parameter is used as the initial step size guess.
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
        // Override dt_min to match the original behavior based on total interval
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
    fn dp_step_uniform_motion_exact() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let state = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let (y5, _error, _k7) = DormandPrince.step_full(&system, 0.0, &state, 1.0);
        let eps = 1e-12;
        assert!((y5.y()[0] - 1.0).abs() < eps, "y5 pos: {}", y5.y()[0]);
        assert!((y5.dy()[0] - 1.0).abs() < eps, "y5 vel: {}", y5.dy()[0]);
    }

    #[test]
    fn dp_step_constant_acceleration_exact() {
        let system = ConstantAcceleration {
            acceleration: vector![0.0, -9.8, 0.0],
        };
        let state = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![10.0, 20.0, 0.0]);
        let dt = 1.0;
        let (y5, _error, _k7) = DormandPrince.step_full(&system, 0.0, &state, dt);

        let expected_px = 10.0;
        let expected_py = 20.0 + 0.5 * (-9.8) * 1.0;
        let expected_vy = 20.0 + (-9.8) * 1.0;

        let eps = 1e-12;
        assert!((y5.y()[0] - expected_px).abs() < eps);
        assert!((y5.y()[1] - expected_py).abs() < eps);
        assert!((y5.dy()[1] - expected_vy).abs() < eps);
    }

    #[test]
    fn dp_step_error_estimate_reasonable() {
        let system = HarmonicOscillator;
        let state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let dt = 0.5;
        let (y5, error, _k7) = DormandPrince.step_full(&system, 0.0, &state, dt);

        let analytical_x = dt.cos();
        let actual_err = (y5.y()[0] - analytical_x).abs();
        // error.y() holds the position error estimate
        let estimated_err = error.y()[0].abs();

        assert!(actual_err > 0.0, "Actual error should be nonzero");
        assert!(estimated_err > 0.0, "Estimated error should be nonzero");

        let ratio = actual_err / estimated_err;
        assert!(
            ratio > 0.01 && ratio < 100.0,
            "Error estimate should be reasonable predictor: actual={actual_err:.2e}, estimated={estimated_err:.2e}, ratio={ratio:.2}"
        );
    }

    #[test]
    fn dp_step_fsal_property() {
        let system = HarmonicOscillator;
        let state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let dt = 0.1;
        let (y5, _error, k7) = DormandPrince.step_full(&system, 0.0, &state, dt);

        let k1_next = system.derivatives(dt, &y5);

        let eps = 1e-14;
        // k7 and k1_next are both derivatives (State used as derivative):
        // .y() holds velocity component, .dy() holds acceleration component
        assert!(
            (*k7.y() - *k1_next.y()).magnitude() < eps,
            "FSAL velocity mismatch: {:?} vs {:?}",
            k7.y(),
            k1_next.y()
        );
        assert!(
            (*k7.dy() - *k1_next.dy()).magnitude() < eps,
            "FSAL acceleration mismatch: {:?} vs {:?}",
            k7.dy(),
            k1_next.dy()
        );
    }

    #[test]
    fn dp_step_local_truncation_order() {
        let system = HarmonicOscillator;
        let state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);

        let dt1 = 0.1;
        let dt2 = 0.05;

        let (y5_coarse, _, _) = DormandPrince.step_full(&system, 0.0, &state, dt1);
        let (y5_fine, _, _) = DormandPrince.step_full(&system, 0.0, &state, dt2);

        let err_coarse = (y5_coarse.y()[0] - dt1.cos()).abs();
        let err_fine = (y5_fine.y()[0] - dt2.cos()).abs();

        let ratio = err_coarse / err_fine;
        assert!(
            ratio > 40.0 && ratio < 100.0,
            "Local truncation order ratio = {ratio:.2}, expected ~64 (err_coarse={err_coarse:.2e}, err_fine={err_fine:.2e})"
        );
    }

    // Error norm tests

    #[test]
    fn error_norm_zero_for_identical_states() {
        let state = State::<3, 2>::new(vector![1.0, 2.0, 3.0], vector![4.0, 5.0, 6.0]);
        let zero = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let tol = Tolerances::default();
        let norm = state.error_norm(&state, &zero, &tol);
        assert!(norm == 0.0, "Expected 0.0, got {norm}");
    }

    #[test]
    fn error_norm_scales_with_atol() {
        let state = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let err = State::<3, 2>::new(vector![1e-8, 0.0, 0.0], vector![0.0, 0.0, 0.0]);

        let tol1 = Tolerances {
            atol: 1e-8,
            rtol: 0.0,
        };
        let tol2 = Tolerances {
            atol: 2e-8,
            rtol: 0.0,
        };

        let norm1 = state.error_norm(&state, &err, &tol1);
        let norm2 = state.error_norm(&state, &err, &tol2);

        let ratio = norm1 / norm2;
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "Expected ratio 2.0, got {ratio:.4} (norm1={norm1:.4e}, norm2={norm2:.4e})"
        );
    }

    // Fixed-step integration tests

    #[test]
    fn dp_integrate_uniform_motion() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let initial = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let final_state = DormandPrince.integrate(&system, initial, 0.0, 1.0, 0.1, |_, _| {});
        assert!((final_state.y()[0] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn dp_integrate_harmonic_full_period() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let dt = 0.01;
        let final_state = DormandPrince.integrate(&system, initial, 0.0, t_end, dt, |_, _| {});

        let eps = 1e-10;
        assert!(
            (final_state.y()[0] - 1.0).abs() < eps,
            "After full period, x should be ~1.0, got {} (err={:.2e})",
            final_state.y()[0],
            (final_state.y()[0] - 1.0).abs()
        );
        assert!(
            final_state.dy()[0].abs() < eps,
            "After full period, vx should be ~0.0, got {} (err={:.2e})",
            final_state.dy()[0],
            final_state.dy()[0].abs()
        );
    }

    #[test]
    fn dp_integrate_5th_order_convergence() {
        fn dp_harmonic_error(dt: f64, steps: usize) -> f64 {
            let system = HarmonicOscillator;
            let mut state = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
            let mut t = 0.0;
            for _ in 0..steps {
                let (y5, _, _) = DormandPrince.step_full(&system, t, &state, dt);
                state = y5;
                t += dt;
            }
            let x_error = (state.y()[0] - t.cos()).abs();
            let v_error = (state.dy()[0] + t.sin()).abs();
            x_error.max(v_error)
        }

        let err_coarse = dp_harmonic_error(0.1, 100);
        let err_fine = dp_harmonic_error(0.05, 200);

        let ratio = err_coarse / err_fine;
        assert!(
            ratio > 20.0 && ratio < 50.0,
            "DP global convergence ratio = {ratio:.2}, expected ~32 (err_coarse={err_coarse:.2e}, err_fine={err_fine:.2e})"
        );
    }

    // Adaptive integration tests

    #[test]
    fn dp_adaptive_completes_normally() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let initial = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let tol = Tolerances::default();
        let outcome: IntegrationOutcome<State<3, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
                    (state.y()[0] - 1.0).abs() < 1e-8,
                    "Expected position ~1.0, got {}",
                    state.y()[0]
                );
            }
            other => panic!("Expected Completed, got {other:?}"),
        }
    }

    #[test]
    fn dp_adaptive_harmonic_full_period() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<3, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
                    (state.y()[0] - 1.0).abs() < eps,
                    "After full period, x={} (err={:.2e})",
                    state.y()[0],
                    (state.y()[0] - 1.0).abs()
                );
                assert!(
                    state.dy()[0].abs() < eps,
                    "After full period, vx={} (err={:.2e})",
                    state.dy()[0],
                    state.dy()[0].abs()
                );
            }
            other => panic!("Expected Completed, got {other:?}"),
        }
    }

    #[test]
    fn dp_adaptive_energy_conservation() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let initial_energy = 0.5 * (initial.dy().norm_squared() + initial.y().norm_squared());
        let mut max_energy_drift: f64 = 0.0;

        let t_end = 2.0 * std::f64::consts::PI;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<3, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
    fn dp_adaptive_lands_on_t_end() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 1.234;
        let tol = Tolerances::default();
        let mut last_t = 0.0;
        let outcome: IntegrationOutcome<State<3, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
    fn dp_adaptive_terminates_on_event() {
        let system = UniformMotion {
            constant_velocity: vector![1.0, 0.0, 0.0],
        };
        let initial = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![1.0, 0.0, 0.0]);
        let tol = Tolerances::default();
        let outcome = DormandPrince.integrate_adaptive_with_events(
            &system,
            initial,
            0.0,
            10.0,
            0.1,
            &tol,
            |_t, _state| {},
            |_t, state| {
                if state.y()[0] > 0.5 {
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
    fn dp_adaptive_detects_nan() {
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
        let outcome: IntegrationOutcome<State<3, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
    fn dp_adaptive_detects_step_too_small() {
        use crate::DynamicalSystem;

        struct VeryStiffSystem;
        impl DynamicalSystem for VeryStiffSystem {
            type State = State<3, 2>;
            fn derivatives(&self, _t: f64, state: &State<3, 2>) -> State<3, 2> {
                State::<3, 2>::from_derivative(*state.dy(), -1e20 * *state.y())
            }
        }

        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let tol = Tolerances {
            atol: 1e-12,
            rtol: 1e-12,
        };
        let outcome: IntegrationOutcome<State<3, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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

    // 1D tests

    #[test]
    fn dp_1d_harmonic_oscillator_adaptive() {
        let system = HarmonicOscillator1D;
        let initial = State::<1, 2>::new(vector![1.0], vector![0.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<1, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
                    (state.y()[0] - 1.0).abs() < eps,
                    "1D SHO adaptive: x={} (err={:.2e})",
                    state.y()[0],
                    (state.y()[0] - 1.0).abs()
                );
                assert!(
                    state.dy()[0].abs() < eps,
                    "1D SHO adaptive: v={} (err={:.2e})",
                    state.dy()[0],
                    state.dy()[0].abs()
                );
            }
            other => panic!("Expected Completed, got {other:?}"),
        }
    }

    #[test]
    fn dp_1d_exponential_decay_adaptive() {
        let k = 2.0;
        let system = ExponentialDecay { k };
        let y0 = 3.0;
        let initial = State {
            components: [nalgebra::Vector1::new(y0)],
        };
        let t_end = 5.0;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<1, 1>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
                let expected = y0 * (-k * t_end).exp();
                let eps = 1e-8;
                assert!(
                    (state.components[0][0] - expected).abs() < eps,
                    "Exp decay adaptive: {} expected {} (err={:.2e})",
                    state.components[0][0],
                    expected,
                    (state.components[0][0] - expected).abs()
                );
            }
            other => panic!("Expected Completed, got {other:?}"),
        }
    }

    // 2D tests

    #[test]
    fn dp_2d_harmonic_oscillator_adaptive() {
        let system = HarmonicOscillator2D;
        let initial = State::<2, 2>::new(vector![1.0, 0.0], vector![0.0, 1.0]);
        let t_end = 2.0 * std::f64::consts::PI;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<2, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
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
                    (state.y()[0] - 1.0).abs() < eps,
                    "2D SHO x={} (err={:.2e})",
                    state.y()[0],
                    (state.y()[0] - 1.0).abs()
                );
                assert!(
                    state.y()[1].abs() < eps,
                    "2D SHO y={} (err={:.2e})",
                    state.y()[1],
                    state.y()[1].abs()
                );
            }
            other => panic!("Expected Completed, got {other:?}"),
        }
    }

    #[test]
    fn dp_lotka_volterra_adaptive_invariant() {
        let alpha = 1.5;
        let beta = 1.0;
        let delta = 1.0;
        let gamma = 3.0;
        let system = LotkaVolterra {
            alpha,
            beta,
            delta,
            gamma,
        };
        let x0 = 10.0;
        let y0 = 5.0;
        let initial = State {
            components: [nalgebra::Vector2::new(x0, y0)],
        };

        let h0 = delta * x0 - gamma * x0.ln() + beta * y0 - alpha * y0.ln();
        let mut max_drift: f64 = 0.0;

        let t_end = 20.0;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<2, 1>, ()> = DormandPrince
            .integrate_adaptive_with_events(
                &system,
                initial,
                0.0,
                t_end,
                0.01,
                &tol,
                |_t, state| {
                    let x = state.components[0][0];
                    let y = state.components[0][1];
                    let h = delta * x - gamma * x.ln() + beta * y - alpha * y.ln();
                    max_drift = max_drift.max((h - h0).abs());
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        assert!(matches!(outcome, IntegrationOutcome::Completed(_)));
        assert!(
            max_drift < 1e-5,
            "Lotka-Volterra invariant drift: {max_drift:.2e}"
        );
    }

    #[test]
    fn dp_adaptive_fewer_steps_for_smooth() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t_end = 2.0 * std::f64::consts::PI;

        let mut adaptive_steps = 0u64;
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let outcome: IntegrationOutcome<State<3, 2>, ()> = DormandPrince
            .integrate_adaptive_with_events(
                &system,
                initial.clone(),
                0.0,
                t_end,
                1.0,
                &tol,
                |_t, _state| {
                    adaptive_steps += 1;
                },
                |_t, _state| ControlFlow::Continue(()),
            );
        assert!(matches!(outcome, IntegrationOutcome::Completed(_)));

        let rk4_steps = (t_end / 0.01).ceil() as u64;

        assert!(
            adaptive_steps < rk4_steps,
            "Adaptive should use fewer steps: adaptive={adaptive_steps}, rk4={rk4_steps}"
        );
    }

    // Guards against non-terminating adaptive loops.

    fn advance(dt: f64, tol: Tolerances, t_target: f64) -> Result<(), IntegrationError> {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let mut stepper = DormandPrince.stepper(&system, initial, 0.0, dt, tol);
        stepper
            .advance_to::<_, _, ()>(t_target, |_, _| {}, |_, _| ControlFlow::Continue(()))
            .map(|_| ())
    }

    /// `atol == rtol == 0` makes every scale factor zero, so `error_norm`
    /// returns NaN, which is neither accepted nor shrunk away from.
    #[test]
    fn advance_to_rejects_both_zero_tolerances() {
        let err = advance(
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
            let err = advance(dt, Tolerances::default(), 1.0).unwrap_err();
            assert!(
                matches!(err, IntegrationError::InvalidStepSize { .. }),
                "dt = {dt} gave {err:?}"
            );
        }
    }

    /// With `atol == 0`, a state whose components are all exactly zero gives
    /// `sc == 0` and `error == 0`, i.e. `0 / 0`. The tolerances themselves are
    /// valid (`rtol > 0`), so only the error-norm guard catches this.
    #[test]
    fn advance_to_rejects_non_finite_error_norm() {
        let system = HarmonicOscillator;
        // Zero state stays exactly zero under dx/dt = v, dv/dt = -x.
        let initial = State::<3, 2>::new(vector![0.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let tol = Tolerances {
            atol: 0.0,
            rtol: 1e-8,
        };
        let mut stepper = DormandPrince.stepper(&system, initial, 0.0, 0.1, tol);
        let err = stepper
            .advance_to::<_, _, ()>(1.0, |_, _| {}, |_, _| ControlFlow::Continue(()))
            .map(|_| ())
            .unwrap_err();
        assert_eq!(err, IntegrationError::IndeterminateErrorNorm { t: 0.0 });
    }

    /// At `t = 2^53` the f64 spacing exceeds 1, so `t + 0.5 == t`.
    #[test]
    fn advance_to_detects_time_stagnation() {
        let system = HarmonicOscillator;
        let initial = State::<3, 2>::new(vector![1.0, 0.0, 0.0], vector![0.0, 0.0, 0.0]);
        let t0 = 9007199254740992.0_f64; // 2^53
        let mut stepper = DormandPrince.stepper(&system, initial, t0, 0.5, Tolerances::default());
        let err = stepper
            .advance_to::<_, _, ()>(t0 + 2.0, |_, _| {}, |_, _| ControlFlow::Continue(()))
            .map(|_| ())
            .unwrap_err();
        assert!(matches!(err, IntegrationError::TimeStagnated { t, .. } if t == t0));
    }

    /// The guards must not disturb well-formed runs.
    #[test]
    fn advance_to_still_succeeds_for_valid_input() {
        assert!(advance(0.1, Tolerances::default(), 1.0).is_ok());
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
        let outcome = DormandPrince.integrate_adaptive_with_events(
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
        let mut stepper = DormandPrince.stepper(&system, initial, 5.0, 1.0, tol);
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
