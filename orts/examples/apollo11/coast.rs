//! The attitude between the burns: the slow roll that evened out the Sun's heat,
//! and the docked spacecraft in the Moon's gravity, held or let go.
//!
//! Body axes and the origin of positions are those of [`sps`](crate::sps).

use arika::body::KnownBody;
use arika::frame::Gcrs;
use nalgebra::{UnitQuaternion, Vector3};
use orts::attitude::AttitudeState;
use orts::effector::AugmentedState;
use orts::orbital::gravity::PointMass;
use orts::plugin::command::ThrusterCommand;
use orts::spacecraft::{
    MassProperties, MassPropertiesTable, PropellantPool, SpacecraftDynamics, SpacecraftState,
    ThrusterAssembly, ThrusterAssemblyCore, ThrusterSpec,
};
use utsuroi::{Integrator, Rk4};

use crate::flight::{Motion, coast};
use crate::frames::{self, Craft};
use crate::nasa::{self, MassRow, rcs, sps::GIMBAL_STATION};
use crate::sps::{mass_properties, spacecraft};

/// Where the sixteen jets are around the service module, four in each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quad {
    /// At the crew's heads, then clockwise as they see it.
    A,
    B,
    C,
    D,
}
use Quad::{A, B, C, D};

/// Which way a jet of a quad pushes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Push {
    Clockwise,
    Counterclockwise,
    Forward,
    Aft,
}
use Push::{Aft, Clockwise, Counterclockwise, Forward};

pub type Jet = (Quad, Push);

const JETS: [Jet; 16] = {
    let mut jets = [(A, Clockwise); 16];
    let quads = [A, B, C, D];
    let pushes = [Clockwise, Counterclockwise, Forward, Aft];
    let mut i = 0;
    while i < 16 {
        jets[i] = (quads[i / 4], pushes[i % 4]);
        i += 1;
    }
    jets
};

/// From the axes through the quads, which the autopilot controls about, to the
/// body's.
fn quad_axes() -> UnitQuaternion<f64> {
    UnitQuaternion::from_axis_angle(&Vector3::x_axis(), -rcs::QUAD_ROTATION.to_radians())
}

/// Where a jet is [m], and its thrust [N].
fn jet((quad, push): Jet) -> (Vector3<f64>, Vector3<f64>) {
    let outward = quad_axes()
        * match quad {
            A => -Vector3::z(),
            B => Vector3::y(),
            C => Vector3::z(),
            D => -Vector3::y(),
        };
    let clockwise = Vector3::x().cross(&outward);
    let (along, station, aside) = match push {
        Clockwise => (clockwise, rcs::CLOCKWISE_STATION, -rcs::ROLL_JET_ASIDE),
        Counterclockwise => (
            -clockwise,
            rcs::COUNTERCLOCKWISE_STATION,
            rcs::ROLL_JET_ASIDE,
        ),
        Forward => (Vector3::x(), rcs::FORWARD_STATION, 0.0),
        Aft => (-Vector3::x(), rcs::AFT_STATION, 0.0),
    };
    let position =
        Vector3::x() * (station - GIMBAL_STATION) + outward * rcs::RADIUS + clockwise * aside;
    // The exhaust is canted away from the spacecraft.
    let (sin, cos) = rcs::CANT.to_radians().sin_cos();
    (position, (along * cos - outward * sin) * rcs::THRUST)
}

/// Torque of a jet [N·m], about a centre of mass.
fn torque(of: Jet, center_of_mass: &Vector3<f64>) -> Vector3<f64> {
    let (position, thrust) = jet(of);
    (position - center_of_mass).cross(&thrust)
}

/// The jets that turn the spacecraft about an axis through the quads, 0 to 2,
/// the positive way or the other: those of them that are on the quads in use.
fn turning(axis: usize, positive: bool, quads: &[Quad]) -> Vec<Jet> {
    let jets = match (axis, positive) {
        (0, true) => [(A, Clockwise), (C, Clockwise)],
        (0, false) => [(A, Counterclockwise), (C, Counterclockwise)],
        (1, true) => [(A, Aft), (C, Forward)],
        (1, false) => [(A, Forward), (C, Aft)],
        (_, true) => [(B, Aft), (D, Forward)],
        (_, false) => [(B, Forward), (D, Aft)],
    };
    jets.into_iter()
        .filter(|(quad, _)| quads.contains(quad))
        .collect()
}

