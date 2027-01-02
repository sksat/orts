//! The digital autopilot that turned the spacecraft with the service module's
//! jets, as the command module's computer ran it on Apollo 11: [Comanche 055],
//! its RCS-CSM DIGITAL AUTOPILOT, AUTOMATIC MANEUVERS and JET SELECTION LOGIC.
//! The names it has for things are in capitals here.
//!
//! Ten times a second it reads the gimbal angles of the guidance platform. It has
//! no gyro for the rates, and estimates them from how the angles change and from
//! what it fired itself. Attitude and rate together then decide whether to fire.
//!
//! It works in the axes through the jets, which are turned from the body's about
//! x by [`QUAD_ROTATION`]. Left out are its rounding to 15 bits, other than of the
//! angles it reads, and what it does for translation and for the hand controller.
//!
//! [Comanche 055]: https://github.com/virtualagc/virtualagc/tree/master/Comanche055

use crate::coast::Quad::{self, A, B, C, D};
use crate::frames::angle_difference;
use crate::nasa::rcs::QUAD_ROTATION;

/// [s]
pub const CYCLE: f64 = 0.1;
/// The shortest and the longest that it fires in a cycle [s].
const SHORTEST: f64 = 0.014;
const LONGEST: f64 = CYCLE;
/// A step of the angles that it reads [deg].
const ANGLE_STEP: f64 = 360.0 / 32_768.0;
/// What it takes the torque of a jet for [N·m]: 700 ft·lbf.
const TORQUE: f64 = 700.0 * 0.3048 * 4.448_221_615;
/// How much of the time it works out for a change of rate it fires, so as not to
/// overshoot: in the scaling of J/M.
const SHARE: f64 = 0.8;
/// Gains of the filter that estimates the rates (GAIN1, and GAIN2 as 1/s). When it
/// is turned on, the filter starts with the last ones, and goes on to the next
/// every cycle. It fires only once it has come to the first.
#[expect(clippy::approx_constant, reason = "0.3180 is not 1/π")]
const GAINS: [(f64, f64); 11] = [
    (0.0640, 0.016),
    (0.3180, 0.454),
    (0.3452, 0.545),
    (0.3774, 0.666),
    (0.4161, 0.832),
    (0.4634, 1.069),
    (0.5223, 1.422),
    (0.5970, 1.985),
    (0.6933, 2.955),
    (0.8151, 4.817),
    (0.9342, 8.683),
];

/// The autopilot, holding an attitude or rolling on from it.
#[derive(Debug, Clone)]
pub struct Autopilot {
    /// How far the spacecraft may turn about each axis [deg] (ADB).
    pub deadband: f64,
    /// The quads it fires. Where it does without one of a pair, it makes do with
    /// the other one's jet.
    pub quads: Vec<Quad>,
    /// Angles of the gimbals to hold [deg], roll, pitch and yaw (THETADX).
    desired: [f64; 3],
    /// How fast the desired roll moves on [deg/s] (WBODY, and DELCDUX for a
    /// cycle).
    roll_rate: f64,
    /// Angular acceleration by one jet [deg/s²], as it takes it to be.
    per_jet: [f64; 3],
    /// Which of the [`GAINS`] is next, after the last one where it has only been
    /// turned on (ATTKALMN).
    gain: usize,
    /// The last angles it read [deg] (RHO).
    angles: [f64; 3],
    /// What it takes the rates for [deg/s] (ADOT), and by how much the angles are
    /// ahead of them [deg] (DRHO).
    rates: [f64; 3],
    ahead: [f64; 3],
    /// The time that one jet still has to fire [s], negative for the other way
    /// (TAU), and had to in the last cycle (DFT).
    left: [f64; 3],
    fired: [f64; 3],
}

/// What to fire in a cycle about an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pulse {
    pub positive: bool,
    /// [s]
    pub time: f64,
}

