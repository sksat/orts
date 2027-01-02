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
//! x by [`QUAD_ROTATION`]. Left out is what it does for translation and for the hand
//! controller. Of its rounding, only that to whole [`ANGLE_STEP`]s is here, which
//! decides when it fires. The tests hold it to what the program itself did when
//! `comanche/record.sh` ran it on an emulator of the computer.
//!
//! [Comanche 055]: https://github.com/virtualagc/virtualagc/tree/master/Comanche055

use crate::coast::Quad::{self, A, B, C, D};
use crate::frames::angle_difference;
use crate::nasa::rcs::QUAD_ROTATION;

/// [s]
pub const CYCLE: f64 = 0.1;
/// A step of the firing times [s]. For a change of rate that takes less, it does not
/// fire at all.
const TIME_STEP: f64 = 1.0 / 1600.0;
/// The shortest, 14 ms, and the longest that it fires in a cycle [`TIME_STEP`].
const SHORTEST: i32 = 23;
const LONGEST: i32 = 160;
/// A step of the angles that it reads, and of the attitude errors [deg].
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
    /// Angles of the gimbals to hold [deg], roll, pitch and yaw (THETADX). Without
    /// any given, those where it first knows the rates (GRABANG).
    desired: Option<[f64; 3]>,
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
    /// ahead of them (DRHO).
    rates: [f64; 3],
    ahead: [Steps; 3],
    /// The time that one jet still has to fire [`TIME_STEP`], negative for the other
    /// way (TAU), and had to in the last cycle (DFT).
    left: [i32; 3],
    fired: [i32; 3],
}

/// A sum in [`ANGLE_STEP`]s, in the two words that the computer has for it. The rates
/// only get to see the whole steps. The words may differ in sign.
#[derive(Debug, Clone, Copy, Default)]
struct Steps {
    whole: f64,
    rest: f64,
}

impl Steps {
    fn add(&mut self, steps: f64) {
        let rest = self.rest + steps.fract();
        self.whole += steps.trunc() + rest.trunc();
        self.rest = rest.fract();
    }
}

/// What to fire in a cycle about an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pulse {
    pub positive: bool,
    /// [s]
    pub time: f64,
}

impl Autopilot {
    /// Turned on where the gimbals are at `angles` [deg], to hold the attitude of a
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
            desired: None,
            roll_rate: 0.0,
            per_jet: [roll, across, across].map(|moment| (TORQUE / moment).to_degrees()),
            gain: GAINS.len(),
            angles,
            rates: [0.0; 3],
            ahead: [Steps::default(); 3],
            left: [0; 3],
            fired: [0; 3],
        }
    }

    /// Roll at `rate` [deg/s] from `angles` [deg] on, whether the spacecraft is
    /// there or not.
    pub fn roll_from(&mut self, angles: [f64; 3], rate: f64) {
        self.desired = Some(angles);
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
        if let Some(desired) = &mut self.desired {
            desired[0] += self.roll_rate * CYCLE;
        }
        let starting = self.gain > 0;
        self.find_rates(angles);
        if starting {
            return [None; 3];
        }
        let desired = *self.desired.get_or_insert(angles);
        let off = self.about_jets([0, 1, 2].map(|i| angle_difference(angles[i], desired[i])));
        self.decide(off.map(|off| (off / ANGLE_STEP) as i32))
    }

    /// The filter for the rates, from the angles that it has read (RATEFILT).
    fn find_rates(&mut self, angles: [f64; 3]) {
        let turned =
            self.about_jets([0, 1, 2].map(|i| angle_difference(angles[i], self.angles[i])));
        self.angles = angles;
        let (angle_gain, rate_gain) = GAINS[self.gain];
        self.gain = self.gain.saturating_sub(1);
        for axis in 0..3 {
            let ahead = &mut self.ahead[axis];
            ahead.add(-angle_gain * ahead.whole);
            ahead.add(-self.rates[axis] * CYCLE / ANGLE_STEP);
            ahead.add(turned[axis] / ANGLE_STEP);
            self.rates[axis] += rate_gain * ahead.whole * ANGLE_STEP
                + self.per_jet[axis] * f64::from(self.fired[axis]) * TIME_STEP;
        }
    }

    /// What to fire where the attitude is `off` by so many [`ANGLE_STEP`]s (JETS,
    /// and the jet selection).
    fn decide(&mut self, off: [i32; 3]) -> [Option<Pulse>; 3] {
        let deadband = (self.deadband / ANGLE_STEP).round() as i32;
        [0, 1, 2].map(|axis| {
            let desired = if axis == 0 { self.roll_rate } else { 0.0 };
            let rate = self.rates[axis] - desired;
            if let Some(reach) = rate_to_reach(off[axis], rate, deadband) {
                let time = SHARE * (reach - rate) / self.per_jet[axis];
                self.left[axis] = (time / TIME_STEP) as i32;
            }
            self.fire(axis)
        })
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
        let jets = self.jets(axis);
        let left = self.left[axis];
        if left == 0 || jets == 0 {
            self.fired[axis] = 0;
            return None;
        }
        // For one jet it multiplies by the greatest number below 1, which takes a step
        // off, and for two by a half.
        let time = match jets {
            1 => left.abs() - 1,
            _ => left.abs() / jets,
        };
        let goes_on = time > LONGEST;
        let time = time.clamp(SHORTEST, LONGEST);
        self.fired[axis] = time * jets * left.signum();
        self.left[axis] = if goes_on { left - self.fired[axis] } else { 0 };
        Some(Pulse {
            positive: left > 0,
            time: f64::from(time) * TIME_STEP,
        })
    }

    /// How many jets turn the spacecraft about an axis.
    fn jets(&self, axis: usize) -> i32 {
        let pair = if axis == 2 { [B, D] } else { [A, C] };
        pair.iter().filter(|quad| self.quads.contains(quad)).count() as i32
    }
}