/// The rate error [deg/s] that the autopilot fires to bring a rate error down to,
/// or `None` while it leaves things as they are. Attitude error in deg (GSOP
/// Figure 3.2.8).
fn rate_to_reach(attitude: f64, rate: f64, deadband: f64) -> Option<f64> {
    const LIMIT: f64 = 0.4;
    const HALF_WIDTH: f64 = 0.2;
    /// By how much the deadband is wider where no rate is asked for [deg].
    const WIDER: f64 = 0.044;
    let edge = deadband + WIDER;
    // The lower half of the figure is the upper one upside down.
    let brake = |attitude: f64, rate: f64| {
        let line = (-0.6 * (attitude - edge)).clamp(-LIMIT + HALF_WIDTH, LIMIT + HALF_WIDTH);
        let target = match attitude {
            far if far < edge - (LIMIT + HALF_WIDTH) / 0.6 => LIMIT,
            inside if inside < edge => 0.0,
            outside => (-0.8 * (outside - deadband)).max(-LIMIT),
        };
        (rate > line).then_some(target)
    };
    brake(attitude, rate).or_else(|| brake(-attitude, -rate).map(|target| -target))
}

/// The attitude that the autopilot holds, and with what.
pub struct Hold<'a> {
    pub attitude: UnitQuaternion<f64>,
    /// [deg]
    pub deadband: f64,
    pub quads: &'a [Quad],
}

/// The autopilot looks ten times a second. Rates here are of some 0.003°/s, so
/// once a second finds the edge of the deadband as well. [s]
const LOOK: f64 = 1.0;
/// Step of the integration where nothing fires [s]: 3° of the roll.
const STEP: f64 = 10.0;
/// The roll that evens out the heat [deg/s] (MR section 4.5.2).
pub const ROLL_RATE: f64 = 0.3;

/// A spacecraft on its way, turning.
pub struct Drift {
    from: Craft,
    mass_properties: MassProperties,
    dynamics: SpacecraftDynamics<PointMass, Gcrs>,
    state: AugmentedState<SpacecraftState<Gcrs>>,
    elapsed: f64,
}

fn jets_on(on: &[Jet]) -> Box<ThrusterAssembly> {
    let specs = JETS.map(|each| {
        let (position, thrust) = jet(each);
        ThrusterSpec::new(rcs::THRUST, rcs::SPECIFIC_IMPULSE, thrust).with_offset(position)
    });
    let mut assembly = ThrusterAssembly::new(ThrusterAssemblyCore::new(specs.to_vec()));
    assembly.command = ThrusterCommand::Throttles(
        JETS.map(|jet| f64::from(u8::from(on.contains(&jet))))
            .to_vec(),
    );
    Box::new(assembly)
}

impl Drift {
    /// In an attitude, and not turning.
    pub fn new(from: &Craft, row: &MassRow, attitude: UnitQuaternion<f64>) -> Self {
        let (mass, mass_properties) = mass_properties(row);
        let table = MassPropertiesTable::new([(mass, mass_properties)]);
        let dynamics = spacecraft(from, &table)
            .with_propellant(PropellantPool::new(mass / 2.0))
            .with_propulsion(*jets_on(&[]));
        let state = dynamics.initial_augmented_state(SpacecraftState {
            orbit: from.state.clone(),
            attitude: AttitudeState::new(attitude, Vector3::zeros()),
            mass,
        });
        Self {
            from: from.clone(),
            mass_properties,
            dynamics,
            state,
            elapsed: 0.0,
        }
    }

    pub fn craft(&self) -> Craft {
        self.from.later(self.elapsed, &self.state.plant.orbit)
    }

    pub fn attitude(&self) -> UnitQuaternion<f64> {
        self.state.plant.attitude.orientation()
    }