impl Autopilot {
    /// Turned on to hold the attitude where the gimbals are at `angles` [deg], of a
    /// spacecraft with these moments of inertia [kg·m²].
    ///
    /// The computer has one number for pitch and yaw. It knows them from the
    /// masses that the crew keys in.
    pub fn new(angles: [f64; 3], deadband: f64, quads: &[Quad], moments: [f64; 3]) -> Self {
        let [roll, pitch, yaw] = moments;
        let across = (pitch + yaw) / 2.0;
        let angles = angles.map(read);
        Self {
            deadband,
            quads: quads.to_vec(),
            desired: angles,
            roll_rate: 0.0,
            per_jet: [roll, across, across].map(|moment| (TORQUE / moment).to_degrees()),
            gain: GAINS.len(),
            angles,
            rates: [0.0; 3],
            ahead: [0.0; 3],
            left: [0.0; 3],
            fired: [0.0; 3],
        }
    }

    /// Roll at `rate` [deg/s] from `angles` [deg] on, whether the spacecraft is
    /// there or not.
    pub fn roll_from(&mut self, angles: [f64; 3], rate: f64) {
        self.desired = angles;
        self.roll_rate = rate;
    }

    /// One cycle, for the gimbal angles [deg]: what to fire about each axis.
    pub fn cycle(&mut self, angles: [f64; 3]) -> [Option<Pulse>; 3] {
        let angles = angles.map(read);
        if self.gain == GAINS.len() {
            self.gain -= 1;
            self.angles = angles;
            return [None; 3];
        }
        let turned =
            self.about_jets([0, 1, 2].map(|i| angle_difference(angles[i], self.angles[i])));
        self.angles = angles;
        self.desired[0] += self.roll_rate * CYCLE;
        let off = self.about_jets([0, 1, 2].map(|i| angle_difference(angles[i], self.desired[i])));
        let (angle_gain, rate_gain) = GAINS[self.gain];
        let starting = self.gain > 0;
        self.gain = self.gain.saturating_sub(1);
        let mut pulses = [None; 3];
        for axis in 0..3 {
            self.ahead[axis] *= 1.0 - angle_gain;
            self.ahead[axis] += turned[axis] - self.rates[axis] * CYCLE;
            self.rates[axis] +=
                rate_gain * self.ahead[axis] + self.per_jet[axis] * self.fired[axis];

            if starting {
                continue;
            }
            let desired = if axis == 0 { self.roll_rate } else { 0.0 };
            let rate = self.rates[axis] - desired;
            if let Some(reach) = rate_to_reach(off[axis], rate, self.deadband) {
                self.left[axis] = SHARE * (reach - rate) / self.per_jet[axis];
            }
            pulses[axis] = self.fire(axis);
        }
        pulses
    }

    /// Small turns of the gimbals as turns about the axes through the jets
    /// (AMGB).
    fn about_jets(&self, [roll, pitch, yaw]: [f64; 3]) -> [f64; 3] {
        let (sin_yaw, cos_yaw) = self.angles[2].to_radians().sin_cos();
        let (sin, cos) = (self.angles[0] - QUAD_ROTATION).to_radians().sin_cos();
        [
            roll + sin_yaw * pitch,
            cos_yaw * cos * pitch + sin * yaw,
            -cos_yaw * sin * pitch + cos * yaw,
        ]
    }

    /// Take what fits into a cycle from the time left to fire about an axis.
    fn fire(&mut self, axis: usize) -> Option<Pulse> {
        let jets = self.jets(axis) as f64;
        let left = self.left[axis];
        if left == 0.0 || jets == 0.0 {
            self.fired[axis] = 0.0;
            return None;
        }
        let time = left.abs() / jets;
        let goes_on = time > LONGEST;
        let time = time.clamp(SHORTEST, LONGEST);
        self.fired[axis] = time * jets * left.signum();
        self.left[axis] = if goes_on {
            left - self.fired[axis]
        } else {
            0.0
        };
        Some(Pulse {
            positive: left > 0.0,
            time,
        })
    }

    /// How many jets turn the spacecraft about an axis.
    fn jets(&self, axis: usize) -> usize {
        let pair = if axis == 2 { [B, D] } else { [A, C] };
        pair.iter().filter(|quad| self.quads.contains(quad)).count()
    }
}

/// An angle as the computer reads it [deg].
fn read(angle: f64) -> f64 {
    (angle / ANGLE_STEP).round() * ANGLE_STEP
}

