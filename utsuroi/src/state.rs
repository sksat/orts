use nalgebra::SVector;

use crate::Tolerances;
#[allow(unused_imports)]
use crate::math::F64Ext;

/// Combine Hairer's DOP853 5th-order and 3rd-order scaled squared error sums
/// (`E = Σ (err5_i / sc_i)²`, `F = Σ (err3_i / sc_i)²`) over `n` components:
///
/// ```text
/// err = E / sqrt(n * (E + 0.01 * F)) = sqrt(E / (n * (1 + 0.01 * F / E)))
/// ```
///
/// Non-finite handling:
/// - Any `NaN` input propagates `NaN` (so adaptive steppers report
///   `IndeterminateErrorNorm`).
/// - `+Inf` in `e_sum` returns `+Inf` (so steppers shrink the step rather than
///   computing `Inf / Inf = NaN`).
/// - `+Inf` in `f_sum` with finite positive `e_sum` falls back to the 5th-order
///   RMS `sqrt(e_sum / n)` so a blown-up 3rd-order difference never masks a
///   non-zero 5th-order error as `0.0`.
/// - `n == 0` or `e_sum <= 0.0` (with non-NaN `f_sum`) returns `0.0`.
pub fn dop853_composite_norm(e_sum: f64, f_sum: f64, n: usize) -> f64 {
    if e_sum.is_nan() || f_sum.is_nan() {
        return f64::NAN;
    }
    if n == 0 {
        return 0.0;
    }
    if !e_sum.is_finite() {
        return f64::INFINITY;
    }
    if e_sum <= 0.0 {
        return 0.0;
    }
    let nf = n as f64;
    if !f_sum.is_finite() {
        return (e_sum / nf).sqrt();
    }
    let ratio = f_sum / e_sum;
    let denom_factor = 1.0 + 0.01 * ratio;
    if !denom_factor.is_finite() {
        return (e_sum / nf).sqrt();
    }
    (e_sum / (nf * denom_factor)).sqrt()
}

/// Combine flat-RMS 5th-order (`a = sqrt(E/n)`) and 3rd-order (`b = sqrt(F/n)`)
/// norms into Hairer's DOP853 composite norm `a / sqrt(1 + 0.01 * (b / a)²)`.
///
/// Algebraically identical to [`dop853_composite_norm`] for any flat RMS state,
/// without squaring `a` directly (avoiding underflow/overflow at extreme scales).
#[inline]
fn combine_dop853_rms(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if !a.is_finite() {
        return f64::INFINITY;
    }
    if a <= 0.0 {
        return 0.0;
    }
    if !b.is_finite() {
        return a;
    }
    let r = b / a;
    let denom = (1.0 + 0.01 * r * r).sqrt();
    if !denom.is_finite() {
        return a;
    }
    a / denom
}

/// Algebraic operations required by generic ODE solvers.
///
/// Types implementing this trait can be used as state vectors in RK4,
/// Dormand-Prince, and other integration methods without the integrator
/// knowing anything about the domain-specific structure.
pub trait OdeState: Clone + Sized {
    /// Create a zero vector with the same shape.
    fn zero_like(&self) -> Self;

    /// Compute `self + scale * other` (AXPY operation).
    fn axpy(&self, scale: f64, other: &Self) -> Self;

    /// Compute `self * factor`.
    fn scale(&self, factor: f64) -> Self;

    /// Check whether all components are finite (not NaN or Inf).
    fn is_finite(&self) -> bool;

    /// Compute the RMS error norm for adaptive step-size control.
    ///
    /// Uses the mixed absolute/relative tolerance formula:
    ///   sc_i = atol + rtol * max(|y_n_i|, |y_{n+1}_i|)
    ///   err = sqrt(1/N * sum((delta_i / sc_i)^2))
    fn error_norm(&self, y_next: &Self, error: &Self, tol: &Tolerances) -> f64;