    /// Angular velocity [rad/s], in body axes.
    pub fn rate(&self) -> Vector3<f64> {
        self.state.plant.attitude.angular_velocity
    }

    /// Between where the nose points and the way to the centre of the body it
    /// flies around [deg].
    pub fn nose_off_nadir(&self) -> f64 {
        let down = -self.state.plant.orbit.position();
        (self.attitude() * Vector3::x()).angle(&down).to_degrees()
    }

    fn step(&mut self, time: f64) {
        let (start, end) = (self.elapsed, self.elapsed + time);
        self.state = Rk4.integrate(
            &self.dynamics,
            self.state.clone(),
            start,
            end,
            time,
            |_, _| {},
        );
        self.elapsed = end;
    }

    /// Leave the jets off for `time` seconds, and look after each step.
    pub fn float(&mut self, time: f64, mut look: impl FnMut(&Self)) {
        let steps = (time / STEP).ceil();
        for _ in 0..steps as usize {
            self.step(time / steps);
            look(self);
        }
    }

    /// Fire jets for `time` seconds.
    pub fn pulse(&mut self, jets: &[Jet], time: f64) {
        self.command(jets);
        self.step(time);
        self.command(&[]);
    }

    fn command(&mut self, jets: &[Jet]) {
        self.dynamics
            .replace_model("thruster_assembly", jets_on(jets))
            .expect("the jets are registered under this name");
    }

    /// Roll at [`ROLL_RATE`], by the jets on both sides.
    pub fn roll(&mut self) {
        let jets = turning(0, true, &[A, C]);
        let torque = self.torque(&jets).x;
        let left = ROLL_RATE.to_radians() - self.rate().x;
        self.pulse(&jets, left * self.mass_properties.inertia[(0, 0)] / torque);
    }

    fn torque(&self, jets: &[Jet]) -> Vector3<f64> {
        let center_of_mass = &self.mass_properties.center_of_mass;
        jets.iter().map(|&jet| torque(jet, center_of_mass)).sum()
    }

    /// Hold an attitude for `time` seconds, as the digital autopilot does, and
    /// look after each second. The second argument is which axes had a pulse in
    /// it.
    pub fn hold(&mut self, hold: &Hold, time: f64, mut look: impl FnMut(&Self, [bool; 3])) {
        let to_quads = quad_axes().inverse();
        for _ in 0..(time / LOOK).round() as usize {
            let off = to_quads * (hold.attitude.inverse() * self.attitude()).scaled_axis();
            let rate = to_quads * self.rate();
            let mut left = LOOK;
            let mut fired = [false; 3];
            for axis in 0..3 {
                let [attitude, rate] = [off[axis], rate[axis]].map(f64::to_degrees);
                let Some(target) = rate_to_reach(attitude, rate, hold.deadband) else {
                    continue;
                };
                let jets = turning(axis, target > rate, hold.quads);
                let torque = (to_quads * self.torque(&jets))[axis];
                let inertia = self.mass_properties.inertia[(axis, axis)];
                // Less than it takes, so as not to overshoot.
                let time = 0.8 * (target - rate).to_radians() * inertia / torque;
                let time = time.clamp(rcs::SHORTEST_PULSE, rcs::LONGEST_PULSE);
                self.pulse(&jets, time);
                left -= time;
                fired[axis] = true;
            }
            self.step(left);
            look(self, fired);
        }
    }
}

/// North of the ecliptic, in GCRS axes.
fn ecliptic_north() -> Vector3<f64> {
    let obliquity = 23.439_f64.to_radians();
    Vector3::new(0.0, -obliquity.sin(), obliquity.cos())
}