/// The rate error [deg/s] to fire for at an attitude error [deg] and a rate error,
/// or `None` to leave things as they are: "phase plane switching logic" in
/// AUTOMATIC MANEUVERS, whose regions are named here.
fn rate_to_reach(attitude: f64, rate: f64, deadband: f64) -> Option<f64> {
    /// WL, and the half width H of the zone around it.
    const LIMIT: f64 = 0.4;
    const HALF_WIDTH: f64 = 0.1;
    /// SLOPE and SLOPE2 [1/s].
    const SLOPE: f64 = 0.6;
    const SLOPE_OUTSIDE: f64 = 0.8;
    /// AF: by how much the deadband is wider where there is no rate [deg].
    const FLAT: f64 = 4.0 / 16_384.0 * 180.0;

    // The lower half of the plane is the upper one turned by half a turn.
    if rate < 0.0 {
        return rate_to_reach(-attitude, -rate, deadband).map(|rate| -rate);
    }
    let edge = deadband + FLAT;
    if attitude > edge {
        // R20 and R21.
        return Some((-SLOPE_OUTSIDE * (attitude - edge)).max(-LIMIT));
    }
    if attitude > deadband - (LIMIT + HALF_WIDTH) / SLOPE {
        // R18, or else R23.
        return (rate >= SLOPE * (deadband - attitude)).then_some(0.0);
    }
    if rate > LIMIT + HALF_WIDTH {
        // R22 from above.
        return Some(LIMIT);
    }
    if rate >= -SLOPE * (attitude + edge) || rate >= LIMIT - HALF_WIDTH {
        // R23.
        return None;
    }
    // R24, or else R22 from below.
    Some((-SLOPE_OUTSIDE * (attitude + edge)).min(LIMIT))
}

#[cfg(test)]
mod tests {
    use nalgebra::{UnitQuaternion, Vector3};

    use super::*;
    use crate::coast::quad_axes;
    use crate::frames::attitude_at;

    const ALL: [Quad; 4] = [A, B, C, D];

    /// Of a spacecraft that a jet turns by 0.1°/s², about the body's axes.
    fn turned_on(deadband: f64, quads: &[Quad]) -> Autopilot {
        let moment = TORQUE / 0.1_f64.to_radians();
        Autopilot::new([QUAD_ROTATION, 0.0, 0.0], deadband, quads, [moment; 3])
    }

    /// The same, when it has been on for a while.
    fn holding(deadband: f64, quads: &[Quad]) -> Autopilot {
        Autopilot {
            gain: 0,
            ..turned_on(deadband, quads)
        }
    }

    /// KALUPDT: "initialization of attitude rates using Kalman filter takes 1.1
    /// sec". The estimates are worked out by hand, for a turn by one step a cycle.
    #[test]
    fn it_finds_the_rate_before_it_fires() {
        let mut autopilot = turned_on(0.5, &ALL);
        autopilot.desired[0] -= 90.0;
        let start = autopilot.angles[0];
        let mut cycle = |n: u32| {
            let pulses = autopilot.cycle([start + f64::from(n) * ANGLE_STEP, 0.0, 0.0]);
            (autopilot.rates[0] / ANGLE_STEP, pulses[0])
        };
        assert_eq!(cycle(0), (0.0, None));
        // 8.683 · 1, and then 4.817 · ((1 − 0.8151) · 1 + 1 − 0.8683) more.
        for (n, expected) in [(1, 8.683), (2, 10.2081)] {
            let (rate, pulse) = cycle(n);
            assert!((rate - expected).abs() < 1e-3, "{rate} steps/s");
            assert_eq!(pulse, None);
        }
        for n in 3..=10 {
            assert_eq!(cycle(n).1, None);
        }
        let (rate, pulse) = cycle(11);
        assert!((rate - 10.0).abs() < 0.2, "{rate} steps/s");
        assert!(pulse.is_some());
    }

    /// Against the attitudes that the gimbals are at.
    #[test]
    fn turns_of_the_gimbals_are_turns_about_the_jets() {
        let platform = UnitQuaternion::from_euler_angles(0.3, -0.8, 2.0);
        let angles = [82.0, 229.0, 35.0];
        let autopilot = Autopilot::new(angles, 0.5, &ALL, [1.0; 3]);
        let attitude = attitude_at(angles, &platform);
        for gimbal in 0..3 {
            let mut turn = [0.0; 3];
            turn[gimbal] = 0.01;
            let after = attitude_at([0, 1, 2].map(|i| angles[i] + turn[i]), &platform);
            let turned = quad_axes().inverse() * (attitude.inverse() * after).scaled_axis();
            let about = Vector3::from(autopilot.about_jets(turn));
            let off = (about - turned.map(f64::to_degrees)).norm();
            assert!(off < 1e-5, "gimbal {gimbal}: {about} and {turned}");
        }
    }

