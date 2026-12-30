//! Joints that move on their own, and the switches that see where they are.
//!
//! A mechanism is a device between the flight software and the spacecraft. The
//! flight software sets it off, and learns no more than what a sensor on the
//! joint tells it; where the joint really is, and that it failed, is known to
//! the simulation alone.
//!
//! The mechanism and the switch know nothing of each other: a joint may have any
//! number of switches, or none, and a switch reads any joint.
//!
//! The motion is prescribed. It neither pushes back on the spacecraft nor changes
//! its inertia or the area that drag and solar radiation pressure act on.

use thiserror::Error;

/// Where a joint is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointPosition {
    /// How far a hinge has turned [rad].
    RotationRad(f64),
}

/// How a [`OneShotRamp`] fails. Decided before it is triggered.
#[derive(Debug, Clone, PartialEq)]
pub enum OneShotFault {
    /// Triggered, the joint stays where it is, as when a hold-down does not let go.
    NoRelease,
    /// The joint stops for good on its way, at this angle [rad].
    StuckAtRad(f64),
}

/// Why a [`OneShotRamp`] cannot be built.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum OneShotRampError {
    #[error(
        "the angles a joint turns from and to must be finite and different, got {:.4} and {:.4} deg",
        from.to_degrees(),
        to.to_degrees()
    )]
    Angles { from: f64, to: f64 },
    #[error("the duration must be positive and finite, got {0} s")]
    Duration(f64),
    #[error("a joint gets stuck between the angles it turns from and to, got {:.4} deg", .0.to_degrees())]
    StuckAngle(f64),
}

/// The motion of a [`OneShotRamp`].
#[derive(Debug, Clone, PartialEq)]
pub struct OneShotRampSpec {
    /// Where the joint is until the mechanism is triggered [rad].
    pub from_rad: f64,
    /// Where it comes to rest [rad].
    pub to_rad: f64,
    /// Time from one to the other [s].
    pub duration_s: f64,
    pub fault: Option<OneShotFault>,
}

/// A mechanism that turns a hinge once, at a constant rate: a solar array wing, a
/// boom or a cover that a hold-down releases.
#[derive(Debug, Clone, PartialEq)]
pub struct OneShotRamp {
    spec: OneShotRampSpec,
    triggered_at: Option<f64>,
}

impl OneShotRamp {
    pub fn new(spec: OneShotRampSpec) -> Result<Self, OneShotRampError> {
        let (from, to) = (spec.from_rad, spec.to_rad);
        // The difference as well: two finite angles can be too far apart for it.
        if !(to - from).is_finite() || from == to {
            return Err(OneShotRampError::Angles { from, to });
        }
        if !(spec.duration_s.is_finite() && spec.duration_s > 0.0) {
            return Err(OneShotRampError::Duration(spec.duration_s));
        }
        // Neither end: at the first it is `NoRelease`, and at the last it has not failed.
        if let Some(OneShotFault::StuckAtRad(angle)) = spec.fault
            && !(from.min(to) < angle && angle < from.max(to))
        {
            return Err(OneShotRampError::StuckAngle(angle));
        }
        Ok(Self {
            spec,
            triggered_at: None,
        })
    }

    pub fn spec(&self) -> &OneShotRampSpec {
        &self.spec
    }

    /// Set the joint moving at `t` [s].
    ///
    /// Only the first time counts: what is released once cannot be released again,
    /// and a stuck joint does not come free.
    ///
    /// # Panics
    ///
    /// Panics unless `t` is finite: no later instant would come after it.
    pub fn trigger(&mut self, t: f64) {
        assert!(t.is_finite(), "cannot trigger a mechanism at t = {t}");
        self.triggered_at.get_or_insert(t);
    }

    /// When it was first triggered [s].
    pub fn triggered_at(&self) -> Option<f64> {
        self.triggered_at
    }

    /// Where the joint is at `t` [s].
    ///
    /// Read from the time of the trigger rather than stepped, so how often it is
    /// asked does not change the motion.
    ///
    /// # Panics
    ///
    /// Panics if `t` is NaN, which is neither before nor after the motion.
    pub fn position_at(&self, t: f64) -> JointPosition {
        let OneShotRampSpec {
            from_rad,
            to_rad,
            duration_s,
            ..
        } = self.spec;
        JointPosition::RotationRad(match self.time_since_trigger(t) {
            None => from_rad,
            // The angle as given, not as the rate adds up to.
            Some(_) if self.is_at_rest(t) => self.rest_rad(),
            Some(elapsed) => from_rad + elapsed / duration_s * (to_rad - from_rad),
        })
    }

