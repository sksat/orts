//! The attitude between the burns: the slow roll that evened out the Sun's heat,
//! and the docked spacecraft in the Moon's gravity, held or let go.
//!
//! Body axes and the origin of positions are those of [`sps`](crate::sps).

use std::thread;

use arika::body::KnownBody;
use arika::frame::Gcrs;
use nalgebra::{UnitQuaternion, Vector3};
use orts::attitude::AttitudeState;
use orts::effector::AugmentedState;
use orts::orbital::OrbitalState;
use orts::orbital::gravity::PointMass;
use orts::plugin::command::ThrusterCommand;
use orts::spacecraft::{
    MassProperties, MassPropertiesTable, PropellantPool, SpacecraftDynamics, SpacecraftState,
    ThrusterAssembly, ThrusterAssemblyCore, ThrusterSpec,
};
use utsuroi::{Integrator, Rk4};

use crate::autopilot::{Autopilot, CYCLE};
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
pub fn quad_axes() -> UnitQuaternion<f64> {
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
#[cfg(test)]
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

/// Impulse of a jet that is told to fire for `time` seconds of a cycle [N·s]. Its
/// valves and its flame lag when it starts, and it burns out for a while. Where it
/// was `on` up to the cycle, it lags no more.
fn impulse(time: f64, on: bool) -> f64 {
    if on {
        rcs::THRUST * time
    } else {
        rcs::SHORTEST_IMPULSE + rcs::THRUST * (time - rcs::SHORTEST_PULSE)
    }
}

/// How the crew has the autopilot wired to the jets.
pub struct Switches<'a> {
    /// The quads whose jets are on. The autopilot does not see these.
    pub quads: &'a [Quad],
    /// About which axes it may fire: roll, pitch and yaw.
    pub axes: [bool; 3],
}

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

/// Every jet at a share of its thrust.
fn jets_at(throttles: &[(Jet, f64)]) -> Box<ThrusterAssembly> {
    let specs = JETS.map(|each| {
        let (position, thrust) = jet(each);
        ThrusterSpec::new(rcs::THRUST, rcs::SPECIFIC_IMPULSE, thrust).with_offset(position)
    });
    let mut assembly = ThrusterAssembly::new(ThrusterAssemblyCore::new(specs.to_vec()));
    let throttle = |jet| {
        throttles
            .iter()
            .find(|(on, _)| *on == jet)
            .map_or(0.0, |on| on.1)
    };
    assembly.command = ThrusterCommand::Throttles(JETS.map(throttle).to_vec());
    Box::new(assembly)
}

