//! From the launch pad to orbit.
//!
//! The thrust, the mass and, until the guidance takes over, the attitude are
//! those measured in flight. From there on the attitude is solved for, as the
//! guidance did, so that the third stage cuts off in the planned orbit.

use arika::earth::OMEGA;
use arika::earth::ellipsoid::{WGS84_A, WGS84_F};
use arika::epoch::Epoch;
use arika::frame::Gcrs;
use nalgebra::{DVector, Vector3};
use orts::model::{ExternalLoads, Model};
use orts::orbital::OrbitalState;

use crate::flight::{Track, fire, solve};
use crate::frames::{Craft, earth_pole, pad_axes};
use crate::nasa::{self, saturn_v};

/// Of the whole vehicle, a guess.
const DRAG_COEFFICIENT: f64 = 0.5;

/// A piece of a table of (ground elapsed time [s], quantity), straight between
/// two of its points. Two points at the same time are a step.
#[derive(Debug, Clone, Copy)]
struct Line {
    from: [f64; 2],
    slope: f64,
}

impl Line {
    /// The piece of `table` around `time`, which is at none of the points. The
    /// first and the last value hold outside.
    fn of(table: &[[f64; 2]], time: f64) -> Self {
        let next = table.partition_point(|point| point[0] < time);
        let from = table[next.saturating_sub(1)];
        let to = table[next.min(table.len() - 1)];
        let slope = match to[0] > from[0] {
            true => (to[1] - from[1]) / (to[0] - from[0]),
            false => 0.0,
        };
        Self { from, slope }
    }

    fn at(&self, time: f64) -> f64 {
        self.from[1] + self.slope * (time - self.from[0])
    }
}

/// What moves the launch vehicle while none of the tables has a corner.
struct Leg {
    /// Ground elapsed time at its start [s].
    start: f64,
    /// Up, down-range and right as seen from the pad: [`pad_axes`].
    axes: [Vector3<f64>; 3],
    pole: Vector3<f64>,
    /// [N]
    thrust: Line,
    /// [kg]
    mass: Line,
    /// Of the thrust, from up towards down-range [deg].
    pitch: Line,
    /// Of the thrust, to the right [deg].
    yaw: Line,
}

impl Leg {
    /// Drag in air that turns with Earth [N].
    fn drag(&self, state: &OrbitalState<Gcrs>) -> Vector3<f64> {
        let position = state.position();
        let sin_latitude = position.dot(&self.pole) / position.norm();
        let altitude = position.norm() - WGS84_A * (1.0 - WGS84_F * sin_latitude.powi(2));
        let velocity = (state.velocity() - self.pole.cross(position) * OMEGA) * 1e3;
        let pressure = tobari::exponential::density(altitude) * velocity.norm_squared() / 2.0;
        let area = std::f64::consts::PI / 4.0 * saturn_v::DIAMETER.powi(2);
        -velocity.normalize() * (pressure * DRAG_COEFFICIENT * area)
    }
}

impl Model<OrbitalState<Gcrs>> for Leg {
    fn name(&self) -> &str {
        "launch vehicle"
    }

    fn eval(
        &self,
        t: f64,
        state: &OrbitalState<Gcrs>,
        _epoch: Option<&Epoch>,
    ) -> ExternalLoads<Gcrs> {
        let get = self.start + t;
        let [up, down_range, right] = self.axes;
        let (sin_pitch, cos_pitch) = self.pitch.at(get).to_radians().sin_cos();
        let (sin_yaw, cos_yaw) = self.yaw.at(get).to_radians().sin_cos();
        let direction = (up * cos_pitch + down_range * sin_pitch) * cos_yaw + right * sin_yaw;
        let force = direction * self.thrust.at(get) + self.drag(state);
        ExternalLoads::acceleration(force / self.mass.at(get) / 1e3)
    }
}