    /// Whether the joint has stopped short by `t` [s].
    ///
    /// Not before it shows: a joint that will get stuck moves as any other until it
    /// does.
    ///
    /// # Panics
    ///
    /// Panics if `t` is NaN.
    pub fn is_faulted_at(&self, t: f64) -> bool {
        self.is_at_rest(t) && self.spec.fault.is_some()
    }

    /// Whether the joint has been triggered and moves no more at `t`.
    ///
    /// At the instant it is due to stop, too, however that is worked out: 0.1 s after
    /// 100.0 s, `100.1 - 100.0` is less than `0.1`. The same rounding could otherwise
    /// put the joint past the angle it gets stuck at just before it stops.
    fn is_at_rest(&self, t: f64) -> bool {
        self.time_since_trigger(t).is_some_and(|elapsed| {
            let travel = self.travel_s();
            // A few roundings of the times that `elapsed` is the difference of, but never
            // a good part of the motion: at t = 1e9 s they come to more than a microsecond.
            let slack = (8.0 * f64::EPSILON * t.abs().max(travel)).min(1e-3 * travel);
            // The nearest time to the end is the end, however far off it is.
            let due = self.triggered_at.is_some_and(|start| t >= start + travel);
            elapsed + slack >= travel || (elapsed > 0.0 && due)
        })
    }

    fn time_since_trigger(&self, t: f64) -> Option<f64> {
        assert!(!t.is_nan(), "cannot read a mechanism at t = NaN");
        self.triggered_at
            .map(|start| t - start)
            .filter(|elapsed| *elapsed >= 0.0)
    }

    /// Where the joint comes to rest once triggered [rad].
    fn rest_rad(&self) -> f64 {
        match self.spec.fault {
            None => self.spec.to_rad,
            Some(OneShotFault::NoRelease) => self.spec.from_rad,
            Some(OneShotFault::StuckAtRad(angle)) => angle,
        }
    }

    /// How long the joint moves once triggered [s].
    fn travel_s(&self) -> f64 {
        let OneShotRampSpec {
            from_rad,
            to_rad,
            duration_s,
            ..
        } = self.spec;
        (self.rest_rad() - from_rad) / (to_rad - from_rad) * duration_s
    }
}

/// The side of its position on which a [`LimitSwitch`] is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitDirection {
    /// Closed at the position and beyond, as the coordinate grows.
    Increasing,
    /// Closed at the position and beyond, as the coordinate shrinks.
    Decreasing,
}

/// A switch that a joint closes when it gets to a position.
///
/// It sees the joint and not what moves it, so a joint that got stuck reads the
/// same as one still on its way: telling them apart takes a timeout.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitSwitch {
    at: JointPosition,
    direction: LimitDirection,
}

/// The position of a [`LimitSwitch`] is not finite: it would read the same wherever
/// the joint is.
#[derive(Debug, Clone, PartialEq, Error)]
#[error("a limit switch must be at a finite position")]
pub struct LimitSwitchError;

impl LimitSwitch {
    pub fn new(at: JointPosition, direction: LimitDirection) -> Result<Self, LimitSwitchError> {
        let JointPosition::RotationRad(angle) = at;
        if !angle.is_finite() {
            return Err(LimitSwitchError);
        }
        Ok(Self { at, direction })
    }

