//! Coasting, burning, and solving for a burn that arrives somewhere.

use std::ops::ControlFlow;
use std::sync::Arc;

use arika::body::KnownBody;
use arika::earth::{J2, J3, J4, MU as MU_EARTH, R as R_EARTH};
use arika::ephemeris::{AnalyticalEphemeris, BodyEphemeris};
use arika::epoch::Epoch;
use arika::frame::Gcrs;
use arika::moon::MU as MU_MOON;
use nalgebra::{DMatrix, DVector, UnitQuaternion, UnitVector3, Vector3};
use orts::model::{ExternalLoads, HasFrame, HasOrbit, Model};
use orts::orbital::central_body::{SphereCrossing, third_bodies};
use orts::orbital::gravity::PointMass;
use orts::orbital::{OrbitalState, OrbitalSystem};
use orts::perturbations::ZonalGravity;
use utsuroi::{Crossing, Dop853, RootEvent, RootSearch, RootSet, RootSlot, Tolerances};

use crate::frames::{Craft, angle_difference, ephemeris_epoch};
use crate::nasa::{LANDING_SITE_RADIUS, Manoeuvre, ORBIT_INSERTION, SPS_RATED_THRUST};
use crate::sps::{self, Firing};

/// Distance from the Moon at which the centre of integration changes [km]: the
/// radius of its sphere of influence.
///
/// The forces on the two sides agree closely, not exactly. Around the Moon,
/// Earth is a point mass, and the Moon's own acceleration is the one that Earth
/// and the Sun give it rather than that of its ephemeris. What is left shows in
/// how the results depend on this distance; see `allowed` in `main.rs`.
const SPHERE_OF_INFLUENCE: f64 = 66_100.0;
const TOLERANCES: Tolerances = Tolerances {
    atol: 1e-10,
    rtol: 1e-11,
};
/// Interval between recorded states [s], shorter on the way to orbit, where the
/// acceleration changes.
pub fn output_interval(get: f64) -> f64 {
    match get < ORBIT_INSERTION.get {
        true => 5.0,
        false => 60.0,
    }
}

/// The gravitational parameter of the body that `from` is relative to [km³/s²], and
/// what acts besides its point mass, from there on.
pub fn forces<S>(from: &Craft) -> (f64, Vec<Box<dyn Model<S>>>)
where
    S: HasFrame<Frame = Gcrs> + HasOrbit,
{
    const BODIES: [KnownBody; 3] = [KnownBody::Earth, KnownBody::Sun, KnownBody::Moon];
    let ephemeris: Arc<dyn BodyEphemeris> = Arc::new(AnalyticalEphemeris);
    let others = third_bodies(&from.body_centric(), &BODIES, &ephemeris)
        .expect("each of them has an ephemeris");
    let mut models: Vec<Box<dyn Model<S>>> = Vec::new();
    if from.body == KnownBody::Earth {
        let zonal = ZonalGravity::new(MU_EARTH, R_EARTH, J2, Some(J3), Some(J4));
        models.push(Box::new(zonal));
    }
    models.extend(others.into_iter().map(|body| Box::new(body) as _));
    (from.body.properties().mu, models)
}

/// Gravity from where `from` is on.
pub fn gravity(from: &Craft) -> OrbitalSystem<Gcrs> {
    let (mu, models) = forces(from);
    let point_mass = OrbitalSystem::new(mu, Box::new(PointMass))
        .with_epoch(ephemeris_epoch(from.get))
        .with_body_radius(from.body.properties().radius);
    models
        .into_iter()
        .fold(point_mass, OrbitalSystem::with_model)
}

/// Forward, opposite the orbit normal, and down: the axes the crew's burn data
/// are in (GSOP section 5.3.3.3.1).
fn local_vertical_axes(state: &OrbitalState<Gcrs>) -> [Vector3<f64>; 3] {
    let up = state.position().normalize();
    let normal = state.position().cross(state.velocity()).normalize();
    [normal.cross(&up), -normal, -up]
}