impl Drift {
    /// In an attitude, and not turning.
    pub fn new(from: &Craft, row: &MassRow, attitude: UnitQuaternion<f64>) -> Self {
        let (mass, mass_properties) = mass_properties(row);
        let table = MassPropertiesTable::new([(mass, mass_properties)]);
        let dynamics = spacecraft(from, &table)
            .with_propellant(PropellantPool::new(mass / 2.0))
            .with_propulsion(*jets_at(&[]));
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
    #[cfg(test)]
    fn rate(&self) -> Vector3<f64> {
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

    /// Turning at `rate` [deg/s], in body axes.
    pub fn turning_at(mut self, rate: Vector3<f64>) -> Self {
        self.state.plant.attitude.angular_velocity = rate.map(f64::to_radians);
        self
    }

    /// The angles of the platform's gimbals [deg].
    fn gimbals(&self, platform: &UnitQuaternion<f64>) -> [f64; 3] {
        frames::platform_angles(&self.attitude(), platform)
    }

    /// An autopilot that holds the attitude as it is.
    pub fn autopilot(
        &self,
        platform: &UnitQuaternion<f64>,
        deadband: f64,
        quads: &[Quad],
    ) -> Autopilot {
        let inertia = &self.mass_properties.inertia;
        let moments = [0, 1, 2].map(|i| inertia[(i, i)]);
        Autopilot::new(self.gimbals(platform), deadband, quads, moments)
    }

    /// Fly with the autopilot for `time` seconds, and look after each of its
    /// cycles. The second argument is about which axes jets fired in it.
    pub fn steer(
        &mut self,
        autopilot: &mut Autopilot,
        platform: &UnitQuaternion<f64>,
        switches: &Switches,
        time: f64,
        mut look: impl FnMut(&Self, [bool; 3]),
    ) {
        let mut coasting: Option<Coasting> = None;
        // The jets that the last cycle left on.
        let mut stay_on: Vec<Jet> = Vec::new();
        for _ in 0..(time / CYCLE).round() as usize {
            let pulses = autopilot.cycle(self.gimbals(platform));
            let mut on = Vec::new();
            let mut still_on = Vec::new();
            let mut fired = [false; 3];
            for (axis, pulse) in pulses.into_iter().enumerate() {
                let Some(pulse) = pulse.filter(|_| switches.axes[axis]) else {
                    continue;
                };
                for jet in turning(axis, pulse.positive, &autopilot.quads) {
                    if switches.quads.contains(&jet.0) {
                        // Spread over the cycle, since the thrust lags by a part of it.
                        let impulse = impulse(pulse.time, stay_on.contains(&jet));
                        on.push((jet, impulse / (rcs::THRUST * CYCLE)));
                        if pulse.time == CYCLE {
                            still_on.push(jet);
                        }
                        fired[axis] = true;
                    }
                }
            }
            stay_on = still_on;
            if on.is_empty() {
                let coast = coasting.get_or_insert_with(|| Coasting::ahead(self));
                coast.cycles += 1;
                (self.elapsed, self.state) = coast.now();
                if coast.cycles == AHEAD {
                    coasting = None;
                }
            } else {
                if let Some(coast) = coasting.take() {
                    coast.end(self);
                }
                self.fire(jets_at(&on));
                self.step(CYCLE);
                self.fire(jets_at(&[]));
            }
            look(self, fired);
        }
        if let Some(coast) = coasting {
            coast.end(self);
        }
    }

    fn fire(&mut self, jets: Box<ThrusterAssembly>) {
        self.dynamics
            .replace_model("thruster_assembly", jets)
            .expect("the jets are registered under this name");
    }
}

/// For how many cycles of the autopilot to integrate ahead where nothing fires.
const AHEAD: usize = 10;

/// From when nothing fires on, integrated ahead. The attitude in between, which
/// the autopilot has to have, is that of turning steadily: gravity makes less than
/// 0.0001° of a difference to it in a second.
struct Coasting {
    /// Time elapsed and state at both ends.
    from: (f64, AugmentedState<SpacecraftState<Gcrs>>),
    to: (f64, AugmentedState<SpacecraftState<Gcrs>>),
    /// How many have passed.
    cycles: usize,
}

impl Coasting {
    fn ahead(drift: &mut Drift) -> Self {
        let from = (drift.elapsed, drift.state.clone());
        drift.step(AHEAD as f64 * CYCLE);
        Self {
            from,
            to: (drift.elapsed, drift.state.clone()),
            cycles: 0,
        }
    }

    /// After the cycles that have passed. Not to integrate on from.
    fn now(&self) -> (f64, AugmentedState<SpacecraftState<Gcrs>>) {
        let [(start, from), (_, to)] = [&self.from, &self.to];
        if self.cycles == AHEAD {
            return self.to.clone();
        }
        let share = self.cycles as f64 / AHEAD as f64;
        let between = |a: &Vector3<f64>, b: &Vector3<f64>| a.lerp(b, share);
        let [orbit, next] = [&from.plant.orbit, &to.plant.orbit];
        let [attitude, turned] = [&from.plant.attitude, &to.plant.attitude];
        let mut state = from.clone();
        state.plant.orbit = OrbitalState::new_in_frame(
            between(orbit.position(), next.position()),
            between(orbit.velocity(), next.velocity()),
        );
        state.plant.attitude = AttitudeState::new(
            attitude.orientation().slerp(&turned.orientation(), share),
            between(&attitude.angular_velocity, &turned.angular_velocity),
        );
        (start + self.cycles as f64 * CYCLE, state)
    }

    /// Integrate to there.
    fn end(self, drift: &mut Drift) {
        (drift.elapsed, drift.state) = self.from;
        drift.step(self.cycles as f64 * CYCLE);
    }
}

/// North of the ecliptic, in GCRS axes.
fn ecliptic_north() -> Vector3<f64> {
    let obliquity = 23.439_f64.to_radians();
    Vector3::new(0.0, -obliquity.sin(), obliquity.cos())
}

/// The platform as it was aligned for the slow roll: at a pitch of 90° and without
/// yaw, the nose is to the north of the ecliptic (Flight Plan p. 1-18). Which way
/// its x axis was within the ecliptic is not known, and only says where the roll
/// starts.
fn roll_platform() -> UnitQuaternion<f64> {
    UnitQuaternion::face_towards(&-ecliptic_north(), &Vector3::y())
}

/// The slow roll of the second night, started as the checklist has it (CSM
/// Operations Checklist, pp. F 9-6 and F 9-7). Left out is that the crew lets the
/// roll be 30° off before it switches the jets off, as they do not fire then.
pub struct SlowRoll {
    drift: Drift,
    platform: UnitQuaternion<f64>,
    autopilot: Autopilot,
    /// The gimbals at the attitude held before the roll [deg].
    held: [f64; 3],
    /// From the start of the roll on.
    motion: Motion,
}

impl SlowRoll {
    /// Wait for `time` seconds for the rates to get down. The spacecraft turns at
    /// `rate` [deg/s, body axes] when the wait begins.
    pub fn wait(from: &Craft, row: &MassRow, rate: Vector3<f64>, time: f64) -> Self {
        let platform = roll_platform();
        let attitude = frames::attitude_at(nasa::SLOW_ROLL_FROM, &platform);
        let mut drift = Drift::new(from, row, attitude).turning_at(rate);
        let held = drift.gimbals(&platform);
        // Two quads next to each other are switched off, so that single jets
        // fire. The autopilot goes on counting on both of a pair.
        let all = [A, B, C, D];
        let mut autopilot = drift.autopilot(&platform, 0.5, &all);
        let switches = Switches {
            quads: &[A, B],
            axes: [true; 3],
        };
        drift.steer(&mut autopilot, &platform, &switches, time, |_, _| {});
        Self {
            drift,
            platform,
            autopilot,
            held,
            motion: Vec::new(),
        }
    }

    /// Have the autopilot roll on from the gimbal angles `desired` [deg] for
    /// `time` seconds.
    pub fn start(&mut self, desired: [f64; 3], time: f64) {
        self.autopilot.roll_from(desired, ROLL_RATE);
        // Pitch and yaw are switched to the hand controller. The spacecraft is out
        // of balance: held in pitch and yaw as well, it would roll about its centre
        // line, and the nose would stray by 27° once let go.
        let switches = Switches {
            quads: &[A, B, C, D],
            axes: [true, false, false],
        };
        let state = |drift: &Drift| (drift.craft(), drift.attitude());
        self.motion = vec![state(&self.drift)];
        let mut cycles = 0;
        self.drift.steer(
            &mut self.autopilot,
            &self.platform,
            &switches,
            time,
            |drift, _| {
                cycles += 1;
                if cycles % 100 == 0 {
                    self.motion.push(state(drift));
                }
            },
        );
    }

    /// Roll until ground elapsed time `until` with all jets switched off: how far
    /// the nose gets at most from where it was at the start [deg], and the motion.
    pub fn roll_on(mut self, until: f64) -> (f64, Motion) {
        let motion = &mut self.motion;
        self.drift.float(until - self.drift.craft().get, |drift| {
            motion.push((drift.craft(), drift.attitude()));
        });
        let nose = |attitude: &UnitQuaternion<f64>| attitude * Vector3::x();
        let (_, start) = &self.motion[0];
        let off = |(_, now): &(Craft, _)| nose(now).angle(&nose(start)).to_degrees();
        let farthest = self.motion.iter().map(off).fold(0.0, f64::max);
        (farthest, self.motion)
    }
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
    let platform = frames::platform(from);
    let [mut time, mut pulses] = [0.0; 2];
    let mut settled = false;
    let mut drift = Drift::new(from, row, nose_down(from, 45.0));
    let mut autopilot = drift.autopilot(&platform, 0.5, quads);
    let switches = Switches {
        quads,
        axes: [true; 3],
    };
    drift.steer(
        &mut autopilot,
        &platform,
        &switches,
        7200.0,
        |drift, fired| {
            // At first it takes a while to reach the edge of the deadband.
            if !settled {
                settled = fired[1];
            } else if (drift.nose_off_nadir() % 90.0 - 45.0).abs() < 10.0 {
                time += CYCLE;
                pulses += f64::from(u8::from(fired[1]));
            }
        },
    );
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
    let nasa::PlatformAngles { platform, angles } = nasa::REST_ATTITUDE;
    let platform = frames::platform(&coast(after_loi2, platform));
    let attitude = frames::attitude_at(angles, &platform);
    let mut drift = Drift::new(&coast(after_loi2, begin), row, attitude);
    let (when, _) = nasa::REST_ANTENNA;
    let mut rest = Rest {
        antenna: antenna_to_earth(&coast(after_loi2, when), &attitude),
        motion: vec![(drift.craft(), drift.attitude())],
        ..Rest::default()
    };
    let quads = [A, D];
    let mut autopilot = drift.autopilot(&platform, nasa::REST_DEADBAND, &quads);
    let switches = Switches {
        quads: &quads,
        axes: [true; 3],
    };
    let to_jets = quad_axes().inverse();
    let mut cycles = 0;
    drift.steer(
        &mut autopilot,
        &platform,
        &switches,
        end - begin,
        |drift, fired| {
            rest.pulses += fired.into_iter().filter(|&fired| fired).count();
            cycles += 1;
            if cycles % 10 == 0 {
                let off = to_jets * (attitude.inverse() * drift.attitude()).scaled_axis();
                for (most, off) in rest.off.iter_mut().zip(off.iter()) {
                    *most = most.max(off.to_degrees().abs());
                }
            }
            if cycles % 100 == 0 {
                rest.motion.push((drift.craft(), drift.attitude()));
            }
        },
    );
    rest
}

/// From how many directions of the first rate the slow roll is tried. An odd
/// number, for one of them to be the median.
pub const ROLLS: usize = 33;

/// What the attitude does between the burns.
#[derive(Debug, Clone, Default)]
pub struct Coasts {
    /// How far the nose strays in the slow roll [deg]: the median of the
    /// [`ROLLS`], and the most.
    pub roll: [f64; 2],
    /// In how many of them it stays within [`nasa::NIGHT_ROLL_WITHIN`].
    pub rolls_within: usize,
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
        /// For how long the jets stay on after the roll starts [s].
        const TURNING: f64 = 60.0;
        let [begin, end] = nasa::NIGHT_ROLL;
        let from = coast(after_mcc2, nasa::SLOW_ROLL_WAIT);
        let wait = begin - TURNING - from.get;
        // Which way it still turned when the wait began is not known. How fast, and
        // for how long the jets then stayed on, make less of a difference.
        let roll = |i: usize| {
            let (sin, cos) = (i as f64 * 360.0 / ROLLS as f64).to_radians().sin_cos();
            let mut roll = SlowRoll::wait(&from, row, Vector3::new(0.0, cos, sin) * 0.05, wait);
            roll.start(roll.held, TURNING);
            roll.roll_on(end)
        };
        const THREADS: usize = 8;
        let mut rolls: Vec<_> = thread::scope(|scope| {
            let roll = &roll;
            let threads: Vec<_> = (0..THREADS)
                .map(|i| {
                    scope.spawn(move || (i..ROLLS).step_by(THREADS).map(roll).collect::<Vec<_>>())
                })
                .collect();
            threads.into_iter().flat_map(joined).collect()
        });
        rolls.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.rolls_within = rolls.partition_point(|(off, _)| *off < nasa::NIGHT_ROLL_WITHIN);
        let most = rolls.pop().expect("there are some of them");
        let median = rolls.swap_remove(ROLLS / 2);
        self.roll = [median.0, most.0];
        self.roll_motion = [median.1, most.1];
    }

    /// Docked, in lunar orbit.
    pub fn orbit_moon(&mut self, after_loi2: &Craft, row: &MassRow) {
        thread::scope(|scope| {
            let quads: [&[Quad]; 2] = [&[C, D], &[A, B, C, D]];
            let between =
                quads.map(|quads| scope.spawn(move || between_pulses(after_loi2, row, quads)));
            let swing = scope.spawn(|| swing(after_loi2, row));
            self.rest = rest(after_loi2, row);
            self.swing = joined(swing);
            self.between_pulses = between.map(joined);
        });
    }
}

/// What a thread came to, or its panic.
fn joined<T>(thread: thread::ScopedJoinHandle<T>) -> T {
    thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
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
        craft.state =
            OrbitalState::new_in_frame(out * radius, along * (arika::moon::MU / radius).sqrt());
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

    /// Without torque, the roll is a free rotation. The numbers come from
    /// Euler's equations written out in Python.
    #[test]
    fn the_nose_wanders_as_euler_says() {
        let start = Craft::at(&MCC2_IGNITION);
        let attitude = frames::attitude_at([0.0, 90.0, 0.0], &roll_platform());
        for (rate, expected) in [
            // About the centre line, the spacecraft is out of balance.
            ([0.3, 0.0, 0.0], 26.692),
            // As a torque about the centre line leaves it, and then not quite.
            ([0.3, -0.00439, -0.00516], 2.908),
            ([0.3, -0.00139, -0.00516], 13.208),
            ([0.3, -0.00439, -0.00816], 11.251),
        ] {
            let drift = Drift::new(&start, &after(MCC2), attitude).turning_at(rate.into());
            let roll = SlowRoll {
                motion: vec![(drift.craft(), drift.attitude())],
                drift,
                platform: roll_platform(),
                autopilot: Autopilot::new([0.0; 3], 0.5, &[], [1.0; 3]),
                held: [0.0, 90.0, 0.0],
            };
            let (farthest, _) = roll.roll_on(start.get + 20_000.0);
            assert!(
                (farthest - expected).abs() < 0.02,
                "{rate:?}: {farthest}°, not {expected}°"
            );
        }
    }

    /// At the first try the crew had the computer roll on from an old angle. To
    /// catch up, it rolled the spacecraft at 0.7°/s, which the ground put down to
    /// 0.4°/s, the most it corrects an angle with, on top of the 0.3°/s that it was
    /// told (*Apollo Flight Journal* at 35:07:53). It leaves up to 0.1°/s of a
    /// rate error.
    #[test]
    fn the_roll_is_too_fast_from_an_old_angle() {
        let start = Craft::at(&MCC2_IGNITION);
        let row = after(MCC2);
        for (behind, expected) in [(0.0, 0.3), (60.0, 0.7)] {
            let mut roll = SlowRoll::wait(&start, &row, Vector3::zeros(), 1200.0);
            let mut desired = roll.held;
            desired[0] += behind;
            roll.start(desired, 60.0);
            let rate = roll.drift.rate().x.to_degrees();
            assert!((rate - expected).abs() < 0.05, "{rate}°/s from {behind}°");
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

    /// What a jet is late by in the first cycle, it is not again in the next ones.
    #[test]
    fn a_jet_that_stays_on_starts_once() {
        let orbit = round_orbit();
        let platform = frames::platform(&orbit);
        let mut drift = Drift::new(&orbit, &after(LOI2), nose_down(&orbit, 0.0));
        let quads = [A, C];
        let mut autopilot = drift.autopilot(&platform, 0.5, &quads);
        let switches = Switches {
            quads: &quads,
            axes: [false, true, false],
        };
        let mut desired = drift.gimbals(&platform);
        desired[1] += 20.0;
        autopilot.roll_from(desired, 0.0);
        // It takes 1.1 s to find the rates.
        drift.steer(&mut autopilot, &platform, &switches, 1.1, |_, fired| {
            assert_eq!(fired, [false; 3]);
        });
        let before = drift.state.plant.mass;
        let cycles = 10;
        let mut fired = 0;
        let time = f64::from(cycles) * CYCLE;
        drift.steer(
            &mut autopilot,
            &platform,
            &switches,
            time,
            |_, [_, pitch, _]| {
                fired += i32::from(pitch);
            },
        );
        assert_eq!(fired, cycles);
        let used = (before - drift.state.plant.mass) * rcs::SPECIFIC_IMPULSE * 9.806_65;
        let late = rcs::THRUST * rcs::SHORTEST_PULSE - rcs::SHORTEST_IMPULSE;
        let expected = 2.0 * (rcs::THRUST * time - late);
        assert!((used - expected).abs() < 0.01, "{used} N·s, not {expected}");
    }

    #[test]
    fn the_autopilot_holds_the_attitude() {
        let orbit = round_orbit();
        let attitude = nose_down(&orbit, 45.0);
        let mut drift = Drift::new(&orbit, &after(LOI2), attitude);
        let platform = frames::platform(&orbit);
        let quads = [A, B, C, D];
        let mut autopilot = drift.autopilot(&platform, 0.5, &quads);
        let switches = Switches {
            quads: &quads,
            axes: [true; 3],
        };
        let mut pulses = 0;
        drift.steer(
            &mut autopilot,
            &platform,
            &switches,
            3000.0,
            |drift, fired| {
                pulses += usize::from(fired.contains(&true));
                let off = attitude.angle_to(&drift.attitude()).to_degrees();
                assert!(off < 1.0, "{off}°");
            },
        );
        assert!(pulses > 10);
    }
}