/// An angle as the computer reads it [deg].
fn read(angle: f64) -> f64 {
    (angle / ANGLE_STEP).round() * ANGLE_STEP
}

/// The rate error [deg/s] to fire for at an attitude error and a rate error [deg/s],
/// or `None` to leave things as they are: "phase plane switching logic" in
/// AUTOMATIC MANEUVERS, whose regions are named here. The attitude error and the
/// deadband are in [`ANGLE_STEP`]s.
fn rate_to_reach(attitude: i32, rate: f64, deadband: i32) -> Option<f64> {
    /// WL, and the half width H of the zone around it.
    const LIMIT: f64 = 0.4;
    const HALF_WIDTH: f64 = 0.1;
    /// SLOPE and SLOPE2 [1/s].
    const SLOPE: f64 = 0.6;
    const SLOPE_OUTSIDE: f64 = 0.8;
    /// AF: by how much the deadband is wider where there is no rate, 0.044°.
    const FLAT: i32 = 4;
    /// WLH/SLOP: how far inside the deadband the slope gets to LIMIT + HALF_WIDTH.
    const INSIDE: i32 = ((LIMIT + HALF_WIDTH) / SLOPE / ANGLE_STEP + 0.5) as i32;

    // The lower half of the plane is the upper one turned by half a turn.
    if rate < 0.0 {
        return rate_to_reach(-attitude, -rate, deadband).map(|rate| -rate);
    }
    let edge = deadband + FLAT;
    let back = |steps: i32| SLOPE_OUTSIDE * f64::from(steps) * ANGLE_STEP;
    // The attitude that the slope is at.
    let slope = (rate / SLOPE / ANGLE_STEP) as i32;
    if attitude > edge {
        // R20 and R21.
        return Some((-back(attitude - edge)).max(-LIMIT));
    }
    if attitude > deadband - INSIDE {
        // R18, or else R23.
        return (slope + attitude >= deadband).then_some(0.0);
    }
    if rate > LIMIT + HALF_WIDTH {
        // R22 from above.
        return Some(LIMIT);
    }
    if slope + attitude >= -edge || rate >= LIMIT - HALF_WIDTH {
        // R23.
        return None;
    }
    // R24, or else R22 from below.
    Some((-back(attitude + edge)).min(LIMIT))
}

#[cfg(test)]
mod tests {
    use nalgebra::{UnitQuaternion, Vector3};

    use super::*;
    use crate::coast::quad_axes;
    use crate::frames::attitude_at;

    const ALL: [Quad; 4] = [A, B, C, D];

    /// What the autopilot of Comanche 055 itself did, recorded by
    /// `comanche/record.sh`. See `comanche/fly.c` for what the columns are.
    struct Recording {
        name: &'static str,
        /// The autopilot of this file, with the same task.
        autopilot: Autopilot,
        cycles: Vec<Recorded>,
    }

    struct Recorded {
        /// Of the gimbals [deg].
        angles: [f64; 3],
        /// [deg/s]
        rates: [f64; 3],
        /// [`ANGLE_STEP`]s
        off: [i32; 3],
        /// [`TIME_STEP`]s, as if by one jet
        fired: [i32; 3],
    }