/// A firing, or the hydrogen vent. Time runs from its start.
#[derive(Debug, Clone)]
pub enum Thrust {
    /// Constant acceleration along the velocity [km/s²].
    Vent { acceleration: f64 },
    /// The S-IVB's second burn: the direction turns at a constant rate from the
    /// local horizontal.
    Steered {
        profile: Profile,
        /// Above the horizontal [rad], and its rate [rad/s].
        pitch: [f64; 2],
        /// Out of the orbit plane, opposite its normal [rad], and its rate
        /// [rad/s].
        yaw: [f64; 2],
    },
    /// A direction fixed in inertial space.
    Fixed {
        profile: Profile,
        direction: Vector3<f64>,
    },
}

/// Constant thrust on a mass that the propellant leaves at a constant rate.
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    /// [s]
    pub duration: f64,
    /// Total velocity change [km/s].
    pub delta_v: f64,
    /// Mass at ignition over mass at cut-off.
    pub mass_ratio: f64,
}

impl Profile {
    /// Acceleration [km/s²] `t` seconds after ignition. Its integral over the
    /// burn is `delta_v`.
    fn acceleration(&self, t: f64) -> f64 {
        let burnt_per_second = (1.0 - 1.0 / self.mass_ratio) / self.duration;
        let exhaust_speed = self.delta_v / self.mass_ratio.ln();
        exhaust_speed * burnt_per_second / (1.0 - burnt_per_second * t)
    }

    /// Thrust [N] and exhaust speed [m/s] on a mass at ignition [kg].
    pub fn thrust(&self, mass: f64) -> (f64, f64) {
        let exhaust_speed = self.delta_v * 1e3 / self.mass_ratio.ln();
        let flow = mass * (1.0 - 1.0 / self.mass_ratio) / self.duration;
        (exhaust_speed * flow, exhaust_speed)
    }
}

impl Model<OrbitalState<Gcrs>> for Thrust {
    fn name(&self) -> &str {
        "thrust"
    }

    fn eval(
        &self,
        t: f64,
        state: &OrbitalState<Gcrs>,
        _epoch: Option<&Epoch>,
    ) -> ExternalLoads<Gcrs> {
        ExternalLoads::acceleration(match self {
            Thrust::Vent { acceleration } => state.velocity().normalize() * *acceleration,
            Thrust::Steered {
                profile,
                pitch,
                yaw,
            } => {
                let [forward, side, down] = local_vertical_axes(state);
                let (sin_pitch, cos_pitch) = (pitch[0] + pitch[1] * t).sin_cos();
                let (sin_yaw, cos_yaw) = (yaw[0] + yaw[1] * t).sin_cos();
                let level = forward * cos_yaw + side * sin_yaw;
                (level * cos_pitch - down * sin_pitch) * profile.acceleration(t)
            }
            Thrust::Fixed { profile, direction } => direction * profile.acceleration(t),
        })
    }
}

/// What was flown, every [`output_interval`] and at the end of each step.
pub type Track = Vec<Craft>;
/// The same, with the attitude: from body axes to GCRS.
pub type Motion = Vec<(Craft, UnitQuaternion<f64>)>;

/// A quantity that ends a coast where it rises through zero.
type Until<'a> = &'a dyn Fn(&Craft) -> f64;

struct Rise<'a> {
    from: &'a Craft,
    quantity: Until<'a>,
}

impl RootEvent<OrbitalState<Gcrs>> for Rise<'_> {
    fn value(&self, t: f64, state: &OrbitalState<Gcrs>) -> f64 {
        (self.quantity)(&self.from.later(t, state))
    }

    fn crossing(&self) -> Crossing {
        Crossing::Rising
    }
}

