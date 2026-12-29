//! States inside an accepted step, for the adaptive steppers.
//!
//! An adaptive step can be minutes long, and a predicate asked only at its end
//! passes over whatever began and ended inside it. A stepper that samples
//! offers the callback and the predicate the states in between too, from the
//! solver's own interpolant.

use core::ops::ControlFlow;

#[allow(unused_imports)]
use crate::math::F64Ext;
use crate::{IntegrationError, OdeState};

/// The multiples of `interval` strictly between `t0` and `t1`, in order.
///
/// Counted from `t = 0` rather than from `t0`, so how a caller cuts its span
/// does not move the samples.
pub(crate) struct SampleTimes {
    interval: f64,
    n: f64,
    after: f64,
    before: f64,
}

impl SampleTimes {
    pub(crate) fn new(interval: f64, t0: f64, t1: f64) -> Self {
        Self {
            interval,
            n: (t0 / interval).floor(),
            after: t0,
            before: t1,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        Self { ..*self }.next().is_none()
    }
}

impl Iterator for SampleTimes {
    type Item = f64;

    fn next(&mut self) -> Option<f64> {
        loop {
            let t = self.n * self.interval;
            // NaN is what an interval too small for `t0 / interval` to be
            // finite gives.
            if t.is_nan() || t >= self.before {
                return None;
            }
            let next = self.n + 1.0;
            // Past 2^53 the count has no next integer.
            if next == self.n {
                return None;
            }
            self.n = next;
            if t > self.after {
                self.after = t;
                return Some(t);
            }
        }
    }
}

/// Where a predicate stopped a walk inside a step: the time, the state there,
/// and its reason.
pub(crate) type SampleStop<Y, B> = (f64, Y, B);

/// Offer `callback` and `check` the states at `times`, stopping at the first
/// one `check` breaks on.
///
/// `state_at` is the interpolant of the raw step. Each state is projected
/// before it is offered, as the end of a step is.
pub(crate) fn offer_samples<Y, F, E, B>(
    times: SampleTimes,
    state_at: impl Fn(f64) -> Y,
    callback: &mut F,
    check: &E,
) -> Result<Option<SampleStop<Y, B>>, IntegrationError>
where
    Y: OdeState,
    F: FnMut(f64, &Y),
    E: Fn(f64, &Y) -> ControlFlow<B>,
{
    for t in times {
        let mut y = state_at(t);
        // Before the projection as well as after it, as for the end of a step: a
        // clamp turns an infinite component into its bound.
        if !y.is_finite() {
            return Err(IntegrationError::NonFiniteState { t });
        }
        // The sample feeds no later step, so no cached derivative depends on it.
        let _ = y.project(t);
        if !y.is_finite() {
            return Err(IntegrationError::NonFiniteState { t });
        }
        callback(t, &y);
        if let ControlFlow::Break(reason) = check(t, &y) {
            return Ok(Some((t, y, reason)));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use core::cell::{Cell, RefCell};

    use nalgebra::{SVector, vector};

    use super::*;
    use crate::{
        AdvanceOutcome, Dop853, DormandPrince, DynamicalSystem, Projection, RootEvent, RootOutcome,
        RootSearch, RootSet, RootSlot, State, Tolerances,
    };

    /// `x'' = -x`, counting its evaluations.
    #[derive(Default)]
    struct Oscillator {
        evaluations: Cell<usize>,
    }

    impl DynamicalSystem for Oscillator {
        type State = State<1, 2>;
        fn derivatives(&self, _t: f64, s: &State<1, 2>) -> State<1, 2> {
            self.evaluations.set(self.evaluations.get() + 1);
            State::from_derivative(*s.dy(), -s.y())
        }
    }

    /// The oscillator started from `cos 0`.
    fn at_cosine() -> State<1, 2> {
        State::new(vector![1.0], vector![0.0])
    }

    fn tol(value: f64) -> Tolerances {
        Tolerances {
            atol: value,
            rtol: value,
        }
    }

    fn times(interval: f64, t0: f64, t1: f64) -> Vec<f64> {
        SampleTimes::new(interval, t0, t1).collect()
    }

    #[test]
    fn sample_times_are_the_multiples_strictly_inside() {
        assert_eq!(times(10.0, 0.0, 30.0), [10.0, 20.0]);
        assert_eq!(times(10.0, 10.0, 30.5), [20.0, 30.0]);
        assert_eq!(times(10.0, -25.0, 5.0), [-20.0, -10.0, 0.0]);
        assert_eq!(times(10.0, 11.0, 19.0), []);
        assert!(SampleTimes::new(10.0, 11.0, 19.0).is_empty());
        // Cutting the span does not move them.
        let mut cut = times(0.1, 0.0, 0.734);
        cut.extend(times(0.1, 0.734, 2.0));
        assert_eq!(cut, times(0.1, 0.0, 2.0));
    }

    #[test]
    fn sample_times_end_where_the_clock_cannot_resolve_the_interval() {
        assert_eq!(times(1e-300, 1e10, 2e10), []);
        assert_eq!(times(1e-3, 1e17, 2e17), []);
    }

    /// A value whose projection clamps it to at most 1.
    #[derive(Clone, Debug)]
    struct Clamped(State<1, 2>);

    impl OdeState for Clamped {
        fn zero_like(&self) -> Self {
            Clamped(self.0.zero_like())
        }
        fn axpy(&self, scale: f64, other: &Self) -> Self {
            Clamped(self.0.axpy(scale, &other.0))
        }
        fn scale(&self, factor: f64) -> Self {
            Clamped(self.0.scale(factor))
        }
        fn is_finite(&self) -> bool {
            self.0.is_finite()
        }
        fn error_norm(&self, y_next: &Self, error: &Self, tol: &Tolerances) -> f64 {
            self.0.error_norm(&y_next.0, &error.0, tol)
        }
        fn project(&mut self, _t: f64) -> Projection {
            self.0 = State::new(vector![self.0.y()[0].min(1.0)], *self.0.dy());
            Projection::Changed
        }
    }

    #[test]
    fn a_projection_does_not_hide_a_state_that_is_not_finite() {
        let offered = Cell::new(0);
        let result = offer_samples(
            SampleTimes::new(1.0, 0.0, 3.0),
            |_| Clamped(State::new(vector![f64::INFINITY], vector![0.0])),
            &mut |_, _| offered.set(offered.get() + 1),
            &|_, _| ControlFlow::<()>::Continue(()),
        );
        assert!(matches!(result, Err(IntegrationError::NonFiniteState { t }) if t == 1.0));
        assert_eq!(offered.get(), 0);
    }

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

    /// Everything that has to hold of either solver.
    macro_rules! sampling_contract {
        ($name:ident, $solver:expr, order: $order:expr, scipy: $scipy:expr) => {
            mod $name {
                use super::*;

                /// Reference: `tools/generate_dense_output_fixtures.py`.
                #[test]
                fn interpolated_states_match_scipy() {
                    let y0 = State::<3, 2>::new(vector![1.0, 0.1, -0.2], vector![0.05, 1.1, 0.3]);
                    for (t, expected) in $scipy {
                        let seen = RefCell::new(None);
                        let _ = $solver
                            .stepper(&DrivenKepler, y0.clone(), 0.3, 0.4, tol(1.0))
                            .sample_every(t)
                            .advance_to(
                                0.7,
                                |at, y| {
                                    if at == t {
                                        *seen.borrow_mut() = Some(y.clone());
                                    }
                                },
                                |_, _| ControlFlow::<()>::Continue(()),
                            )
                            .unwrap();
                        let y = seen.into_inner().expect("a sample at t");
                        let expected = SVector::<f64, 6>::from(expected);
                        let got = SVector::<f64, 6>::from_iterator(
                            y.y().iter().chain(y.dy().iter()).copied(),
                        );
                        assert!(
                            (got - expected).norm() < 1e-14,
                            "t={t}: off by {:e}",
                            (got - expected).norm()
                        );
                    }
                }

                /// Error inside one step against `cos t`. Halving the width
                /// divides it by two to the interpolant's order plus one.
                #[test]
                fn interpolation_error_falls_at_its_order() {
                    let error = |h: f64| {
                        let worst = Cell::new(0.0_f64);
                        let _ = $solver
                            .stepper(&Oscillator::default(), at_cosine(), 0.0, h, tol(10.0))
                            .sample_every(h / 8.0)
                            .advance_to(
                                h,
                                |t, y| {
                                    let off = (y.y()[0] - t.cos()).hypot(y.dy()[0] + t.sin());
                                    worst.set(worst.get().max(off));
                                },
                                |_, _| ControlFlow::<()>::Continue(()),
                            )
                            .unwrap();
                        worst.get()
                    };
                    let order = (error(1.0) / error(0.5)).log2();
                    assert!((order - $order).abs() < 0.5, "measured {order}");
                }

                /// The ends of the steps, with and without samples between.
                #[test]
                fn sampling_leaves_the_steps_as_they_are() {
                    let walk = |interval: Option<f64>| {
                        let system = Oscillator::default();
                        let seen = RefCell::new(Vec::new());
                        let checked = RefCell::new(Vec::new());
                        let mut stepper =
                            $solver.stepper(&system, at_cosine(), 0.0, 0.1, tol(1e-9));
                        if let Some(interval) = interval {
                            stepper = stepper.sample_every(interval);
                        }
                        // Two targets, so a span cut between samples is covered.
                        for target in [4.05, 10.0] {
                            let _ = stepper
                                .advance_to(
                                    target,
                                    |t, y| seen.borrow_mut().push((t, y.clone())),
                                    |t, _| {
                                        checked.borrow_mut().push(t);
                                        ControlFlow::<()>::Continue(())
                                    },
                                )
                                .unwrap();
                        }
                        (
                            seen.into_inner(),
                            checked.into_inner(),
                            system.evaluations.get(),
                        )
                    };
                    let (plain, _, _) = walk(None);
                    let (sampled, checked, _) = walk(Some(0.1));

                    assert!(
                        sampled.is_sorted_by(|a, b| a.0 < b.0),
                        "each time once, in order"
                    );
                    for n in 1..100 {
                        let t = f64::from(n) * 0.1;
                        assert!(sampled.iter().any(|(at, _)| *at == t), "no sample at {t}");
                    }
                    for step in &plain {
                        assert!(
                            sampled.contains(step),
                            "the step ending at {} moved",
                            step.0
                        );
                    }
                    // The predicate is asked about the start of each target too.
                    let steps: Vec<f64> = sampled.iter().map(|(t, _)| *t).collect();
                    assert!(steps.iter().all(|t| checked.contains(t)));
                    for (t, y) in &sampled {
                        assert!((y.y()[0] - t.cos()).abs() < 1e-6, "at {t}");
                    }
                }

                /// `x < -0.98` holds for 0.4 s around `t = pi`, inside one step.
                #[test]
                fn a_condition_that_holds_only_inside_a_step_stops_the_walk() {
                    let dip = |_: f64, y: &State<1, 2>| {
                        if y.y()[0] < -0.98 {
                            ControlFlow::Break("dip")
                        } else {
                            ControlFlow::Continue(())
                        }
                    };
                    let system = Oscillator::default();
                    let start = || State::new(vector![2.6_f64.cos()], vector![-2.6_f64.sin()]);
                    let stepper = || $solver.stepper(&system, start(), 2.6, 1.0, tol(1e-2));

                    let outcome = stepper().advance_to(3.6, |_, _| {}, dip).unwrap();
                    assert!(
                        matches!(outcome, AdvanceOutcome::Reached),
                        "the ends are outside"
                    );

                    let last = Cell::new(0.0);
                    let mut stepper = stepper().sample_every(0.1);
                    let outcome = stepper.advance_to(3.6, |t, _| last.set(t), dip).unwrap();
                    assert!(matches!(outcome, AdvanceOutcome::Event { reason: "dip" }));
                    // acos(-0.98) = 2.941, so 3.0 is the first multiple past it.
                    assert!((stepper.t() - 3.0).abs() < 1e-12, "at {}", stepper.t());
                    assert_eq!(last.get(), stepper.t(), "nothing is offered after it");
                    assert!((stepper.state().y()[0] - 3.0_f64.cos()).abs() < 1e-2);

                    // The walk can go on from there.
                    let end = stepper
                        .advance_to(5.0, |_, _| {}, |_, _| ControlFlow::<()>::Continue(()))
                        .unwrap();
                    assert!(matches!(end, AdvanceOutcome::Reached));
                    assert!((stepper.state().y()[0] - 5.0_f64.cos()).abs() < 5e-2);
                }

                /// `x` falls through zero at `pi / 2`.
                struct Zero;
                impl RootEvent<State<1, 2>> for Zero {
                    fn value(&self, _t: f64, y: &State<1, 2>) -> f64 {
                        y.y()[0]
                    }
                }

                #[test]
                fn samples_are_offered_up_to_a_root_and_not_past_it() {
                    let system = Oscillator::default();
                    let events: [&dyn RootEvent<State<1, 2>>; 1] = [&Zero];
                    let mut slots = [RootSlot::new()];
                    let mut roots =
                        RootSet::new(&events, &mut slots, RootSearch::default()).unwrap();
                    let seen = RefCell::new(Vec::new());
                    let mut stepper = $solver
                        .stepper(&system, at_cosine(), 0.0, 1.0, tol(1e-7))
                        .sample_every(0.1);
                    let outcome = stepper
                        .advance_to_roots(
                            3.0,
                            |t, y| seen.borrow_mut().push((t, y.y()[0])),
                            |_, _| ControlFlow::<()>::Continue(()),
                            &mut roots,
                        )
                        .unwrap();
                    assert!(matches!(outcome, RootOutcome::Roots { .. }));
                    assert!((stepper.t() - core::f64::consts::FRAC_PI_2).abs() < 2e-3);
                    let seen = seen.into_inner();
                    for n in 1..=15 {
                        let t = f64::from(n) * 0.1;
                        assert!(seen.iter().any(|(at, _)| *at == t), "no sample at {t}");
                    }
                    for (t, x) in seen {
                        assert!(t < stepper.t(), "offered {t}, past the root");
                        assert!((x - t.cos()).abs() < 1e-5, "at {t}: {x}");
                    }
                }

                #[test]
                fn a_break_before_a_root_leaves_no_hit() {
                    let system = Oscillator::default();
                    let events: [&dyn RootEvent<State<1, 2>>; 1] = [&Zero];
                    let mut slots = [RootSlot::new()];
                    let mut roots =
                        RootSet::new(&events, &mut slots, RootSearch::default()).unwrap();
                    let mut stepper = $solver
                        .stepper(
                            &system,
                            State::new(vector![1.4_f64.cos()], vector![-1.4_f64.sin()]),
                            1.4,
                            0.4,
                            tol(1e-2),
                        )
                        .sample_every(0.1);
                    let outcome = stepper
                        .advance_to_roots(
                            1.8,
                            |_, _| {},
                            |t, _| {
                                if t > 1.45 {
                                    ControlFlow::Break("early")
                                } else {
                                    ControlFlow::Continue(())
                                }
                            },
                            &mut roots,
                        )
                        .unwrap();
                    assert!(matches!(outcome, RootOutcome::Event { reason: "early" }));
                    assert!((stepper.t() - 1.5).abs() < 1e-12);
                    assert_eq!(roots.hits().count(), 0);

                    // The root is still found by the walk that goes on.
                    let outcome = stepper
                        .advance_to_roots(
                            1.8,
                            |_, _| {},
                            |_, _| ControlFlow::<()>::Continue(()),
                            &mut roots,
                        )
                        .unwrap();
                    assert!(matches!(outcome, RootOutcome::Roots { .. }));
                    assert!((stepper.t() - core::f64::consts::FRAC_PI_2).abs() < 1e-2);
                }

                /// `x`, whose projection gives NaN for a time past `bad_from`.
                #[derive(Clone, Debug)]
                struct Breaking {
                    x: State<1, 2>,
                    bad_from: f64,
                }

                impl OdeState for Breaking {
                    fn zero_like(&self) -> Self {
                        Self { x: self.x.zero_like(), ..*self }
                    }
                    fn axpy(&self, scale: f64, other: &Self) -> Self {
                        Self { x: self.x.axpy(scale, &other.x), ..*self }
                    }
                    fn scale(&self, factor: f64) -> Self {
                        Self { x: self.x.scale(factor), ..*self }
                    }
                    fn is_finite(&self) -> bool {
                        self.x.is_finite()
                    }
                    fn error_norm(&self, y_next: &Self, error: &Self, tol: &Tolerances) -> f64 {
                        self.x.error_norm(&y_next.x, &error.x, tol)
                    }
                    fn project(&mut self, t: f64) -> Projection {
                        if t > self.bad_from {
                            self.x = self.x.scale(f64::NAN);
                            return Projection::Changed;
                        }
                        Projection::Unchanged
                    }
                }

                struct BreakingOscillator;
                impl DynamicalSystem for BreakingOscillator {
                    type State = Breaking;
                    fn derivatives(&self, _t: f64, s: &Breaking) -> Breaking {
                        Breaking { x: State::from_derivative(*s.x.dy(), -s.x.y()), ..*s }
                    }
                }

                impl RootEvent<Breaking> for Zero {
                    fn value(&self, _t: f64, y: &Breaking) -> f64 {
                        y.x.y()[0]
                    }
                }

                /// A step from 1.4 to 1.8, over the root at `pi / 2`.
                fn breaking_from(bad_from: f64) -> Breaking {
                    Breaking {
                        x: State::new(vector![1.4_f64.cos()], vector![-1.4_f64.sin()]),
                        bad_from,
                    }
                }

                #[test]
                fn a_break_inside_a_step_comes_before_the_end_it_does_not_reach() {
                    let stop = |t: f64, _: &Breaking| {
                        if t > 1.45 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
                    };
                    // 1.5 is a sample, 1.8 the end of the step.
                    let stepper = || {
                        $solver
                            .stepper(&BreakingOscillator, breaking_from(1.55), 1.4, 0.4, tol(1e-2))
                            .sample_every(0.1)
                    };
                    let mut plain = stepper();
                    let outcome = plain.advance_to(1.8, |_, _| {}, stop).unwrap();
                    assert!(matches!(outcome, AdvanceOutcome::Event { .. }));
                    assert!((plain.t() - 1.5).abs() < 1e-12);

                    let events: [&dyn RootEvent<Breaking>; 1] = [&Zero];
                    let mut slots = [RootSlot::new()];
                    let mut roots = RootSet::new(&events, &mut slots, RootSearch::default()).unwrap();
                    let mut rooted = stepper();
                    let outcome = rooted.advance_to_roots(1.8, |_, _| {}, stop, &mut roots).unwrap();
                    assert!(matches!(outcome, RootOutcome::Event { .. }));
                    assert!((rooted.t() - 1.5).abs() < 1e-12);
                }

                #[test]
                fn a_sample_that_is_not_finite_leaves_no_hit() {
                    let events: [&dyn RootEvent<Breaking>; 1] = [&Zero];
                    let mut slots = [RootSlot::new()];
                    let mut roots = RootSet::new(&events, &mut slots, RootSearch::default()).unwrap();
                    let mut stepper = $solver
                        .stepper(&BreakingOscillator, breaking_from(1.45), 1.4, 0.4, tol(1e-2))
                        .sample_every(0.1);
                    let result = stepper.advance_to_roots(
                        1.8,
                        |_, _| {},
                        |_, _| ControlFlow::<()>::Continue(()),
                        &mut roots,
                    );
                    assert!(
                        matches!(result, Err(IntegrationError::NonFiniteState { t }) if (t - 1.5).abs() < 1e-12)
                    );
                    assert_eq!(roots.hits().count(), 0);
                    assert_eq!(stepper.t(), 1.4, "the walk stays where it was");
                }

                /// The guard of the root at `pi / 2` holds on to that time until
                /// the walk has moved on, and a sample it stops at is a move.
                #[test]
                fn stopping_at_a_sample_moves_the_guards_on() {
                    let system = Oscillator::default();
                    let events: [&dyn RootEvent<State<1, 2>>; 1] = [&Zero];
                    let mut slots = [RootSlot::new()];
                    let mut roots = RootSet::new(&events, &mut slots, RootSearch::default()).unwrap();
                    let mut stepper = $solver
                        .stepper(&system, at_cosine(), 0.0, 1.0, tol(1e-7))
                        .sample_every(0.1);
                    let go_on = |_: f64, _: &State<1, 2>| ControlFlow::<()>::Continue(());
                    let _ = stepper.advance_to_roots(3.0, |_, _| {}, go_on, &mut roots).unwrap();
                    assert!(roots.guard(0).is_on_boundary());

                    let outcome = stepper
                        .advance_to_roots(
                            3.0,
                            |_, _| {},
                            |t, _| {
                                if t > 1.65 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
                            },
                            &mut roots,
                        )
                        .unwrap();
                    assert!(matches!(outcome, RootOutcome::Event { .. }));
                    assert!((stepper.t() - 1.7).abs() < 1e-12);
                    assert!(!roots.guard(0).is_on_boundary());
                }

                #[test]
                fn an_interval_that_cannot_advance_is_refused() {
                    for interval in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                        let system = Oscillator::default();
                        let result = $solver
                            .stepper(&system, at_cosine(), 0.0, 0.1, tol(1e-9))
                            .sample_every(interval)
                            .advance_to(1.0, |_, _| {}, |_, _| ControlFlow::<()>::Continue(()));
                        assert!(
                            matches!(result, Err(IntegrationError::InvalidStepSize { .. })),
                            "{interval}"
                        );
                    }
                }

                /// A state whose second component must be 1, drifting off it.
                #[derive(Clone, Debug, PartialEq)]
                struct Pinned(State<1, 2>);

                impl OdeState for Pinned {
                    fn zero_like(&self) -> Self {
                        Pinned(self.0.zero_like())
                    }
                    fn axpy(&self, scale: f64, other: &Self) -> Self {
                        Pinned(self.0.axpy(scale, &other.0))
                    }
                    fn scale(&self, factor: f64) -> Self {
                        Pinned(self.0.scale(factor))
                    }
                    fn is_finite(&self) -> bool {
                        self.0.is_finite()
                    }
                    fn error_norm(&self, y_next: &Self, error: &Self, tol: &Tolerances) -> f64 {
                        self.0.error_norm(&y_next.0, &error.0, tol)
                    }
                    fn project(&mut self, _t: f64) -> Projection {
                        self.0 = State::new(*self.0.y(), vector![1.0]);
                        Projection::Changed
                    }
                }

                struct Drift;
                impl DynamicalSystem for Drift {
                    type State = Pinned;
                    fn derivatives(&self, _t: f64, s: &Pinned) -> Pinned {
                        Pinned(State::from_derivative(*s.0.dy(), vector![0.01]))
                    }
                }

                #[test]
                fn samples_are_projected() {
                    let _ = $solver
                        .stepper(
                            &Drift,
                            Pinned(State::new(vector![0.0], vector![1.0])),
                            0.0,
                            1.0,
                            tol(1.0),
                        )
                        .sample_every(0.25)
                        .advance_to(
                            1.0,
                            |t, y| assert_eq!(y.0.dy()[0], 1.0, "at {t}"),
                            |_, _| ControlFlow::<()>::Continue(()),
                        )
                        .unwrap();
                }
            }
        };
    }

    sampling_contract!(dp45, DormandPrince, order: 5.0, scipy: [
            (0.35, [1.0013620204044236e+00, 1.5487393989442852e-01, -1.8476244282683305e-01, 4.6609206980174137e-03, 1.0945178912970768e+00, 3.0935442663537427e-01]),
            (0.5, [9.9215805733896134e-01, 3.1701839249169511e-01, -1.3651777420226463e-01, -1.2580289012163920e-01, 1.0640604858322016e+00, 3.3272810945325809e-01]),
            (0.65, [9.6418438233516168e-01, 4.7318146667337058e-01, -8.5296943123175276e-02, -2.4511339562584628e-01, 1.0154281347388354e+00, 3.4907750070557714e-01]),
    ]);
    sampling_contract!(dop853, Dop853, order: 8.0, scipy: [
            (0.35, [1.0013635248471873e+00, 1.5487335108216391e-01, -1.8476292341718784e-01, 4.6632618303891760e-03, 1.0945222408232271e+00, 3.0935493779818624e-01]),
            (0.5, [9.9216035013718717e-01, 3.1701878660724075e-01, -1.3651816689457996e-01, -1.2578814231456148e-01, 1.0640642804232550e+00, 3.3272579405836578e-01]),
            (0.65, [9.6418717659075104e-01, 4.7318258058921747e-01, -8.5297275540295092e-02, -2.4509382197425106e-01, 1.0154293642883852e+00, 3.4907354053450340e-01]),
    ]);

    /// DP45 has its interpolant from the stages it computed. DOP853 evaluates
    /// three stages more, and the fourth is the next step's first.
    #[test]
    fn extra_derivative_evaluations_per_step() {
        let count = |sample: Option<f64>, dop853: bool| {
            let system = Oscillator::default();
            let steps = Cell::new(0);
            let on_step = |_: f64, _: &State<1, 2>| steps.set(steps.get() + 1);
            let go_on = |_: f64, _: &State<1, 2>| ControlFlow::<()>::Continue(());
            if dop853 {
                let mut s = Dop853.stepper(&system, at_cosine(), 0.0, 1.0, tol(1e-3));
                if let Some(i) = sample {
                    s = s.sample_every(i);
                }
                let _ = s.advance_to(1.0, on_step, go_on).unwrap();
            } else {
                let mut s = DormandPrince.stepper(&system, at_cosine(), 0.0, 1.0, tol(1e-1));
                if let Some(i) = sample {
                    s = s.sample_every(i);
                }
                let _ = s.advance_to(1.0, on_step, go_on).unwrap();
            }
            (steps.get(), system.evaluations.get())
        };
        assert_eq!(count(None, false), (1, 7));
        assert_eq!(count(Some(0.25), false), (4, 7));
        assert_eq!(count(None, true), (1, 12));
        assert_eq!(count(Some(0.25), true), (4, 16));
    }
}