    /// Compute Hairer's DOP853 composite error norm from the 5th-order
    /// difference `err5` and the 3rd-order difference `err3`.
    ///
    /// For a flat RMS state with `N` components (`E = Σ (err5_i / sc_i)²`,
    /// `F = Σ (err3_i / sc_i)²`), Hairer, Nørsett & Wanner (1993) define
    /// `E / sqrt(N * (E + 0.01 * F))`, which scales as `O(h⁸)` to match the
    /// 8th-order step-size controller.
    ///
    /// The default implementation combines `error_norm(y_next, err5, tol)` and
    /// `error_norm(y_next, err3, tol)`, which is algebraically identical for
    /// any flat RMS state. Composite states that combine sub-states with `max`
    /// (e.g., `SpacecraftState`, `GroupState`, `AugmentedState`) should
    /// override this to apply the composite norm per sub-state before taking
    /// the `max`.
    fn error_norm_composite(
        &self,
        y_next: &Self,
        err5: &Self,
        err3: &Self,
        tol: &Tolerances,
    ) -> f64 {
        let a = self.error_norm(y_next, err5, tol);
        let b = self.error_norm(y_next, err3, tol);
        combine_dop853_rms(a, b)
    }

    /// Post-step projection (e.g., quaternion normalization, bound clamping).
    ///
    /// Integrators call this once per accepted step, on the state that is
    /// about to be published (so callbacks and event checks see the projected
    /// state). It is never called on rejected candidates or on intermediate
    /// stages. The one exception is the low-level `step_full` of the adaptive
    /// solvers, which hands back the raw candidate and its error estimate for
    /// a caller running its own step-size control; projecting an accepted
    /// candidate is then that caller's job.
    ///
    /// The return value tells the integrator whether the state was actually
    /// modified. Adaptive methods with the FSAL property reuse the last stage
    /// derivative as the first stage of the next step; that derivative was
    /// evaluated at the *unprojected* candidate, so it is only valid when the
    /// projection left the state alone. Returning
    /// [`Projection::Unchanged`] after modifying the state therefore feeds the
    /// next step a derivative taken at a different point.
    ///
    /// The default implementation is a no-op and returns
    /// [`Projection::Unchanged`].
    fn project(&mut self, _t: f64) -> Projection {
        Projection::Unchanged
    }
}

/// Whether [`OdeState::project`] modified the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "adaptive integrators must invalidate their FSAL cache when the projection changed the state"]
pub enum Projection {
    /// The state was left exactly as it was; a cached derivative taken at the
    /// unprojected state is still valid.
    Unchanged,
    /// The state was modified; any derivative cached at the unprojected state
    /// must be discarded.
    Changed,
}

impl Projection {
    /// Combine the results of projecting the parts of a composite state:
    /// `Changed` if either part changed.
    pub fn or(self, other: Projection) -> Projection {
        match (self, other) {
            (Projection::Unchanged, Projection::Unchanged) => Projection::Unchanged,
            _ => Projection::Changed,
        }
    }

    /// Whether the projection modified the state.
    pub fn changed(self) -> bool {
        self == Projection::Changed
    }
}

/// N-th order ODE state: `ORDER` vectors of `DIM` components each.
///
/// For a 2nd-order ODE in 3D (e.g., orbital mechanics), `State<3, 2>` holds
/// `[position, velocity]`. For a 1D oscillator, `State<1, 2>` holds `[x, v]`.
/// For a 1st-order ODE, `State<DIM, 1>` holds just `[y]`.
#[derive(Debug, Clone, PartialEq)]
pub struct State<const DIM: usize, const ORDER: usize> {
    pub components: [SVector<f64, DIM>; ORDER],
}

impl<const DIM: usize, const ORDER: usize> OdeState for State<DIM, ORDER> {
    fn zero_like(&self) -> Self {
        State {
            components: [SVector::zeros(); ORDER],
        }
    }

    fn axpy(&self, scale: f64, other: &Self) -> Self {
        let mut components = self.components;
        for (c, (s, o)) in components
            .iter_mut()
            .zip(self.components.iter().zip(other.components.iter()))
        {
            *c = s + scale * o;
        }
        State { components }
    }