/// Integrate to ground elapsed time `until` around one body, or until one of
/// `events` happens, whose index comes back.
fn integrate(
    from: &Craft,
    until: f64,
    system: &OrbitalSystem<Gcrs>,
    mut track: Option<&mut Track>,
    events: &[&dyn RootEvent<OrbitalState<Gcrs>>],
) -> (Craft, Option<usize>) {
    let mut stepper = Dop853.stepper(system, from.state.clone(), 0.0, 1.0, TOLERANCES);
    if track.is_some() {
        stepper = stepper.sample_every(output_interval(from.get));
    }
    let mut slots = vec![RootSlot::new(); events.len()];
    let mut roots =
        RootSet::new(events, &mut slots, RootSearch::default()).expect("one slot per event");
    stepper
        .advance_to_roots(
            until - from.get,
            |t, state| {
                if let Some(track) = &mut track {
                    track.push(from.later(t, state));
                }
            },
            |_, _| ControlFlow::<()>::Continue(()),
            &mut roots,
        )
        .expect("the trajectory stays finite");
    let event = roots.hits().next().map(|hit| hit.event);
    let mut craft = from.later(stepper.t(), stepper.state());
    if event.is_none() {
        craft.get = until;
    }
    (craft, event)
}

/// Coast to ground elapsed time `until`, or until `event` happens. Tells
/// whether it did.
fn coast_or(
    from: &Craft,
    until: f64,
    event: Option<Until>,
    mut track: Option<&mut Track>,
) -> (Craft, bool) {
    let ephemeris = &AnalyticalEphemeris;
    let moon_distance = from.relative_to(KnownBody::Moon).state.position().norm();
    let mut body = match moon_distance < SPHERE_OF_INFLUENCE {
        true => KnownBody::Moon,
        false => KnownBody::Earth,
    };
    let mut craft = from.clone();
    while craft.get < until {
        craft = craft.relative_to(body);
        let start = craft.body_centric();
        let (change, other) = match body {
            KnownBody::Moon => (
                SphereCrossing::leaving(&start, KnownBody::Moon, SPHERE_OF_INFLUENCE, ephemeris),
                KnownBody::Earth,
            ),
            _ => (
                SphereCrossing::entering(&start, KnownBody::Moon, SPHERE_OF_INFLUENCE, ephemeris),
                KnownBody::Moon,
            ),
        };
        let change = change.expect("the Moon has an ephemeris");
        let rise = event.map(|quantity| Rise {
            from: &craft,
            quantity,
        });
        let mut events: Vec<&dyn RootEvent<_>> = vec![&change];
        events.extend(rise.as_ref().map(|rise| rise as &dyn RootEvent<_>));
        let system = gravity(&craft);
        let (next, happened) = integrate(&craft, until, &system, track.as_deref_mut(), &events);
        craft = next;
        match happened {
            Some(0) => body = other,
            Some(_) => return (craft, true),
            None => {}
        }
    }
    (craft, false)
}

/// Coast to ground elapsed time `until`, and add what was flown to `track`.
pub fn coast_along(from: &Craft, until: f64, track: Option<&mut Track>) -> Craft {
    coast_or(from, until, None, track).0
}

/// Coast to ground elapsed time `until`.
pub fn coast(from: &Craft, until: f64) -> Craft {
    coast_along(from, until, None)
}

/// Fire for `duration` seconds.
pub fn fire(
    from: &Craft,
    thrust: impl Model<OrbitalState<Gcrs>> + 'static,
    duration: f64,
    track: Option<&mut Track>,
) -> Craft {
    let system = gravity(from).with_model(thrust);
    integrate(from, from.get + duration, &system, track, &[]).0
}

impl Manoeuvre {
    fn profile(&self, delta_v: f64) -> Profile {
        Profile {
            duration: self.duration,
            delta_v,
            mass_ratio: self.mass[0] / self.mass[1],
        }
    }