    pub fn is_closed(&self, joint: JointPosition) -> bool {
        let (JointPosition::RotationRad(at), JointPosition::RotationRad(joint)) = (self.at, joint);
        match self.direction {
            LimitDirection::Increasing => joint >= at,
            LimitDirection::Decreasing => joint <= at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0 to 90 deg in 30 s, i.e. 3 deg/s.
    fn wing_spec() -> OneShotRampSpec {
        OneShotRampSpec {
            from_rad: 0.0,
            to_rad: 90f64.to_radians(),
            duration_s: 30.0,
            fault: None,
        }
    }

    fn wing(fault: Option<OneShotFault>) -> OneShotRamp {
        OneShotRamp::new(OneShotRampSpec {
            fault,
            ..wing_spec()
        })
        .unwrap()
    }

    fn end_switch() -> LimitSwitch {
        LimitSwitch::new(
            JointPosition::RotationRad(90f64.to_radians()),
            LimitDirection::Increasing,
        )
        .unwrap()
    }

    #[track_caller]
    fn assert_deg(position: JointPosition, expected: f64) {
        let JointPosition::RotationRad(angle) = position;
        let actual = angle.to_degrees();
        assert!(
            (actual - expected).abs() < 1e-9,
            "{actual} deg, expected {expected}"
        );
    }

    #[test]
    fn stays_where_it_is_until_triggered() {
        for fault in [None, Some(OneShotFault::NoRelease)] {
            let wing = wing(fault);
            assert_deg(wing.position_at(1e6), 0.0);
            assert!(!wing.is_faulted_at(1e6));
        }
    }

    #[test]
    fn turns_at_a_constant_rate_and_rests_at_the_end() {
        let mut wing = wing(None);
        wing.trigger(100.0);
        // An instant before the trigger is still answered as it was then.
        for (t, deg) in [(99.0, 0.0), (100.0, 0.0), (110.0, 30.0), (129.0, 87.0)] {
            assert_deg(wing.position_at(t), deg);
        }
        for t in [130.0, 1e6] {
            // To the bit, so that a switch at the end closes.
            assert_eq!(
                wing.position_at(t),
                JointPosition::RotationRad(wing.spec().to_rad)
            );
            assert!(!wing.is_faulted_at(t));
        }
    }

    /// `(start + duration_s) - start` is less than `duration_s` for each of these.
    #[test]
    fn gets_there_at_the_very_instant_it_is_due() {
        for (start, duration_s) in [(100.0, 0.1), (86400.3, 0.7)] {
            let spec = |fault| OneShotRampSpec {
                duration_s,
                fault,
                ..wing_spec()
            };
            let mut wing = OneShotRamp::new(spec(None)).unwrap();
            wing.trigger(start);
            assert!(
                end_switch().is_closed(wing.position_at(start + duration_s)),
                "{duration_s} s from {start} s"
            );
            assert!(!end_switch().is_closed(wing.position_at(start + duration_s - 1e-6)));

            let halfway = OneShotFault::StuckAtRad(45f64.to_radians());
            let mut stuck = OneShotRamp::new(spec(Some(halfway))).unwrap();
            stuck.trigger(start);
            assert!(stuck.is_faulted_at(start + duration_s / 2.0));
        }
    }

    /// 1e-6 s is a few steps of the times that can be told apart at 1e9 s.
    #[test]
    fn a_motion_as_short_as_the_rounding_still_takes_its_time() {
        let mut wing = OneShotRamp::new(OneShotRampSpec {
            duration_s: 1e-6,
            ..wing_spec()
        })
        .unwrap();
        wing.trigger(1e9);
        assert_deg(wing.position_at(1e9), 0.0);
        assert!(!end_switch().is_closed(wing.position_at(1e9 + 5e-7)));
        // The nearest time to the end is 0.95 of the way there.
        assert!(end_switch().is_closed(wing.position_at(1e9 + 1e-6)));

        let mut stuck = OneShotRamp::new(OneShotRampSpec {
            duration_s: 2e-6,
            fault: Some(OneShotFault::StuckAtRad(45f64.to_radians())),
            ..wing_spec()
        })
        .unwrap();
        stuck.trigger(1e9);
        assert!(!stuck.is_faulted_at(1e9 + 5e-7));
        assert!(stuck.is_faulted_at(1e9 + 1e-6));
    }

    /// The rate alone would have it at 0.19999999999999996 rad just before 8 s.
    #[test]
    fn does_not_pass_the_angle_it_gets_stuck_at() {
        let mut boom = OneShotRamp::new(OneShotRampSpec {
            from_rad: 1.0,
            to_rad: -2.0,
            duration_s: 30.0,
            fault: Some(OneShotFault::StuckAtRad(0.2)),
        })
        .unwrap();
        boom.trigger(0.0);
        let mut t = 8.0f64;
        for _ in 0..64 {
            let JointPosition::RotationRad(angle) = boom.position_at(t);
            assert!(angle >= 0.2, "{angle} rad at {t} s");
            t = t.next_down();
        }
    }

    #[test]
    #[should_panic(expected = "NaN")]
    fn a_healthy_mechanism_has_no_answer_at_nan_either() {
        wing(None).is_faulted_at(f64::NAN);
    }

    #[test]
    fn a_switch_is_at_a_finite_position() {
        for at in [f64::NAN, f64::INFINITY] {
            let at = JointPosition::RotationRad(at);
            assert!(LimitSwitch::new(at, LimitDirection::Increasing).is_err());
        }
    }

    #[test]
    fn a_joint_can_turn_to_a_smaller_angle() {
        let spec = OneShotRampSpec {
            from_rad: 2.0,
            to_rad: -1.0,
            duration_s: 6.0,
            fault: Some(OneShotFault::StuckAtRad(0.5)),
        };
        let mut boom = OneShotRamp::new(spec).unwrap();
        boom.trigger(0.0);
        assert_deg(boom.position_at(2.0), 1f64.to_degrees());
        assert!(!boom.is_faulted_at(2.9));
        assert!(boom.is_faulted_at(3.0));
        assert_eq!(boom.position_at(6.0), JointPosition::RotationRad(0.5));
    }

    #[test]
    fn a_joint_that_is_not_released_faults_when_triggered() {
        let mut wing = wing(Some(OneShotFault::NoRelease));
        wing.trigger(100.0);
        assert!(!wing.is_faulted_at(99.0));
        for t in [100.0, 130.0, 1e6] {
            assert_deg(wing.position_at(t), 0.0);
            assert!(wing.is_faulted_at(t));
        }
    }

    #[test]
    fn a_stuck_joint_moves_as_any_other_until_it_stops() {
        // 36 deg at 3 deg/s: 12 s.
        let mut wing = wing(Some(OneShotFault::StuckAtRad(36f64.to_radians())));
        wing.trigger(100.0);
        assert_deg(wing.position_at(110.0), 30.0);
        assert!(!wing.is_faulted_at(111.9));
        assert!(wing.is_faulted_at(112.1));
        assert_eq!(
            wing.position_at(130.0),
            JointPosition::RotationRad(36f64.to_radians())
        );
    }

    #[test]
    fn a_second_trigger_changes_nothing() {
        let mut wing = wing(None);
        wing.trigger(100.0);
        let once = wing.clone();
        wing.trigger(120.0);
        assert_eq!(wing, once);
        assert_eq!(wing.triggered_at(), Some(100.0));
    }

    #[test]
    fn refuses_a_motion_that_cannot_be() {
        for (from_rad, to_rad) in [
            (1.0, 1.0),
            (f64::NAN, 1.0),
            (0.0, f64::INFINITY),
            (-f64::MAX, f64::MAX),
        ] {
            let spec = OneShotRampSpec {
                from_rad,
                to_rad,
                ..wing_spec()
            };
            assert!(matches!(
                OneShotRamp::new(spec),
                Err(OneShotRampError::Angles { .. })
            ));
        }
        for duration_s in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let spec = OneShotRampSpec {
                duration_s,
                ..wing_spec()
            };
            assert!(matches!(
                OneShotRamp::new(spec),
                Err(OneShotRampError::Duration(_))
            ));
        }
        for angle in [0.0, 90f64.to_radians(), -0.1, 2.0, f64::NAN] {
            let spec = OneShotRampSpec {
                fault: Some(OneShotFault::StuckAtRad(angle)),
                ..wing_spec()
            };
            assert!(matches!(
                OneShotRamp::new(spec),
                Err(OneShotRampError::StuckAngle(_))
            ));
        }
    }

    #[test]
    #[should_panic(expected = "t = NaN")]
    fn an_instant_that_is_no_number_is_not_an_answer() {
        wing(None).position_at(f64::NAN);
    }

    #[test]
    fn a_switch_closes_at_its_position_and_stays_closed_beyond() {
        let at = JointPosition::RotationRad(1.0);
        for (direction, below, beyond) in [
            (LimitDirection::Increasing, false, true),
            (LimitDirection::Decreasing, true, false),
        ] {
            let switch = LimitSwitch::new(at, direction).unwrap();
            assert_eq!(switch.is_closed(JointPosition::RotationRad(0.9)), below);
            assert!(switch.is_closed(at));
            assert_eq!(switch.is_closed(JointPosition::RotationRad(1.1)), beyond);
        }
    }

    /// What the flight software goes by: the switch closes for the wing that opened,
    /// and stays open for one that failed, as for one still on its way.
    #[test]
    fn the_switch_at_the_end_closes_only_for_a_joint_that_gets_there() {
        for (fault, closed_at_the_end) in [
            (None, true),
            (Some(OneShotFault::NoRelease), false),
            (Some(OneShotFault::StuckAtRad(1.0)), false),
        ] {
            let mut wing = wing(fault);
            wing.trigger(0.0);
            assert!(!end_switch().is_closed(wing.position_at(29.9)));
            assert_eq!(
                end_switch().is_closed(wing.position_at(30.0)),
                closed_at_the_end
            );
        }
    }
}