/// Roll with the nose to the north of the ecliptic from `from` until `until`,
/// with all jets off: how far the nose is from there at most [deg], and the
/// motion.
///
/// Before the roll, the crew waited for the rates to settle. `left` are jets
/// whose last pulse, one of the shortest, is still in them.
pub fn roll_through(from: &Craft, until: f64, row: &MassRow, left: &[Jet]) -> (f64, Motion) {
    let north = ecliptic_north();
    let attitude = UnitQuaternion::face_towards(&north, &Vector3::x())
        * UnitQuaternion::face_towards(&Vector3::x(), &-Vector3::z()).inverse();
    let mut drift = Drift::new(from, row, attitude);
    drift.pulse(left, rcs::SHORTEST_PULSE);
    drift.roll();
    let mut farthest: f64 = 0.0;
    let mut motion = vec![(drift.craft(), drift.attitude())];
    drift.float(until - from.get - drift.elapsed, |drift| {
        let nose = drift.attitude() * Vector3::x();
        farthest = farthest.max(nose.angle(&north).to_degrees());
        motion.push((drift.craft(), drift.attitude()));
    });
    (farthest, motion)
}

/// The attitude with the nose `off` [deg] from straight down towards where the
/// craft flies to.
pub fn nose_down(craft: &Craft, off: f64) -> UnitQuaternion<f64> {
    let down = -craft.state.position().normalize();
    let side = down.cross(craft.state.velocity()).normalize();
    let turned = UnitQuaternion::from_scaled_axis(side * off.to_radians());
    // The crew's right along `side`.
    UnitQuaternion::face_towards(&(turned * down), &side)
        * UnitQuaternion::face_towards(&Vector3::x(), &Vector3::y()).inverse()
}

/// How long the jets are off on average [s] between two pulses in pitch, while
/// the nose is held within 10° of 45° from the vertical, where gravity turns the
/// spacecraft the hardest. Held against the stars for two hours, a revolution,
/// it passes there four times.
pub fn between_pulses(from: &Craft, row: &MassRow, quads: &[Quad]) -> f64 {
    let attitude = nose_down(from, 45.0);
    let hold = Hold {
        attitude,
        deadband: 0.5,
        quads,
    };
    let [mut time, mut pulses] = [0.0; 2];
    let mut settled = false;
    Drift::new(from, row, attitude).hold(&hold, 7200.0, |drift, fired| {
        // At first it takes a while to reach the edge of the deadband.
        if !settled {
            settled = fired[1];
        } else if (drift.nose_off_nadir() % 90.0 - 45.0).abs() < 10.0 {
            time += LOOK;
            pulses += f64::from(u8::from(fired[1]));
        }
    });
    time / pulses
}

/// How far the nose swings from straight down within a day [deg], let go there
/// without turning and with the jets off.
pub fn swing(from: &Craft, row: &MassRow) -> f64 {
    let mut farthest: f64 = 0.0;
    Drift::new(from, row, nose_down(from, 0.0)).float(86_400.0, |drift| {
        farthest = farthest.max(drift.nose_off_nadir());
    });
    farthest
}

/// The attitude of the rest period in lunar orbit.
fn rest_attitude(after_loi2: &Craft) -> UnitQuaternion<f64> {
    let nasa::PlatformAngles { platform, angles } = nasa::REST_ATTITUDE;
    frames::attitude_at(angles, &frames::platform(&coast(after_loi2, platform)))
}

/// Pitch and yaw [deg] at which the high gain antenna finds Earth, as in
/// [`nasa::REST_ANTENNA`].
fn antenna_to_earth(craft: &Craft, attitude: &UnitQuaternion<f64>) -> [f64; 2] {
    let craft = craft.relative_to(KnownBody::Earth);
    let earth = attitude.inverse() * -craft.state.position().normalize();
    let yaw = earth.y.atan2(earth.x).to_degrees().rem_euclid(360.0);
    [(-earth.z).asin().to_degrees(), yaw]
}

/// The rest period in lunar orbit, with the attitude held as it was.
#[derive(Debug, Clone, Default)]
pub struct Rest {
    /// See [`antenna_to_earth`] \[deg\].
    pub antenna: [f64; 2],
    /// How far the spacecraft turned at most about each axis that the autopilot
    /// controls [deg].
    pub off: [f64; 3],
    /// How often the autopilot fired.
    pub pulses: usize,
    pub motion: Motion,
}