    /// At the corners of the regions that the source draws, and to both sides of
    /// its lines. The deadband ends at 0.5° + 0.044°.
    #[test]
    fn the_phase_plane_is_that_of_the_source() {
        for (attitude, rate, reach) in [
            (0.0, 0.0, None),
            // Left alone within the deadband, more so the slower it turns.
            (0.54, 0.0, Some(0.0)),
            (0.49, 0.001, None),
            (0.3, 0.119, None),
            (0.3, 0.121, Some(0.0)),
            (-0.3, 0.45, None),
            // Brought back in, at 0.4°/s at most.
            (0.6, 0.0, Some(-0.8 * (0.6 - 0.5 - 4.0 / 16_384.0 * 180.0))),
            (1.2, 0.0, Some(-0.4)),
            (3.0, 0.3, Some(-0.4)),
            // Turning back already.
            (-0.6, 0.04, None),
            (-3.0, 0.29, Some(0.4)),
            (-3.0, 0.31, None),
            (-3.0, 0.49, None),
            (-3.0, 0.51, Some(0.4)),
        ] {
            let close = |a: Option<f64>, b: Option<f64>| match (a, b) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-12,
                (a, b) => a == b,
            };
            let got = rate_to_reach(attitude, rate, 0.5);
            assert!(
                close(got, reach),
                "({attitude}, {rate}): {got:?}, not {reach:?}"
            );
            if (attitude, rate) != (0.54, 0.0) {
                let got = rate_to_reach(-attitude, -rate, 0.5);
                let reach = reach.map(|rate| -rate);
                assert!(
                    close(got, reach),
                    "-({attitude}, {rate}): {got:?}, not {reach:?}"
                );
            }
        }
    }

    #[test]
    fn it_finds_the_rate_from_the_angles() {
        let mut autopilot = holding(5.0, &[]);
        for cycle in 1..=300 {
            autopilot.cycle([QUAD_ROTATION + 0.01 * f64::from(cycle), 0.0, 0.0]);
        }
        let [roll, pitch, yaw] = autopilot.rates;
        assert!((roll - 0.1).abs() < 0.005, "{roll}°/s");
        assert_eq!([pitch, yaw], [0.0; 2]);
    }

    /// 2° off, it asks for 0.4°/s. Of the 4 s that a jet takes for it, it fires
    /// 0.8, which two jets share.
    #[test]
    fn it_fires_for_as_long_as_a_change_of_rate_takes() {
        for (quads, jets) in [(&ALL[..], 2.0), (&[A, D], 1.0)] {
            let mut autopilot = holding(0.5, quads);
            let off = [QUAD_ROTATION + 2.0, 0.0, 0.0];
            autopilot.angles = off.map(read);
            let [roll, pitch, yaw] = autopilot.cycle(off);
            let pulse = Pulse {
                positive: false,
                time: LONGEST,
            };
            assert_eq!([roll, pitch, yaw], [Some(pulse), None, None]);
            let left = -(0.8 * 4.0 - jets * LONGEST);
            assert!((autopilot.left[0] - left).abs() < 1e-9);
        }
    }

    #[test]
    fn it_fires_no_shorter_than_it_can() {
        // Just outside, as it reads the angle.
        let mut autopilot = holding(0.505, &ALL);
        let off = [QUAD_ROTATION + 0.55, 0.0, 0.0];
        autopilot.angles = off.map(read);
        let [roll, ..] = autopilot.cycle(off);
        assert_eq!(roll.expect("it is outside").time, SHORTEST);
        assert_eq!(autopilot.left[0], 0.0);
    }

    /// Without one of its pair of quads, an axis does with the other.
    #[test]
    fn it_controls_an_axis_without_quads_of_its_own_not_at_all() {
        let mut autopilot = holding(0.5, &[A, C]);
        let off = [QUAD_ROTATION, 2.0, 2.0];
        autopilot.angles = off.map(read);
        let [_, pitch, yaw] = autopilot.cycle(off);
        assert!(pitch.is_some() && yaw.is_none());
    }
}