/// How far `craft` is from the orbit of `target` and, last, how far ahead of it
/// along that orbit: to the right and the left where the two orbits cross [km],
/// altitude [km], speed [m/s], vertical speed [m/s]; [km].
///
/// Altitude and speeds are compared where each craft is, as the guidance aimed
/// at numbers and not at a place. In this near-circular orbit, 2 km along it
/// change the speed by less than 1 mm/s.
pub fn orbit_miss(craft: &Craft, target: &Craft) -> ([f64; 5], f64) {
    let normal = |craft: &Craft| {
        let state = &craft.state;
        state.position().cross(state.velocity()).normalize()
    };
    let radius = target.state.position().norm();
    let up = target.state.position() / radius;
    let forward = normal(target).cross(&up);
    let vertical = |craft: &Craft| {
        let state = &craft.state;
        state.position().normalize().dot(state.velocity())
    };
    let position = craft.state.position();
    (
        [
            normal(craft).dot(&up) * radius,
            normal(craft).dot(&forward) * radius,
            craft.observe().altitude - target.observe().altitude,
            (craft.state.velocity().norm() - target.state.velocity().norm()) * 1e3,
            (vertical(craft) - vertical(target)) * 1e3,
        ],
        position.dot(&forward).atan2(position.dot(&up)) * radius,
    )
}

/// How the guidance steers, and when it cuts the third stage off.
#[derive(Debug, Clone)]
pub struct Ascent {
    /// Pitch and yaw that the guidance asks for first, and at the cut-off
    /// [deg]. The vehicle turns to the first ones at the rate it did in flight;
    /// from there on the two change at constant rates.
    pitch: [f64; 2],
    yaw: [f64; 2],
    /// Ground elapsed time [s].
    pub cutoff: f64,
}

impl Ascent {
    fn from_unknowns(x: &DVector<f64>) -> Self {
        Self {
            pitch: [x[0], x[1]],
            yaw: [x[2], x[3]],
            cutoff: x[4],
        }
    }

    /// Thrust, mass, pitch and yaw over time.
    fn tables(&self) -> [Vec<[f64; 2]>; 4] {
        let [full, flow, tail] = [
            saturn_v::S_IVB_THRUST,
            saturn_v::S_IVB_FLOW,
            saturn_v::S_IVB_TAIL,
        ];
        let (ignited, mass) = (saturn_v::S_IVB_MAINSTAGE, saturn_v::S_IVB_MASS);
        let mut thrust = saturn_v::THRUST.to_vec();
        thrust.extend([
            [ignited, full],
            [self.cutoff, full],
            [self.cutoff + tail, 0.0],
        ]);
        let mut masses = saturn_v::MASS.to_vec();
        masses.extend([
            [ignited, mass],
            [self.cutoff, mass - flow * (self.cutoff - ignited)],
        ]);
        let guide = |table: &mut Vec<[f64; 2]>, angle: [f64; 2]| {
            let [start, held] = table[table.len() - 1];
            let turned = start + (angle[0] - held).abs() / saturn_v::GUIDANCE_TURN_RATE;
            table.extend([[turned, angle[0]], [self.cutoff, angle[1]]]);
        };
        let mut pitch = saturn_v::PITCH.to_vec();
        guide(&mut pitch, self.pitch);
        let mut yaw = vec![[saturn_v::GUIDANCE_START, 0.0]];
        guide(&mut yaw, self.yaw);
        [thrust, masses, pitch, yaw]
    }

    /// Fly from the pad to the time of orbit insertion.
    pub fn climb(&self, mut track: Option<&mut Track>) -> Craft {
        let [thrust, mass, pitch, yaw] = self.tables();
        let published = nasa::ascent();
        let pad = published[0];
        let end = nasa::ORBIT_INSERTION.get;
        let mut corners: Vec<f64> = [&thrust, &mass, &pitch, &yaw]
            .into_iter()
            .flatten()
            .map(|point| point[0])
            // To be compared at.
            .chain(published.iter().map(|point| point.get))
            .filter(|&get| get > pad.get && get < end)
            .collect();
        corners.push(end);
        corners.sort_by(f64::total_cmp);
        corners.dedup();

        let axes = pad_axes(&pad, saturn_v::AZIMUTH, saturn_v::PLATFORM_RELEASE);
        let mut craft = Craft::at(&pad);
        if let Some(track) = &mut track {
            track.push(craft.clone());
        }
        for next in corners {
            let middle = (craft.get + next) / 2.0;
            let leg = Leg {
                start: craft.get,
                axes,
                pole: earth_pole(craft.get),
                thrust: Line::of(&thrust, middle),
                mass: Line::of(&mass, middle),
                pitch: Line::of(&pitch, middle),
                yaw: Line::of(&yaw, middle),
            };
            craft = fire(&craft, leg, next - craft.get, track.as_deref_mut());
            craft.get = next;
        }
        craft
    }