    fn scale(&self, factor: f64) -> Self {
        let mut components = self.components;
        for (c, s) in components.iter_mut().zip(self.components.iter()) {
            *c = factor * s;
        }
        State { components }
    }

    fn is_finite(&self) -> bool {
        self.components
            .iter()
            .flat_map(|c| c.iter())
            .all(|v| v.is_finite())
    }

    fn error_norm(&self, y_next: &Self, error: &Self, tol: &Tolerances) -> f64 {
        let mut sum_sq = 0.0;
        let n = DIM * ORDER;

        for i in 0..ORDER {
            for j in 0..DIM {
                let sc = tol.atol
                    + tol.rtol
                        * self.components[i][j]
                            .abs()
                            .max(y_next.components[i][j].abs());
                let e = error.components[i][j] / sc;
                sum_sq += e * e;
            }
        }

        (sum_sq / n as f64).sqrt()
    }

    fn error_norm_composite(
        &self,
        y_next: &Self,
        err5: &Self,
        err3: &Self,
        tol: &Tolerances,
    ) -> f64 {
        let mut e_sum = 0.0;
        let mut f_sum = 0.0;
        let n = DIM * ORDER;

        for i in 0..ORDER {
            for j in 0..DIM {
                let sc = tol.atol
                    + tol.rtol
                        * self.components[i][j]
                            .abs()
                            .max(y_next.components[i][j].abs());
                let e5 = err5.components[i][j] / sc;
                let e3 = err3.components[i][j] / sc;
                e_sum += e5 * e5;
                f_sum += e3 * e3;
            }
        }

        dop853_composite_norm(e_sum, f_sum, n)
    }
}

/// Convenience methods for 2nd-order ODE states (e.g., position + velocity).
impl<const DIM: usize> State<DIM, 2> {
    /// Create a new 2nd-order state from `y` (0th derivative) and `dy` (1st derivative).
    pub fn new(y: SVector<f64, DIM>, dy: SVector<f64, DIM>) -> Self {
        State {
            components: [y, dy],
        }
    }

    /// The 0th-order component (position-like).
    pub fn y(&self) -> &SVector<f64, DIM> {
        &self.components[0]
    }

    /// The 1st-order component (velocity-like).
    pub fn dy(&self) -> &SVector<f64, DIM> {
        &self.components[1]
    }

    /// Mutable access to the 0th-order component.
    pub fn y_mut(&mut self) -> &mut SVector<f64, DIM> {
        &mut self.components[0]
    }

    /// Mutable access to the 1st-order component.
    pub fn dy_mut(&mut self) -> &mut SVector<f64, DIM> {
        &mut self.components[1]
    }

    /// Create a State representing a derivative (dy, ddy).
    ///
    /// In the ODE formulation y = (q, q'), the derivative
    /// dy/dt = (q', q'') has the same type:
    /// - `components[0]` holds dy (1st derivative)
    /// - `components[1]` holds ddy (2nd derivative)
    pub fn from_derivative(dy: SVector<f64, DIM>, ddy: SVector<f64, DIM>) -> Self {
        State {
            components: [dy, ddy],
        }
    }
}