pub fn rest(after_loi2: &Craft, row: &MassRow) -> Rest {
    let [begin, end] = nasa::REST;
    let attitude = rest_attitude(after_loi2);
    let hold = Hold {
        attitude,
        deadband: nasa::REST_DEADBAND,
        quads: &[A, D],
    };
    let mut drift = Drift::new(&coast(after_loi2, begin), row, attitude);
    let (when, _) = nasa::REST_ANTENNA;
    let mut rest = Rest {
        antenna: antenna_to_earth(&coast(after_loi2, when), &attitude),
        motion: vec![(drift.craft(), drift.attitude())],
        ..Rest::default()
    };
    let to_quads = quad_axes().inverse();
    let mut looks = 0;
    drift.hold(&hold, end - begin, |drift, fired| {
        rest.pulses += fired.into_iter().filter(|&fired| fired).count();
        let off = to_quads * (attitude.inverse() * drift.attitude()).scaled_axis();
        for (most, off) in rest.off.iter_mut().zip(off.iter()) {
            *most = most.max(off.to_degrees().abs());
        }
        looks += 1;
        if looks % 10 == 0 {
            rest.motion.push((drift.craft(), drift.attitude()));
        }
    });
    rest
}

/// What the attitude does between the burns, each as the least and the most of
/// what the unknowns allow.
#[derive(Debug, Clone, Default)]
pub struct Coasts {
    /// See [`roll_through`] \[deg\]: with no pulse left in the rates, and with the
    /// worst one of the shortest, which are what the autopilot settles to.
    pub roll: [f64; 2],
    /// See [`between_pulses`] \[s\]: with the jets of two quads, and of all four.
    pub between_pulses: [f64; 2],
    /// See [`swing`] \[deg\].
    pub swing: f64,
    /// Of the two in `roll`.
    pub roll_motion: [Motion; 2],
    pub rest: Rest,
}

impl Coasts {
    /// The roll of the second night, after MCC-2.
    pub fn roll_overnight(&mut self, after_mcc2: &Craft, row: &MassRow) {
        let [begin, end] = nasa::NIGHT_ROLL;
        let start = coast(after_mcc2, begin);
        let roll = |left: &[Jet]| roll_through(&start, end, row, left);
        // One jet at a time was used to settle the rates.
        let jets = [A, B].into_iter().flat_map(|q| [(q, Forward), (q, Aft)]);
        let worst = jets
            .map(|jet| roll(&[jet]))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .expect("there are four of them");
        let [settled, worst] = [roll(&[]), worst];
        self.roll = [settled.0, worst.0];
        self.roll_motion = [settled.1, worst.1];
    }