    /// Five unknowns for an orbit: its plane (two numbers), the altitude, the
    /// speed and the vertical speed. Where in that orbit the vehicle then is
    /// stays open, as it did in flight.
    pub fn solve() -> Self {
        let target = Craft::at(&nasa::ORBIT_INSERTION);
        let miss = |x: &DVector<f64>| {
            DVector::from_column_slice(&orbit_miss(&Self::from_unknowns(x).climb(None), &target).0)
        };
        let guess = DVector::from_column_slice(&[65.0, 110.0, 0.0, 0.0, saturn_v::S_IVB_CUTOFF]);
        Self::from_unknowns(&solve(miss, guess, &[1e-3, 1e-3, 1e-3, 1e-3, 1e-2], 1e-3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flight::coast;

    #[test]
    fn a_step_belongs_to_neither_side() {
        let table = [[0.0, 1.0], [10.0, 3.0], [10.0, 7.0], [20.0, 7.0]];
        assert_eq!(Line::of(&table, 5.0).at(10.0), 3.0);
        assert_eq!(Line::of(&table, 15.0).at(10.0), 7.0);
        assert_eq!(Line::of(&table, -5.0).at(-10.0), 1.0);
        assert_eq!(Line::of(&table, 25.0).at(30.0), 7.0);
    }

    /// The solved attitude against the one the real guidance asked for, which
    /// the solution does not know of.
    #[test]
    fn the_guidance_pitches_as_the_real_one() {
        let [_, _, pitch, yaw] = Ascent::solve().tables();
        for &[time, flown] in saturn_v::GUIDANCE_PITCH {
            let solved = Line::of(&pitch, time).at(time);
            println!("{time} s: {solved:.1} deg, flown {flown} deg");
            assert!((solved - flown).abs() < 4.0, "{time} s: {solved}, {flown}");
        }
        for table in [pitch, yaw] {
            for pair in table.windows(2) {
                let [from, to] = [pair[0], pair[1]];
                let most = saturn_v::GUIDANCE_TURN_RATE * (to[0] - from[0]) + 1e-9;
                assert!((to[1] - from[1]).abs() <= most, "{from:?} to {to:?}");
            }
        }
    }

    #[test]
    fn the_miss_is_from_the_orbit_and_along_it() {
        let target = Craft::at(&nasa::ORBIT_INSERTION);
        let later = coast(&target, target.get + 10.0);
        let ([right, forward, ..], ahead) = orbit_miss(&later, &target);
        // Earth's oblateness turns the plane by 0.11 km in that time.
        assert!(
            right.abs() < 0.2 && forward.abs() < 0.2,
            "{right}, {forward}"
        );
        assert!((ahead - 77.9).abs() < 0.1, "{ahead}");

        // A degree to the left where the two orbits cross.
        let mut turned = target.clone();
        let axis = nalgebra::UnitVector3::new_normalize(*target.state.position());
        let turn = nalgebra::UnitQuaternion::from_axis_angle(&axis, 1f64.to_radians());
        *turned.state.velocity_mut() = turn * target.state.velocity();
        let ([right, forward, altitude, speed, vertical], ahead) = orbit_miss(&turned, &target);
        let degree = target.state.position().norm() * 1f64.to_radians().sin();
        assert!((forward + degree).abs() < 1e-6, "{forward}");
        for other in [right, altitude, speed, vertical, ahead] {
            assert!(other.abs() < 1e-6, "{other}");
        }
    }
}