    fn recordings() -> Vec<Recording> {
        macro_rules! recordings {
            ($($name:literal),*) => {
                [$(($name, include_str!(concat!("comanche/", $name, ".csv")))),*]
            };
        }
        recordings!["on", "hold", "wide", "roll", "late"]
            .map(|(name, csv)| recording(name, csv))
            .into()
    }

    fn recording(name: &'static str, csv: &str) -> Recording {
        let number = |text: &str| -> f64 { text.parse().expect("a number") };
        let mut lines = csv.lines();
        let task: Vec<&str> = lines.next().expect("the task").split(',').collect();
        let quads: Vec<Quad> = [A, B, C, D]
            .into_iter()
            .zip(task[2].chars().skip(1))
            .filter_map(|(quad, on)| (on == '1').then_some(quad))
            .collect();
        let [roll, across] = [number(task[9]), number(task[10])];
        let mut rows = lines.map(|line| line.split(',').map(number).collect::<Vec<_>>());
        let before = rows.next().expect("the angles before");
        let before = [0, 1, 2].map(|i| before[i] * ANGLE_STEP);

        let mut autopilot = Autopilot::new(before, number(task[1]), &quads, [roll, across, across]);
        // Turned on, it reads the angles once before the first cycle recorded here.
        autopilot.cycle(before);
        if task[0] != "on" {
            autopilot.gain = 0;
            let [roll, pitch, yaw] = before;
            autopilot.roll_from([roll + number(task[12]), pitch, yaw], number(task[11]));
        }
        let cycles: Vec<_> = rows
            .map(|row| Recorded {
                angles: [0, 1, 2].map(|i| row[i] * ANGLE_STEP),
                rates: [3, 4, 5].map(|i| row[i] * 450.0 / 2_f64.powi(28)),
                off: [6, 7, 8].map(|i| row[i] as i32),
                fired: [9, 10, 11].map(|i| row[i] as i32),
            })
            .collect();
        let seconds = number(task[13]);
        assert_eq!(cycles.len(), (seconds / CYCLE).round() as usize, "{name}");
        Recording {
            name,
            autopilot,
            cycles,
        }
    }

    /// From the rates and the errors that the program itself worked out, in every
    /// cycle. Its rounding of the moments of inertia makes a step or two of difference
    /// in a few. In one of them, that step takes the program into one more cycle, in
    /// which it fires for the shortest time that it can.
    #[test]
    fn it_fires_for_what_the_program_fired_for() {
        let mut different = Vec::new();
        for Recording {
            name,
            mut autopilot,
            cycles,
        } in recordings()
        {
            let starting = autopilot.gain;
            for (n, cycle) in cycles.iter().enumerate().skip(starting) {
                autopilot.rates = cycle.rates;
                autopilot.decide(cycle.off);
                for (ours, theirs) in autopilot.fired.into_iter().zip(cycle.fired) {
                    let off = (ours - theirs).abs();
                    assert!(off <= SHORTEST, "{name}, {n}: {ours}, not {theirs}");
                    if off > 0 {
                        different.push((name, n, ours, theirs));
                    }
                }
            }
        }
        assert!(different.len() <= 4, "of 8970: {different:?}");
    }

    /// From the angles that the program read, and what it fired.
    #[test]
    fn it_takes_the_rates_for_what_the_program_did() {
        for Recording {
            name,
            mut autopilot,
            cycles,
        } in recordings()
        {
            for (n, cycle) in cycles.iter().enumerate() {
                autopilot.find_rates(cycle.angles);
                autopilot.fired = cycle.fired;
                for (ours, theirs) in autopilot.rates.iter().zip(cycle.rates) {
                    let off = ours - theirs;
                    assert!(off.abs() < 3e-3, "{name}, {n}: {ours}°/s, not {theirs}°/s");
                }
            }
        }
    }

    /// From nothing but the angles. Near the lines of the phase plane a step of them
    /// is enough for it to fire up to half a second earlier or later than the
    /// program. So what it has fired until a cycle, each way on its own, has to be
    /// what the program has at some point of the half seconds before and after.
    #[test]
    fn it_fires_as_much_as_the_program() {
        const LATE: usize = 5;
        for Recording {
            name,
            mut autopilot,
            cycles,
        } in recordings()
        {
            let ours: Vec<_> = cycles
                .iter()
                .map(|cycle| {
                    autopilot.cycle(cycle.angles);
                    autopilot.fired
                })
                .collect();
            let theirs: Vec<_> = cycles.iter().map(|cycle| cycle.fired).collect();
            for (axis, way) in [0, 1, 2].into_iter().flat_map(|i| [(i, 1), (i, -1)]) {
                let sums = |fired: &[[i32; 3]]| -> Vec<i32> {
                    let each = fired.iter().map(|fired| (way * fired[axis]).max(0));
                    each.scan(0, |sum, time| {
                        *sum += time;
                        Some(*sum)
                    })
                    .collect()
                };
                let [ours, theirs] = [sums(&ours), sums(&theirs)];
                let last = theirs.len() - 1;
                for (n, &sum) in ours.iter().enumerate() {
                    let least = theirs[n.saturating_sub(LATE)];
                    let most = theirs[last.min(n + LATE)];
                    let off = (least - sum).max(sum - most);
                    assert!(
                        f64::from(off) * TIME_STEP < 0.1,
                        "{name}, {n}, axis {axis}: {sum} steps, not {least} to {most}"
                    );
                }
            }
        }
    }