    /// Docked, in lunar orbit.
    pub fn orbit_moon(&mut self, after_loi2: &Craft, row: &MassRow) {
        let quads: [&[Quad]; 2] = [&[C, D], &[A, B, C, D]];
        self.between_pulses = quads.map(|quads| between_pulses(after_loi2, row, quads));
        self.swing = swing(after_loi2, row);
        self.rest = rest(after_loi2, row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nasa::{LOI2, LOI2_IGNITION, MCC2, MCC2_IGNITION};

    fn after(burn: nasa::Manoeuvre) -> MassRow {
        burn.sps.unwrap().mass_properties[1]
    }

    /// A round orbit 111 km above the Moon.
    fn round_orbit() -> Craft {
        let mut craft = Craft::at(&LOI2_IGNITION);
        let out = craft.state.position().normalize();
        let along = craft.state.velocity();
        let along = (along - out * along.dot(&out)).normalize();
        let radius: f64 = 1738.0 + 111.0;
        craft.state = orts::orbital::OrbitalState::new_in_frame(
            out * radius,
            along * (arika::moon::MU / radius).sqrt(),
        );
        craft
    }

    /// The equations of DB Table 4.4-15, which have the thrust and its arms
    /// written out by hand.
    #[test]
    fn the_jets_turn_the_spacecraft_as_the_data_book_says() {
        let center_of_mass = Vector3::new(3.0, 0.05, 0.1);
        let [_, yc, zc] = [center_of_mass.x, center_of_mass.y, center_of_mass.z];
        let (a, b) = (rcs::CANT.to_radians(), rcs::QUAD_ROTATION.to_radians());
        let (l, k) = (rcs::RADIUS, rcs::ROLL_JET_ASIDE);
        let ahead = |station: f64| center_of_mass.x - (station - GIMBAL_STATION);
        let (sin, cos) = (f64::sin, f64::cos);
        let clockwise = ahead(rcs::CLOCKWISE_STATION);
        let counterclockwise = ahead(rcs::COUNTERCLOCKWISE_STATION);
        let forward = ahead(rcs::FORWARD_STATION);
        let aft = ahead(rcs::AFT_STATION);
        // Jet, axis and moment for 1 N.
        let book = [
            (
                (A, Clockwise),
                0,
                cos(a - b) * (l * cos(b) - k * sin(b) + zc)
                    - sin(a - b) * (l * sin(b) + k * cos(b) + yc),
            ),
            (
                (A, Counterclockwise),
                0,
                -cos(a + b) * (l * cos(b) + k * sin(b) + zc)
                    - sin(a + b) * (l * sin(b) - k * cos(b) + yc),
            ),
            ((A, Aft), 0, sin(a) * (zc * sin(b) - yc * cos(b))),
            (
                (A, Aft),
                1,
                cos(a) * (l * cos(b) + zc) + sin(a) * cos(b) * aft,
            ),
            (
                (A, Forward),
                1,
                sin(a) * cos(b) * forward - cos(a) * (l * cos(b) + zc),
            ),
            ((A, Clockwise), 1, sin(a - b) * clockwise),
            ((A, Counterclockwise), 1, sin(a + b) * counterclockwise),
            ((B, Clockwise), 1, cos(a - b) * clockwise),
            (
                (B, Aft),
                2,
                cos(a) * (l * cos(b) - yc) + sin(a) * cos(b) * aft,
            ),
            (
                (B, Forward),
                2,
                sin(a) * cos(b) * forward - cos(a) * (l * cos(b) - yc),
            ),
            (
                (C, Forward),
                1,
                cos(a) * (l * cos(b) - zc) - sin(a) * cos(b) * forward,
            ),
            (
                (D, Forward),
                2,
                cos(a) * (l * cos(b) + yc) - sin(a) * cos(b) * forward,
            ),
        ];
        for (jet, axis, moment) in book {
            let simulated = torque(jet, &center_of_mass)[axis] / rcs::THRUST;
            assert!(
                (simulated - moment).abs() < 1e-9,
                "{jet:?} about {axis}: {simulated} m, not {moment} m"
            );
        }
    }

    #[test]
    fn jets_in_pairs_turn_the_way_asked_for() {
        let center_of_mass = Vector3::new(6.0, 0.05, 0.07);
        for axis in 0..3 {
            for positive in [true, false] {
                let jets = turning(axis, positive, &[A, B, C, D]);
                assert_eq!(jets.len(), 2);
                let sum: Vector3<f64> = jets.iter().map(|&j| torque(j, &center_of_mass)).sum();
                let about = quad_axes().inverse() * sum;
                assert!(about[axis] * if positive { 1.0 } else { -1.0 } > 1500.0);
                let aside = about - Vector3::ith(axis, about[axis]);
                assert!(aside.norm() < 0.05 * about.norm(), "{about}");
            }
        }
    }

    /// Before the undocking, the command module pilot timed the pulse for
    /// 0.3°/s in pitch: about 3 s, which was twice as long as usual, as one of
    /// the two jets was off (MR section 4.7).
    #[test]
    fn the_jets_pitch_as_fast_as_they_did() {
        let (_, docked) = mass_properties(&after(LOI2));
        let jets = turning(1, false, &[A, C]);
        let torque: Vector3<f64> = jets
            .iter()
            .map(|&j| torque(j, &docked.center_of_mass))
            .sum();
        let time = 0.3_f64.to_radians() * docked.inertia[(1, 1)] / torque.norm();
        assert!((time - 3.0 / 2.0).abs() < 0.1, "{time} s");
    }

    #[test]
    fn the_autopilot_leaves_small_errors_alone() {
        assert_eq!(rate_to_reach(0.0, 0.0, 0.5), None);
        assert_eq!(rate_to_reach(0.54, 0.001, 0.5), None);
        assert_eq!(rate_to_reach(0.55, 0.001, 0.5), Some(-0.8 * (0.55 - 0.5)));
        assert_eq!(rate_to_reach(0.3, 0.2, 0.5), Some(0.0));
        assert_eq!(rate_to_reach(-3.0, 0.7, 0.5), Some(0.4));
        assert_eq!(rate_to_reach(-3.0, 0.5, 0.5), None);
        assert_eq!(rate_to_reach(-3.0, 0.1, 0.5), Some(0.4));
        assert_eq!(rate_to_reach(3.0, -0.1, 0.5), Some(-0.4));
        assert_eq!(rate_to_reach(-0.3, -0.2, 0.5), Some(0.0));
    }

    /// Without torque, the roll is a free rotation. The numbers come from
    /// Euler's equations written out in Python, with the jets' torques from where
    /// they are.
    #[test]
    fn the_nose_wanders_as_euler_says() {
        let start = Craft::at(&MCC2_IGNITION);
        let expected: [(&[Jet], f64); 5] = [
            (&[], 2.896),
            (&[(A, Forward)], 4.637),
            (&[(A, Aft)], 7.026),
            (&[(B, Forward)], 3.704),
            (&[(B, Aft)], 7.073),
        ];
        for (left, expected) in expected {
            let (farthest, _) = roll_through(&start, start.get + 20_000.0, &after(MCC2), left);
            assert!(
                (farthest - expected).abs() < 0.02,
                "{left:?}: {farthest}°, not {expected}°"
            );
        }
    }

    /// A rod let go upright in a round orbit, without turning, swings up to
    /// `sin θ = n/√(3n²(I_z − I_x)/I_y)` and back.
    #[test]
    fn gravity_keeps_the_nose_down() {
        let orbit = round_orbit();
        let row = MassRow {
            moments: [20.0e3, 500.0e3, 500.0e3],
            products: [0.0; 3],
            ..after(LOI2)
        };
        let mut drift = Drift::new(&orbit, &row, nose_down(&orbit, 0.0));
        assert!(drift.nose_off_nadir() < 1e-6);
        let mut farthest: f64 = 0.0;
        drift.float(30_000.0, |drift| {
            farthest = farthest.max(drift.nose_off_nadir())
        });
        let expected = (1.0 / (3.0_f64 * 480.0 / 500.0).sqrt()).asin().to_degrees();
        assert!(
            (farthest - expected).abs() < 0.3,
            "{farthest}°, not {expected}°"
        );
    }

    /// The report has up to 0.86 ft-lb at 45° from the vertical (MR section
    /// 8.6.4). That is `3μ/r³ (I_y − I_x)`, without the `sin 45° cos 45°` which
    /// halves it.
    #[test]
    fn gravity_turns_half_as_hard_as_the_report_says() {
        let orbit = round_orbit();
        let row = MassRow {
            products: [0.0; 3],
            ..after(LOI2)
        };
        let mut drift = Drift::new(&orbit, &row, nose_down(&orbit, 45.0));
        drift.step(STEP);
        let [_, inertia, _] = row.moments;
        let torque = drift.rate().norm() * inertia / STEP;
        let reported = 0.86 * 0.3048 * 4.448_221_615;
        assert!((torque / reported - 0.5).abs() < 0.01, "{torque} N·m");
    }

    #[test]
    fn the_autopilot_holds_the_attitude() {
        let orbit = round_orbit();
        let attitude = nose_down(&orbit, 45.0);
        let mut drift = Drift::new(&orbit, &after(LOI2), attitude);
        let hold = Hold {
            attitude,
            deadband: 0.5,
            quads: &[A, B, C, D],
        };
        let mut pulses = 0;
        drift.hold(&hold, 3000.0, |drift, fired| {
            pulses += usize::from(fired.contains(&true));
            let off = attitude.angle_to(&drift.attitude()).to_degrees();
            assert!(off < 1.0, "{off}°");
        });
        assert!(pulses > 10);
    }
}