    /// Fire the service propulsion engine for a velocity change of `delta_v`
    /// [km/s] in GCRS axes. `None` for a burn of the thrusters.
    pub fn fire_sps(
        &self,
        from: &Craft,
        delta_v: Vector3<f64>,
        track: Option<&mut Track>,
    ) -> Option<Firing> {
        let profile = self.profile(delta_v.norm());
        let engine = self.sps.as_ref()?;
        Some(sps::fire(from, engine, &profile, delta_v, track))
    }

    /// Fire with a velocity change of `delta_v` [km/s] in GCRS axes.
    pub fn fire(
        &self,
        from: &Craft,
        delta_v: Vector3<f64>,
        mut track: Option<&mut Track>,
    ) -> Craft {
        if let Some(firing) = self.fire_sps(from, delta_v, track.as_deref_mut()) {
            return firing.craft;
        }
        let thrust = Thrust::Fixed {
            profile: self.profile(delta_v.norm()),
            direction: delta_v.normalize(),
        };
        fire(from, thrust, self.duration, track)
    }

    /// Turn within the orbit plane that the guidance computer applies to the
    /// burn data: half the angle it expects the spacecraft to travel during the
    /// burn, so that the burn is level on average rather than at ignition.
    ///
    /// The angle follows from the mass and the speed at ignition (GSOP figure
    /// 3.3-7), and so exceeds the one travelled. What counts here is the
    /// attitude the spacecraft held, so the approximation is part of it: for
    /// LOI-1 it makes 2.6°, and the apocynthion differs by 24 km.
    /// <https://www.ibiblio.org/apollo/Documents/j2-80-R-567-SEC5-REV11_text.pdf>
    fn turn(&self, state: &OrbitalState<Gcrs>) -> UnitQuaternion<f64> {
        let momentum = state.position().cross(state.velocity());
        let rate = momentum.norm() / state.position().norm_squared();
        let burn_time = self.delta_v * 1e3 * self.mass[0] / SPS_RATED_THRUST;
        UnitQuaternion::from_axis_angle(
            &UnitVector3::new_normalize(momentum),
            rate * burn_time / 2.0,
        )
    }

    /// The velocity change [km/s] in GCRS axes that the crew's burn data ask
    /// for, with the size that was achieved.
    pub fn as_read_to_the_crew(&self, at: &Craft) -> Vector3<f64> {
        let state = at.relative_to(self.reference).state;
        let [forward, side, down] = local_vertical_axes(&state);
        let [x, y, z] = self.pad;
        let turned = self.turn(&state) * (forward * x + down * z) + side * y;
        turned.normalize() * self.delta_v
    }

    /// The burn data [km/s] that would ask for `delta_v` [km/s].
    pub fn burn_data(&self, at: &Craft, delta_v: Vector3<f64>) -> [f64; 3] {
        let state = at.relative_to(self.reference).state;
        let axes = local_vertical_axes(&state);
        let side = axes[1] * delta_v.dot(&axes[1]);
        let level = self.turn(&state).inverse() * (delta_v - side) + side;
        axes.map(|axis| level.dot(&axis))
    }

    /// Solve for the velocity change [km/s] that brings the spacecraft to the
    /// positions of `targets` at their times. Each comes with its uncertainty
    /// [km], by which its miss is weighted.
    pub fn aim(&self, from: &Craft, targets: &[(Craft, f64)]) -> Vector3<f64> {
        let miss = |x: &DVector<f64>| {
            let mut craft = self.fire(from, Vector3::new(x[0], x[1], x[2]), None);
            let mut misses = Vec::new();
            for (target, uncertainty) in targets {
                craft = coast(&craft, target.get);
                let arrival = craft.relative_to(target.body).state;
                let miss = (arrival.position() - target.state.position()) / *uncertainty;
                misses.extend_from_slice(miss.as_slice());
            }
            DVector::from_vec(misses)
        };
        let guess = DVector::from_column_slice(self.as_read_to_the_crew(from).as_slice());
        let solution = solve(miss, guess, &[1e-6; 3], 0.1);
        Vector3::new(solution[0], solution[1], solution[2])
    }
}