    /// Of a spacecraft that a jet turns by 0.1°/s², about the body's axes.
    fn turned_on(deadband: f64, quads: &[Quad]) -> Autopilot {
        let moment = TORQUE / 0.1_f64.to_radians();
        Autopilot::new([QUAD_ROTATION, 0.0, 0.0], deadband, quads, [moment; 3])
    }

    /// The same, when it has been on for a while.
    fn holding(deadband: f64, quads: &[Quad]) -> Autopilot {
        let mut autopilot = turned_on(deadband, quads);
        autopilot.gain = 0;
        autopilot.roll_from(autopilot.angles, 0.0);
        autopilot
    }

    /// KALUPDT: "initialization of attitude rates using Kalman filter takes 1.1
    /// sec". The estimates are worked out by hand, for a turn by one step a cycle.
    #[test]
    fn it_finds_the_rate_before_it_fires() {
        let mut autopilot = turned_on(0.5, &ALL);
        let start = autopilot.angles[0];
        autopilot.roll_from([start - 90.0, 0.0, 0.0], 0.0);
        let mut cycle = |n: u32| {
            let pulses = autopilot.cycle([start + f64::from(n) * ANGLE_STEP, 0.0, 0.0]);
            (autopilot.rates[0] / ANGLE_STEP, pulses[0])
        };
        assert_eq!(cycle(0), (0.0, None));
        // 8.683 · 1, and then 4.817 · 1 more: of the one step that it was ahead,
        // 0.8151 come off the rest and not off the whole.
        for (n, expected) in [(1, 8.683), (2, 13.5)] {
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
    /// its lines, in steps of 0.011°. The deadband of 0.5° ends at 46, and 4 further
    /// out where there is no rate.
    #[test]
    fn the_phase_plane_is_that_of_the_source() {
        for (attitude, rate, reach) in [
            (0, 0.0, None),
            // Left alone within the deadband, more so the slower it turns.
            (46, 0.0, Some(0.0)),
            (45, 0.001, None),
            (27, 0.119, None),
            (27, 0.127, Some(0.0)),
            (-27, 0.45, None),
            // Brought back in, at 0.4°/s at most.
            (55, 0.0, Some(-0.8 * 5.0 * ANGLE_STEP)),
            (109, 0.0, Some(-0.4)),
            (273, 0.3, Some(-0.4)),
            // Turning back already.
            (-55, 0.03, Some(0.8 * 5.0 * ANGLE_STEP)),
            (-55, 0.04, None),
            (-273, 0.29, Some(0.4)),
            (-273, 0.31, None),
            (-273, 0.49, None),
            (-273, 0.51, Some(0.4)),
        ] {
            let close = |a: Option<f64>, b: Option<f64>| match (a, b) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-12,
                (a, b) => a == b,
            };
            let got = rate_to_reach(attitude, rate, 46);
            assert!(
                close(got, reach),
                "({attitude}, {rate}): {got:?}, not {reach:?}"
            );
            if (attitude, rate) != (46, 0.0) {
                let got = rate_to_reach(-attitude, -rate, 46);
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
                time: CYCLE,
            };
            assert_eq!([roll, pitch, yaw], [Some(pulse), None, None]);
            let left = -(0.8 * 4.0 - jets * CYCLE) / TIME_STEP;
            assert!((f64::from(autopilot.left[0]) - left).abs() <= 1.0);
        }
    }

    #[test]
    fn it_fires_no_shorter_than_it_can() {
        // At the edge of the deadband, and hardly on its way out.
        let mut autopilot = holding(0.5, &ALL);
        let off = [QUAD_ROTATION + 0.52, 0.0, 0.0];
        autopilot.angles = off.map(read);
        autopilot.rates[0] = 0.001;
        let [roll, ..] = autopilot.cycle(off);
        assert_eq!(roll.expect("it is outside").time, 23.0 / 1600.0);
        assert_eq!(autopilot.left[0], 0);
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