#[cfg(test)]
mod tests {
    use nalgebra::SVector;
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn dop853_composite_norm_matches_hairer_formula_and_edge_cases() {
        // Direct Hairer formula: E / sqrt(n * (E + 0.01 * F))
        let e_sum = 4.0;
        let f_sum = 900.0;
        let n = 6;
        let expected = e_sum / (n as f64 * (e_sum + 0.01 * f_sum)).sqrt();
        let got = dop853_composite_norm(e_sum, f_sum, n);
        assert!((got - expected).abs() < 1e-15, "got {got}, want {expected}");

        // F = 0 reduces to plain 5th-order RMS sqrt(E / n).
        let rms = (e_sum / n as f64).sqrt();
        assert!((dop853_composite_norm(e_sum, 0.0, n) - rms).abs() < 1e-15);

        // E = 0 or n = 0 returns 0 even when F > 0.
        assert_eq!(dop853_composite_norm(0.0, f_sum, n), 0.0);
        assert_eq!(dop853_composite_norm(0.0, 0.0, n), 0.0);
        assert_eq!(dop853_composite_norm(e_sum, f_sum, 0), 0.0);

        // Non-finite inputs: NaN propagates, +Inf in E returns +Inf (not NaN),
        // +Inf in F falls back to 5th-order RMS (never masks E > 0 as 0).
        assert!(dop853_composite_norm(f64::NAN, 1.0, n).is_nan());
        assert!(dop853_composite_norm(1.0, f64::NAN, n).is_nan());
        assert!(dop853_composite_norm(f64::INFINITY, f64::INFINITY, n).is_infinite());
        assert!(dop853_composite_norm(f64::INFINITY, 0.0, n).is_infinite());
        assert!((dop853_composite_norm(e_sum, f64::INFINITY, n) - rms).abs() < 1e-15);

        // State::error_norm_composite matches combine_dop853_rms(error_norm(err5), error_norm(err3)).
        let y = State::<3, 2>::new(
            SVector::from([1.0, 2.0, 3.0]),
            SVector::from([0.5, -0.5, 1.0]),
        );
        let y_next = State::<3, 2>::new(
            SVector::from([1.1, 1.9, 3.1]),
            SVector::from([0.4, -0.6, 1.1]),
        );
        let err5 = State::<3, 2>::new(
            SVector::from([1e-8, 2e-8, -1e-8]),
            SVector::from([3e-8, -2e-8, 1e-8]),
        );
        let err3 = State::<3, 2>::new(
            SVector::from([1e-5, -2e-5, 3e-5]),
            SVector::from([-1e-5, 2e-5, 1e-5]),
        );
        let tol = Tolerances {
            atol: 1e-10,
            rtol: 1e-8,
        };
        let direct = y.error_norm_composite(&y_next, &err5, &err3, &tol);
        let via_rms = combine_dop853_rms(
            y.error_norm(&y_next, &err5, &tol),
            y.error_norm(&y_next, &err3, &tol),
        );
        assert!(
            (direct - via_rms).abs() < 1e-15 * direct.max(1.0),
            "direct={direct}, via_rms={via_rms}"
        );
    }

    proptest! {
        /// axpy(0, other) == self (adding zero doesn't change state)
        #[test]
        fn axpy_zero_is_identity(
            x in -100.0f64..100.0,
            v in -100.0f64..100.0,
            ox in -100.0f64..100.0,
            ov in -100.0f64..100.0,
        ) {
            let state = State::<1, 2>::new(SVector::from([x]), SVector::from([v]));
            let other = State::<1, 2>::new(SVector::from([ox]), SVector::from([ov]));
            let result = state.axpy(0.0, &other);
            prop_assert!((result.y()[0] - x).abs() < 1e-15);
            prop_assert!((result.dy()[0] - v).abs() < 1e-15);
        }

        /// scale(1) == self
        #[test]
        fn scale_one_is_identity(
            x in -100.0f64..100.0,
            v in -100.0f64..100.0,
        ) {
            let state = State::<1, 2>::new(SVector::from([x]), SVector::from([v]));
            let result = state.scale(1.0);
            prop_assert!((result.y()[0] - x).abs() < 1e-15);
            prop_assert!((result.dy()[0] - v).abs() < 1e-15);
        }

        /// scale(a).scale(b) == scale(a*b)
        #[test]
        fn scale_is_multiplicative(
            x in -100.0f64..100.0,
            v in -100.0f64..100.0,
            a in -10.0f64..10.0,
            b in -10.0f64..10.0,
        ) {
            let state = State::<1, 2>::new(SVector::from([x]), SVector::from([v]));
            let left = state.scale(a).scale(b);
            let right = state.scale(a * b);
            prop_assert!((left.y()[0] - right.y()[0]).abs() < 1e-10 * (1.0 + right.y()[0].abs()));
            prop_assert!((left.dy()[0] - right.dy()[0]).abs() < 1e-10 * (1.0 + right.dy()[0].abs()));
        }

        /// axpy(s, other) == self + s * other (linearity)
        #[test]
        fn axpy_is_linear(
            x in -100.0f64..100.0,
            v in -100.0f64..100.0,
            ox in -100.0f64..100.0,
            ov in -100.0f64..100.0,
            s in -10.0f64..10.0,
        ) {
            let state = State::<1, 2>::new(SVector::from([x]), SVector::from([v]));
            let other = State::<1, 2>::new(SVector::from([ox]), SVector::from([ov]));
            let result = state.axpy(s, &other);
            let expected_y = x + s * ox;
            let expected_dy = v + s * ov;
            prop_assert!((result.y()[0] - expected_y).abs() < 1e-10 * (1.0 + expected_y.abs()));
            prop_assert!((result.dy()[0] - expected_dy).abs() < 1e-10 * (1.0 + expected_dy.abs()));
        }

        /// zero_like produces actual zeros
        #[test]
        fn zero_like_is_zero(
            x in -100.0f64..100.0,
            v in -100.0f64..100.0,
        ) {
            let state = State::<1, 2>::new(SVector::from([x]), SVector::from([v]));
            let zero = state.zero_like();
            prop_assert_eq!(zero.y()[0], 0.0);
            prop_assert_eq!(zero.dy()[0], 0.0);
        }

        /// is_finite returns true for finite values, false for NaN/Inf
        #[test]
        fn is_finite_for_finite_values(
            x in -1e300f64..1e300,
            v in -1e300f64..1e300,
        ) {
            let state = State::<1, 2>::new(SVector::from([x]), SVector::from([v]));
            prop_assert!(state.is_finite());
        }
    }
}