/// Least squares by the Levenberg-Marquardt method: Newton's method, damped
/// where its step does not help.
///
/// `steps` are those of the difference quotients. Solved means that the next
/// step would change the residual by less than `tolerance`. Panics where it
/// gets stuck before: a burn that misses must not pass for a solution, as the
/// next one would make up for it.
pub fn solve(
    residual: impl Fn(&DVector<f64>) -> DVector<f64>,
    mut x: DVector<f64>,
    steps: &[f64],
    tolerance: f64,
) -> DVector<f64> {
    let mut error = residual(&x);
    let mut damping = 1e-3;
    for _ in 0..50 {
        let columns: Vec<_> = (0..x.len())
            .map(|i| {
                let mut offset = DVector::zeros(x.len());
                offset[i] = steps[i];
                (residual(&(&x + &offset)) - &error) / steps[i]
            })
            .collect();
        let jacobian = DMatrix::from_columns(&columns);
        let normal = jacobian.tr_mul(&jacobian);
        let gradient = jacobian.tr_mul(&error);
        let step = |damping: f64| {
            let mut damped = normal.clone();
            for i in 0..x.len() {
                damped[(i, i)] *= 1.0 + damping;
            }
            damped.cholesky().map(|damped| -damped.solve(&gradient))
        };
        if step(0.0).is_some_and(|step| (&jacobian * step).norm() < tolerance) {
            return x;
        }
        let improved = (0..12).find_map(|_| {
            let candidate = &x + step(damping)?;
            let candidate_error = residual(&candidate);
            let improves = candidate_error.norm() < error.norm();
            damping *= if improves { 0.1 } else { 10.0 };
            improves.then_some((candidate, candidate_error))
        });
        (x, error) = improved
            .unwrap_or_else(|| panic!("no step improves on a residual of {:.3e}", error.norm()));
    }
    panic!("not converged: residual {:.3e}", error.norm());
}

/// Coast to the closest approach to the Moon, no later than `limit`.
pub fn pericynthion(from: &Craft, limit: f64) -> Craft {
    let receding = |craft: &Craft| {
        let state = craft.relative_to(KnownBody::Moon).state;
        state.position().dot(state.velocity())
    };
    let (craft, passed) = coast_or(from, limit, Some(&receding), None);
    assert!(passed, "the craft does not pass the Moon by {limit} s");
    craft
}

/// The time nearest to `get` at which the craft, in lunar orbit, is above
/// `longitude` [deg].
pub fn time_above_longitude(from: &Craft, longitude: f64, get: f64) -> f64 {
    // A little less than half, so that it passes only once. A revolution takes
    // 1 h 58 min.
    const HALF_A_REVOLUTION: f64 = 3540.0;
    // The orbit is retrograde: the longitude decreases.
    let past = |craft: &Craft| {
        angle_difference(longitude, craft.observe().longitude)
            .to_radians()
            .sin()
    };
    let start = coast(from, get - HALF_A_REVOLUTION);
    let (craft, passed) = coast_or(&start, get + HALF_A_REVOLUTION, Some(&past), None);
    assert!(passed, "the craft does not pass above {longitude}°");
    craft.get
}

/// Apocynthion and pericynthion altitude [km] of the orbit.
pub fn apsides(craft: &Craft) -> [f64; 2] {
    let (r, v) = (craft.state.position(), craft.state.velocity());
    let semi_major_axis = 1.0 / (2.0 / r.norm() - v.norm_squared() / MU_MOON);
    let semi_latus_rectum = r.cross(v).norm_squared() / MU_MOON;
    let eccentricity = (1.0 - semi_latus_rectum / semi_major_axis).sqrt();
    [1.0 + eccentricity, 1.0 - eccentricity]
        .map(|factor| semi_major_axis * factor - LANDING_SITE_RADIUS)
}