/// A dynamical system that can compute state derivatives at a given time.
///
/// The derivative has the same type as the state (standard ODE formulation:
/// for y = [q, q'], dy/dt = [q', q''] is also of type `State`).
pub trait DynamicalSystem {
    /// The state type for this system.
    type State: OdeState;

    fn derivatives(&self, t: f64, state: &Self::State) -> Self::State;

    /// The next time after `t` at which the right-hand side changes
    /// discontinuously, if the system knows one in advance.
    ///
    /// A solver evaluates the right-hand side at stage times of its own
    /// choosing, so a term that switches inside a step is sampled at whichever
    /// stages happen to fall on each side of the switch — and one that switches
    /// on and off between two stages is not sampled at all. A system that knows
    /// when it switches can say so here, and a propagation loop can end its
    /// step there instead.
    ///
    /// Implementations must return a finite time strictly greater than `t`, and
    /// must not report `t` itself. Switches whose time depends on the state
    /// (a limit the trajectory reaches, a threshold it crosses) are not
    /// knowable here and are not reported.
    ///
    /// What a system reports is what it knows on its caller's behalf: the
    /// schedules carried by the parts it holds. A function the caller passed in
    /// — a prescribed trajectory, a prescribed mass — is the caller's own
    /// knowledge, and a caller who wrote a piecewise one already holds its
    /// breakpoints. A propagation loop takes boundaries from both.
    ///
    /// The default answers `None`: a system whose right-hand side is continuous
    /// needs no boundary.
    fn next_discontinuity_after(&self, _t: f64) -> Option<f64> {
        None
    }

    /// Derivatives at `t`, evaluated for the segment the solver is stepping
    /// through.
    ///
    /// A solver reaches this through [`SegmentSystem`], which binds one
    /// segment and forwards [`derivatives`](Self::derivatives) here. A term
    /// that switches on a schedule answers for `segment.start` however late in
    /// the segment `t` falls, which is what keeps the stage on `segment.end`
    /// on the inside of a half-open interval that ends there.
    ///
    /// A term that reads the state keeps reading `state`: a segment fixes a
    /// schedule in time, not a feedback law.
    ///
    /// The default ignores the segment and forwards to
    /// [`derivatives`](Self::derivatives), which is right for every system
    /// whose right-hand side is continuous.
    ///
    /// [`SegmentSystem`]: crate::SegmentSystem
    fn derivatives_in_segment(
        &self,
        _segment: &crate::SegmentContext,
        t: f64,
        state: &Self::State,
    ) -> Self::State {
        self.derivatives(t, state)
    }
}
