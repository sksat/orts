//! Apollo 11, from the launch pad to the entry interface.
//!
//! One continuous trajectory through every burn of the flight, held against the
//! states that NASA published for it. Gravity is that of Earth (with J2 to J4),
//! the Moon and the Sun, integrated around whichever of Earth and Moon is near.
//! Burns last as long as they did, and the mass falls as it did. In those of the
//! service propulsion engine, the attitude is integrated with the trajectory: the
//! thrust is where the spacecraft and the engine in its gimbals point. Two
//! stretches between the burns are flown once more with the attitude.
//!
//! What is put in and what comes out:
//!
//! - **Put in**: for the climb, the place of the pad, the thrust and the mass
//!   measured in flight, and the attitude until the guidance takes over after
//!   204 s. Then the time and length of each burn, and for three burns
//!   (separation from the S-IVB, LOI-1, LOI-2) the direction read up to the crew
//!   and the velocity change achieved. For the service propulsion engine, how it
//!   is mounted, and the spacecraft's centre of mass and inertia at ignition and
//!   at cut-off.
//! - **Solved for**: the burns where errors have to be taken out, as the flight
//!   did. The guidance of the climb leads to the orbit, though not to a place in
//!   it. TLI and the venting before it lead to the state ahead of the
//!   separation burn, MCC-2 to the position at LOI-1, TEI to where NASA says TEI
//!   alone would have led and, with less weight, to the position at MCC-5, and
//!   MCC-5 to the position of the actual entry.
//! - **Compared**: everything else, such as the climb on the first stage, the size
//!   of the burns solved for, the velocity on arrival, the lunar orbits, and the
//!   attitude and the engine's gimbal angles in the burns.
//!
//! Flying the published burns alone cannot work: 0.3 m/s in the speed after
//! TLI move the closest approach to the Moon by 190 km, and the published states
//! disagree by more than that.
//!
//! What is missing:
//!
//! - In lunar orbit, the Moon's uneven gravity, the lunar module's undocking and
//!   docking, and the small firings for attitude. The orbit after LOI-2 is
//!   3.6 km lower than published, and after 28 revolutions the craft is
//!   6 minutes ahead. So TEI ignites above the published longitude rather than
//!   at the published time.
//! - In space, drag and the pressure of sunlight, whose areas and drag
//!   coefficient would be guesses. Tried with NRLMSISE-00 and the solar activity
//!   of those days, they move no position by more than 3 km and no number by more
//!   than an eighth of what is allowed, even at three times the guess: the vent
//!   and the midcourse corrections, which are solved for, take them up.
//! - The flight from the entry interface to the splashdown, which cannot be
//!   reproduced without lift.
//!
//! Run: `cargo run --example apollo11 -p orts`
//! (add `--features rerun` to write `apollo11.rrd`, too)
//! Test: `cargo test --example apollo11 -p orts`

mod ascent;
mod autopilot;
mod coast;
mod flight;
mod frames;
mod nasa;
mod sps;
#[cfg(test)]
mod tests;

use arika::body::KnownBody;
use arika::earth::{MU as MU_EARTH, R as R_EARTH};
use arika::moon::MU as MU_MOON;
use nalgebra::DVector;
use orts::record::archetypes::OrbitalState as RecordOrbitalState;
use orts::record::components::{BodyRadius, GravitationalParameter, Position3D, Quaternion4D};
use orts::record::entity_path::EntityPath;
use orts::record::recording::{Recording, SimMetadata};
use orts::record::timeline::TimePoint;

use ascent::Ascent;
use coast::Coasts;
use flight::{
    Profile, Thrust, Track, apsides, coast, coast_along, fire, output_interval, pericynthion,
    solve, time_above_longitude,
};
use frames::{Craft, angle_difference, moon_position, utc};
use nasa::{Checkpoint, Pericynthion};
use sps::Firing;

/// One number of the simulation against the published one.
#[derive(Debug, Clone)]
struct Check {
    event: &'static str,
    quantity: &'static str,
    simulated: f64,
    published: f64,
    unit: &'static str,
    /// Largest difference that passes. `None` where the published number is
    /// doubtful.
    tolerance: Option<f64>,
}

impl Check {
    fn difference(&self) -> f64 {
        match self.unit {
            "deg" => angle_difference(self.simulated, self.published),
            _ => self.simulated - self.published,
        }
    }

    fn passes(&self) -> bool {
        self.tolerance
            .is_none_or(|tolerance| self.difference().abs() <= tolerance)
    }
}

/// Whether a burn was solved for to lead to a published state.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Aim {
    No,
    /// Besides another target that counts for more, so a distance is left.
    Loose,
    /// At the orbit, but not at a place in it.
    Orbit,
    Yes,
}

/// How far the craft is from a published state.
#[derive(Debug, Clone)]
struct Miss {
    event: &'static str,
    aim: Aim,
    /// How long before the published time the craft was there [s].
    early: f64,
    /// [km]
    position: f64,
    /// [km/s]. `None` where the published heading is missing or doubtful.
    velocity: Option<f64>,
}

/// One of the numbers of a row.
type Column = fn(&Checkpoint) -> f64;

/// How far latitude [deg], longitude [deg], altitude [km], speed [m/s],
/// flight-path angle [deg] and heading [deg] may be from the published ones.
type Tolerances = [Option<f64>; 6];

/// The differences allowed are mostly about twice those found, so that the
/// comparison fails when a change makes the flight worse. The comments say where
/// the differences come from. Another integration tolerance (1e-10 to 1e-12) or
/// distance at which the centre changes (40,000 to 100,000 km) moves none of the
/// numbers by more than a sixth of what is allowed.
mod allowed {
    use super::Tolerances;

    const fn up_to(at: [f64; 3], velocity: [f64; 3]) -> Tolerances {
        [
            Some(at[0]),
            Some(at[1]),
            Some(at[2]),
            Some(velocity[0]),
            Some(velocity[1]),
            Some(velocity[2]),
        ]
    }

    /// Latitude, longitude and altitude where a burn was solved for to lead
    /// there: about what the published ones are rounded to.
    const SOLVED: [f64; 3] = [0.01, 0.01, 0.4];

    /// The rows of `nasa::ascent` after the lift-off. Nothing is solved for in
    /// the first three. In the last one the third stage still burns, as it takes
    /// 3.3 s longer, which makes up for what the second stage lacks in speed.
    pub const ASCENT: [Tolerances; 6] = [
        up_to([0.003, 0.005, 0.4], [13.0, 1.0, 0.8]),
        up_to([0.01, 0.02, 1.5], [11.0, 1.3, 0.13]),
        up_to([0.012, 0.025, 2.7], [10.0, 1.4, 0.13]),
        up_to([0.02, 0.1, 6.0], [6.0, 0.6, 0.08]),
        up_to([0.015, 0.1, 2.0], [28.0, 0.35, 0.07]),
        up_to([0.005, 0.05, 0.2], [43.0, 0.01, 0.03]),
    ];
    /// The orbit is solved for, but not the place in it.
    pub const ORBIT_INSERTION: Tolerances = up_to([0.005, 0.05, 0.01], [0.01, 0.001, 0.03]);

    /// The launch vehicle's tracking gives these two, and the spacecraft's the
    /// state they are fitted to. They disagree by this much.
    pub const TLI_IGNITION: Tolerances = up_to([0.15, 0.3, 11.0], [8.0, 0.05, 0.05]);
    pub const TLI: Tolerances = up_to([0.02, 0.05, 6.0], [5.0, 0.02, 0.01]);
    /// 22 hours after the fit and the separation burn.
    pub const MCC2_IGNITION: Tolerances = up_to([0.02, 0.02, 15.0], [0.5, 0.01, 0.01]);
    pub const LOI1_IGNITION: Tolerances = up_to(SOLVED, [2.5, 0.02, 0.03]);
    /// The published speed and altitude belong to an orbit 3.2 km lower
    /// than the published apsides do. The speed here is in between.
    pub const LOI1_CUTOFF: Tolerances = up_to([0.05, 0.05, 1.5], [2.5, 0.2, 0.05]);
    pub const LOI2_IGNITION: Tolerances = up_to([0.1, 3.0, 6.0], [2.5, 0.05, 0.25]);
    /// After 28 revolutions in an orbit 3.6 km lower.
    ///
    /// The published heading is not compared. It is within 0.2° of that at
    /// cut-off, which the coast to MCC-5 confirms, while the burn data ask for
    /// 208 m/s sideways, which turns the velocity by 4.5°.
    pub const TEI_IGNITION: Tolerances = [
        Some(1.0),
        Some(0.01),
        Some(15.0),
        Some(11.0),
        Some(0.6),
        None,
    ];
    /// The path is so shallow that the angle changes by 0.05° in a second, which
    /// is what the published time is rounded to. No heading was published.
    pub const ENTRY_WITHOUT_MCC5: Tolerances = up_to(SOLVED, [1.2, 0.05, f64::NAN]);
    /// Includes what the rounding of its own latitude and longitude allows: 56
    /// km per 0.01°.
    pub const MCC5_IGNITION: Tolerances = up_to([0.03, 0.1, 460.0], [4.5, 0.05, 0.07]);
    pub const MODULE_SEPARATION: Tolerances = up_to([0.07, 0.4, 3.0], [0.6, 0.02, 0.05]);
    pub const ENTRY_INTERFACE: Tolerances = up_to(SOLVED, [0.6, 0.02, 0.08]);

    /// How far a burn of the service propulsion engine may be from the flight's
    /// [deg].
    pub struct Engine {
        /// Roll, pitch and yaw at ignition. They were read up in whole degrees.
        pub attitude: [f64; 3],
        /// Between the two velocity changes.
        pub thrust: f64,
    }
    pub const SEPARATION: Engine = Engine {
        attitude: [f64::NAN; 3],
        thrust: 1.8,
    };
    pub const MCC2: Engine = Engine {
        attitude: [f64::NAN; 3],
        thrust: 6.4,
    };
    pub const LOI1: Engine = Engine {
        attitude: [0.6; 3],
        thrust: 0.2,
    };
    /// The burn is asked for along the local horizontal, and the craft is 1.8°
    /// further round the Moon than it was.
    pub const LOI2: Engine = Engine {
        attitude: [0.6, 2.4, 0.6],
        thrust: 3.4,
    };
    /// Solved for, as MCC-2 is: the direction makes up for where the craft is.
    pub const TEI: Engine = Engine {
        attitude: [2.2, 1.6, 4.6],
        thrust: 4.0,
    };
    /// Pitch and yaw of the engine. The thrust may be 0.5° off the engine's axis,
    /// and the centre of mass 2 in to the side of where it was taken to be, which
    /// makes 0.6°, and 1° without the lunar module (DB section 4.4.5).
    pub const GIMBAL: f64 = 0.6;
}

/// The flight, and how it compares.
#[derive(Default)]
struct Mission {
    track: Track,
    checks: Vec<Check>,
    misses: Vec<Miss>,
    coasts: Coasts,
    /// The LOI-1 burn.
    insertion: Option<Firing>,
}

impl Mission {
    fn coast(&mut self, from: &Craft, until: f64) -> Craft {
        coast_along(from, until, Some(&mut self.track))
    }

    /// Where the craft is at `get`, which the track may have passed or not.
    fn at(&self, craft: &Craft, get: f64) -> Craft {
        let before = self.track.iter().rev().find(|past| past.get <= get);
        let then = coast(before.unwrap_or(craft), get);
        assert!((then.get - get).abs() < 1e-3, "no state at {get} s");
        then
    }

    /// The state that the track has at `get`.
    fn passed(&self, get: f64) -> Craft {
        let then = self.track.iter().find(|past| past.get == get);
        then.expect("the climb stops at each row of NASA's table")
            .clone()
    }

    fn check(
        &mut self,
        event: &'static str,
        quantity: &'static str,
        [simulated, published]: [f64; 2],
        unit: &'static str,
        tolerance: Option<f64>,
    ) {
        self.checks.push(Check {
            event,
            quantity,
            simulated,
            published,
            unit,
            tolerance,
        });
    }

    /// Measure how far the craft is from a row of NASA's table.
    fn measure(&mut self, craft: &Craft, published: &Checkpoint, aim: Aim, heading: bool) {
        let craft = craft.relative_to(published.body);
        // TEI ignites at another time, when the Moon has turned.
        let expected = Craft::at(&Checkpoint {
            get: craft.get,
            ..*published
        });
        let velocity = (craft.state.velocity() - expected.state.velocity()).norm();
        self.misses.push(Miss {
            event: published.name,
            aim,
            early: published.get - craft.get,
            position: (craft.state.position() - expected.state.position()).norm(),
            velocity: (heading && !published.heading.is_nan()).then_some(velocity),
        });
    }

    /// Compare the craft with a row of NASA's table.
    fn compare(&mut self, craft: &Craft, published: &Checkpoint, tolerances: Tolerances) {
        self.compare_aimed(craft, published, tolerances, Aim::No);
    }

    /// Compare the craft with a row whose position a burn aimed at.
    fn compare_aimed(
        &mut self,
        craft: &Craft,
        published: &Checkpoint,
        tolerances: Tolerances,
        aim: Aim,
    ) {
        self.measure(craft, published, aim, tolerances[5].is_some());
        let seen = craft.relative_to(published.body).observe();
        let rows: [(_, _, Column); 6] = [
            ("latitude", "deg", |p| p.latitude),
            ("longitude", "deg", |p| p.longitude),
            ("altitude", "km", |p| p.altitude),
            ("speed", "m/s", |p| p.speed * 1e3),
            ("flight-path angle", "deg", |p| p.flight_path_angle),
            ("heading", "deg", |p| p.heading),
        ];
        for ((quantity, unit, of), tolerance) in rows.into_iter().zip(tolerances) {
            let pair = [of(&seen), of(published)];
            if !pair[1].is_nan() {
                self.check(published.name, quantity, pair, unit, tolerance);
            }
        }
    }

    /// Compare the closest approach to the Moon that the craft is heading for.
    fn compare_pericynthion(
        &mut self,
        event: &'static str,
        craft: &Craft,
        published: &Pericynthion,
        [altitude, time]: [f64; 2],
    ) {
        let closest = pericynthion(craft, nasa::LOI2_IGNITION.get);
        let pair = [closest.observe().altitude, published.altitude];
        self.check(event, "pericynthion altitude", pair, "km", Some(altitude));
        let pair = [closest.get, published.get];
        self.check(event, "pericynthion time", pair, "s", Some(time));
    }

    /// Compare a burn that was solved for with the one that was flown, and with
    /// the one that the crew was asked for.
    fn compare_burn(
        &mut self,
        event: &'static str,
        burn: &nasa::Manoeuvre,
        at: &Craft,
        delta_v: nalgebra::Vector3<f64>,
        size: f64,
        components: [f64; 3],
    ) {
        let pair = [delta_v.norm(), burn.delta_v].map(|speed| speed * 1e3);
        self.check(event, "velocity change", pair, "m/s", Some(size));
        let asked = burn.burn_data(at, delta_v);
        for (i, quantity) in ["... forward", "... sideways", "... down"]
            .into_iter()
            .enumerate()
        {
            let pair = [asked[i], burn.pad[i]].map(|speed| speed * 1e3);
            self.check(event, quantity, pair, "m/s", Some(components[i]));
        }
    }

    /// Fire the service propulsion engine, and compare what it did with what the
    /// flight's did.
    fn fire_sps(
        &mut self,
        event: &'static str,
        burn: &nasa::Manoeuvre,
        from: &Craft,
        delta_v: nalgebra::Vector3<f64>,
        allowed: allowed::Engine,
    ) -> Firing {
        let published = burn.sps.expect("the engine fires this burn");
        let firing = burn
            .fire_sps(from, delta_v, Some(&mut self.track))
            .expect("the engine fires this burn");

        if let Some(nasa::PlatformAngles { platform, angles }) = published.attitude {
            let orbit = coast(&Craft::at(&nasa::LOI2_IGNITION), platform);
            let platform = frames::platform(&orbit);
            let simulated = frames::platform_angles(&firing.attitude, &platform);
            let quantities = ["roll at ignition", "pitch at ignition", "yaw at ignition"];
            for (i, quantity) in quantities.into_iter().enumerate() {
                let pair = [simulated[i].rem_euclid(360.0), angles[i]];
                self.check(event, quantity, pair, "deg", Some(allowed.attitude[i]));
            }
        }

        let flown = nalgebra::Vector3::from(published.delta_v);
        let off = frames::axes_of_1970(&firing.delta_v).angle(&flown);
        let pair = [off.to_degrees(), 0.0];
        self.check(
            event,
            "thrust off the flight's",
            pair,
            "deg",
            Some(allowed.thrust),
        );

        let quantities = [
            ("engine pitch, ignition", "engine yaw, ignition"),
            ("engine pitch, settled", "engine yaw, settled"),
            ("engine pitch, cut-off", "engine yaw, cut-off"),
        ];
        let nasa::Gimbal {
            initial,
            steady,
            cutoff,
        } = published.gimbal;
        let times = [0.0, sps::SETTLED, f64::INFINITY];
        for (((pitch, yaw), flown), time) in quantities
            .into_iter()
            .zip([Some(initial), steady, Some(cutoff)])
            .zip(times)
        {
            let Some(flown) = flown else { continue };
            let simulated = firing.gimbal_at(time);
            for (i, quantity) in [pitch, yaw].into_iter().enumerate() {
                let pair = [simulated[i], flown[i]];
                self.check(event, quantity, pair, "deg", Some(allowed::GIMBAL));
            }
        }
        firing
    }

    fn compare_orbit(
        &mut self,
        event: &'static str,
        craft: &Craft,
        published: [f64; 2],
        allowed: f64,
    ) {
        let [apocynthion, pericynthion] = apsides(craft);
        let pair = [apocynthion, published[0]];
        self.check(event, "apocynthion", pair, "km", Some(allowed));
        let pair = [pericynthion, published[1]];
        self.check(event, "pericynthion", pair, "km", Some(allowed));
    }
}

/// The S-IVB's part: parking orbit with its tank venting, and TLI.
struct Injection {
    /// Acceleration by the vent [km/s²].
    vent: f64,
    burn: Thrust,
    delta_v: f64,
}

impl Injection {
    fn from_unknowns(x: &DVector<f64>) -> Self {
        let [ignition_mass, cutoff_mass] = nasa::s_ivb::MASS;
        Self {
            vent: x[5],
            burn: Thrust::Steered {
                profile: Profile {
                    duration: nasa::s_ivb::DURATION,
                    delta_v: x[4],
                    mass_ratio: ignition_mass / cutoff_mass,
                },
                pitch: [x[0], x[1]],
                yaw: [x[2], x[3]],
            },
            delta_v: x[4],
        }
    }

    fn park(&self, inserted: &Craft, mut track: Option<&mut Track>) -> Craft {
        let [on, off] = nasa::s_ivb::VENTING;
        let vent = Thrust::Vent {
            acceleration: self.vent,
        };
        let craft = coast_along(inserted, on, track.as_deref_mut());
        let craft = fire(&craft, vent, off - on, track.as_deref_mut());
        coast_along(&craft, nasa::TLI_IGNITION.get, track)
    }

    fn inject(&self, ignition: &Craft, track: Option<&mut Track>) -> Craft {
        fire(ignition, self.burn.clone(), nasa::s_ivb::DURATION, track)
    }

    /// Six unknowns for the six components of the state ahead of the separation
    /// burn: two angles and their rates, the velocity change, and the push of
    /// the vent, whose size was not published.
    ///
    /// The state right after TLI would be the nearer target. But it comes from
    /// the launch vehicle's tracking, and is 0.3 m/s slower than the states that
    /// the spacecraft's tracking gives from then on (MR section 7).
    fn solve(inserted: &Craft) -> Self {
        let target = Craft::at(&nasa::SEPARATION_IGNITION);
        let miss = |x: &DVector<f64>| {
            let injection = Self::from_unknowns(x);
            let craft = coast(
                &injection.inject(&injection.park(inserted, None), None),
                target.get,
            );
            let position = craft.state.position() - target.state.position();
            // 0.1 m/s weighs as much as 1 km.
            let velocity = (craft.state.velocity() - target.state.velocity()) * 1e4;
            DVector::from_iterator(6, position.iter().chain(velocity.iter()).copied())
        };
        // Start close by, which saves most of the iterations.
        let delta_v = nasa::s_ivb::DELTA_V;
        let guess = DVector::from_vec(vec![-0.15, 1e-3, -0.03, 5e-4, delta_v, 1e-6]);
        let steps = [1e-4, 1e-6, 1e-4, 1e-6, 1e-4, 1e-8];
        Self::from_unknowns(&solve(miss, guess, &steps, 1e-2))
    }
}

/// Fly the mission.
fn fly() -> Mission {
    let mut mission = Mission::default();

    // From the pad to orbit.
    let ascent = Ascent::solve();
    let craft = ascent.climb(Some(&mut mission.track));
    for (point, tolerances) in nasa::ascent()[1..].iter().zip(allowed::ASCENT) {
        let then = mission.passed(point.get);
        mission.compare(&then, point, tolerances);
    }
    let pair = [ascent.cutoff, nasa::saturn_v::S_IVB_CUTOFF];
    mission.check("third stage cut-off", "time", pair, "s", Some(7.0));
    let ahead = ascent::orbit_miss(&craft, &Craft::at(&nasa::ORBIT_INSERTION)).1;
    mission.check(
        "Earth orbit insertion",
        "place in the orbit",
        [ahead, 0.0],
        "km",
        Some(4.0),
    );
    mission.compare_aimed(
        &craft,
        &nasa::ORBIT_INSERTION,
        allowed::ORBIT_INSERTION,
        Aim::Orbit,
    );

    // Earth orbit and translunar injection.
    let injection = Injection::solve(&craft);
    let craft = injection.park(&craft, Some(&mut mission.track));
    mission.compare(&craft, &nasa::TLI_IGNITION, allowed::TLI_IGNITION);
    let craft = injection.inject(&craft, Some(&mut mission.track));
    let pair = [injection.delta_v, nasa::s_ivb::DELTA_V].map(|speed| speed * 1e3);
    mission.check("TLI", "velocity change", pair, "m/s", Some(4.0));
    let craft = mission.coast(&craft, nasa::TLI.get);
    mission.compare(&craft, &nasa::TLI, allowed::TLI);

    // Separation from the S-IVB, which puts the spacecraft on a path closer to
    // the Moon than that of the stage.
    let craft = mission.coast(&craft, nasa::SEPARATION_IGNITION.get);
    mission.measure(&craft, &nasa::SEPARATION_IGNITION, Aim::Yes, true);
    let burn = nasa::SEPARATION;
    let delta_v = burn.as_read_to_the_crew(&craft);
    let craft = mission
        .fire_sps("separation", &burn, &craft, delta_v, allowed::SEPARATION)
        .craft;
    mission.compare_pericynthion(
        "separation",
        &craft,
        &nasa::PERICYNTHION_AFTER_SEPARATION,
        // 0.3 m/s in the speed after TLI are some 190 km here.
        [90.0, 120.0],
    );

    // Midcourse correction 2, to the position at LOI-1.
    let craft = mission.coast(&craft, nasa::MCC2_IGNITION.get);
    mission.compare(&craft, &nasa::MCC2_IGNITION, allowed::MCC2_IGNITION);
    let burn = nasa::MCC2;
    let target = Craft::at(&nasa::LOI1_IGNITION);
    let delta_v = burn.aim(&craft, &[(target, 1.0)]);
    mission.compare_burn("MCC-2", &burn, &craft, delta_v, 0.1, [0.5; 3]);
    let craft = mission
        .fire_sps("MCC-2", &burn, &craft, delta_v, allowed::MCC2)
        .craft;
    mission.compare_pericynthion("MCC-2", &craft, &nasa::PERICYNTHION_AFTER_MCC2, [4.0, 12.0]);
    let [_, docked] = burn.sps.expect("it fires MCC-2").mass_properties;
    mission.coasts.roll_overnight(&craft, &docked);

    // Lunar orbit insertion, in two burns.
    let craft = mission.coast(&craft, nasa::LOI1_IGNITION.get);
    mission.compare_aimed(
        &craft,
        &nasa::LOI1_IGNITION,
        allowed::LOI1_IGNITION,
        Aim::Yes,
    );
    let burn = nasa::LOI1;
    let delta_v = burn.as_read_to_the_crew(&craft);
    let firing = mission.fire_sps("LOI-1", &burn, &craft, delta_v, allowed::LOI1);
    let craft = firing.craft.clone();
    mission.insertion = Some(firing);
    mission.compare(&craft, &nasa::LOI1_CUTOFF, allowed::LOI1_CUTOFF);
    mission.compare_orbit("LOI-1", &craft, nasa::ORBIT_AFTER_LOI1, 3.0);

    let craft = mission.coast(&craft, nasa::LOI2_IGNITION.get);
    mission.compare(&craft, &nasa::LOI2_IGNITION, allowed::LOI2_IGNITION);
    let burn = nasa::LOI2;
    let delta_v = burn.as_read_to_the_crew(&craft);
    let craft = mission
        .fire_sps("LOI-2", &burn, &craft, delta_v, allowed::LOI2)
        .craft;
    mission.compare_orbit("LOI-2", &craft, nasa::ORBIT_AFTER_LOI2, 7.5);
    let [_, docked] = burn.sps.expect("it fires LOI-2").mass_properties;
    mission.coasts.orbit_moon(&craft, &docked);

    // Trans-Earth injection, to where NASA says it would have led by itself.
    let published = nasa::TEI_IGNITION;
    let ignition = time_above_longitude(&craft, published.longitude, published.get);
    let craft = mission.coast(&craft, ignition);
    let pair = [ignition, published.get];
    mission.check("TEI", "ignition time", pair, "s", Some(600.0));
    mission.compare(&craft, &published, allowed::TEI_IGNITION);
    let burn = nasa::TEI;
    let entry = Craft::at(&nasa::ENTRY_WITHOUT_MCC5);
    // That point is almost opposite the Moon, so it leaves the orbit plane open.
    // The position at MCC-5 settles it. 0.01° are 56 km there.
    let midcourse = Craft::at(&nasa::MCC5_IGNITION);
    let delta_v = burn.aim(&craft, &[(midcourse, 30.0), (entry.clone(), 1.0)]);
    mission.compare_burn("TEI", &burn, &craft, delta_v, 5.0, [9.0, 60.0, 25.0]);
    let craft = mission
        .fire_sps("TEI", &burn, &craft, delta_v, allowed::TEI)
        .craft;
    // The comparison above is of the places where the two ignited. This one is
    // at the same time, like all the others.
    let then = mission.at(&craft, published.get);
    mission.measure(&then, &published, Aim::No, false);
    mission.compare_aimed(
        &coast(&craft, entry.get),
        &nasa::ENTRY_WITHOUT_MCC5,
        allowed::ENTRY_WITHOUT_MCC5,
        Aim::Yes,
    );

    // Midcourse correction 5, to the position of the actual entry.
    let craft = mission.coast(&craft, nasa::MCC5_IGNITION.get);
    mission.compare_aimed(
        &craft,
        &nasa::MCC5_IGNITION,
        allowed::MCC5_IGNITION,
        Aim::Loose,
    );
    let burn = nasa::MCC5;
    let target = Craft::at(&nasa::ENTRY_INTERFACE);
    let delta_v = burn.aim(&craft, &[(target, 1.0)]);
    mission.compare_burn("MCC-5", &burn, &craft, delta_v, 0.08, [0.08; 3]);
    let craft = burn.fire(&craft, delta_v, Some(&mut mission.track));

    // Return to Earth.
    let craft = mission.coast(&craft, nasa::MODULE_SEPARATION.get);
    mission.compare(&craft, &nasa::MODULE_SEPARATION, allowed::MODULE_SEPARATION);
    let craft = mission.coast(&craft, nasa::ENTRY_INTERFACE.get);
    mission.compare_aimed(
        &craft,
        &nasa::ENTRY_INTERFACE,
        allowed::ENTRY_INTERFACE,
        Aim::Yes,
    );
    mission
}

/// How close the flight came to each published state.
fn report_misses(misses: &[Miss]) {
    println!("Distance from the states that NASA published");
    println!("{:<30} {:>12} {:>14}", "event", "position", "velocity");
    for miss in misses {
        let velocity = match miss.velocity {
            Some(velocity) => format!("{:.2} m/s", velocity * 1e3),
            None => "-".to_string(),
        };
        let note = match miss.aim {
            Aim::Yes => "  aimed at".to_string(),
            Aim::Loose => "  aimed at loosely".to_string(),
            Aim::Orbit => "  aimed at the orbit".to_string(),
            Aim::No if miss.early.abs() > 1.0 => {
                format!("  place for place, {:.0} s early", miss.early)
            }
            Aim::No => String::new(),
        };
        println!(
            "{:<30} {:>9.1} km {velocity:>14}{note}",
            miss.event, miss.position
        );
    }
    println!();
}

fn report(checks: &[Check]) {
    println!(
        "{:<30} {:<22} {:>12} {:>12} {:>10}  {:<5} allowed",
        "event", "quantity", "simulated", "NASA", "difference", "unit"
    );
    let mut event = "";
    for check in checks {
        let name = if check.event == event {
            ""
        } else {
            check.event
        };
        event = check.event;
        let allowed = match check.tolerance {
            Some(tolerance) => format!("±{tolerance}"),
            None => "-".to_string(),
        };
        println!(
            "{name:<30} {:<22} {:>12.3} {:>12.3} {:>+10.3}  {:<5} {allowed}{}",
            check.quantity,
            check.simulated,
            check.published,
            check.difference(),
            check.unit,
            if check.passes() { "" } else { "  <-- off" },
        );
    }
}

/// What the attitude did between the burns.
fn report_coasts(coasts: &Coasts) {
    let [median, most] = coasts.roll;
    let [half, all] = coasts.between_pulses;
    let [shortest, longest] = nasa::BETWEEN_PULSES;
    println!();
    println!("Attitude between the burns");
    println!(
        "slow roll overnight: the nose strays {median:.1} deg, {most:.1} deg at most, and less \
         than {} deg in {} of {} tries (the ground saw less than {0} deg)",
        nasa::NIGHT_ROLL_WITHIN,
        coasts.rolls_within,
        coast::ROLLS,
    );
    println!(
        "docked in lunar orbit, held against the stars: while 35 to 55 deg from straight \
         down or up, a pulse every {half:.0} to {all:.0} s on average \
         (the report infers {shortest} to {longest} s)"
    );
    println!(
        "docked in lunar orbit, let go with the lunar module down: it swings up to \
         {:.0} deg and back",
        coasts.swing
    );
    let [pitch, yaw] = coasts.rest.antenna;
    let (_, [planned_pitch, planned_yaw]) = nasa::REST_ANTENNA;
    println!(
        "the rest period: the antenna finds Earth at pitch {pitch:.1} and yaw {yaw:.1} deg \
         (the flight plan has {planned_pitch} and {planned_yaw} deg)"
    );
    let off = coasts.rest.off.into_iter().fold(0.0, f64::max);
    let [begin, end] = nasa::REST;
    println!(
        "the rest period: {off:.1} deg off at most about any axis, with a pulse every {:.0} s \
         on average (the autopilot was to allow {} deg)",
        (end - begin) / coasts.rest.pulses as f64,
        nasa::REST_DEADBAND
    );
}

/// The states to record: about one per [`output_interval`], and the last one.
fn thinned(track: &Track) -> Vec<&Craft> {
    let mut kept: Vec<&Craft> = Vec::new();
    for craft in track {
        if kept
            .last()
            .is_none_or(|last| craft.get - last.get >= output_interval(last.get) / 2.0)
        {
            kept.push(craft);
        }
    }
    if let (Some(kept), Some(last)) = (kept.last_mut(), track.last()) {
        *kept = last;
    }
    kept
}

/// A recording in Earth-centred coordinates, over ground elapsed time.
fn recording() -> Recording {
    let mut rec = Recording::new();
    let earth = EntityPath::celestial_body("earth");
    rec.log_static(&earth, &GravitationalParameter(MU_EARTH));
    rec.log_static(&earth, &BodyRadius(R_EARTH));
    let moon = EntityPath::celestial_body("moon");
    rec.log_static(&moon, &GravitationalParameter(MU_MOON));
    rec.log_static(&moon, &BodyRadius(KnownBody::Moon.properties().radius));
    rec.metadata = SimMetadata {
        epoch_jd: Some(utc(0.0).jd()),
        mu: Some(MU_EARTH),
        body_radius: Some(R_EARTH),
        body_name: Some("earth".to_string()),
        frame: Some("gcrs".to_string()),
        ..Default::default()
    };
    rec
}

/// Add where the spacecraft is, under `name`. Gives what to add more to.
fn log(rec: &mut Recording, name: &str, craft: &Craft) -> (EntityPath, TimePoint) {
    let spacecraft = EntityPath::parse(&format!("/world/sat/{name}"));
    let time = TimePoint::new().with_sim_time(craft.get);
    let state = craft.relative_to(KnownBody::Earth).state;
    let state = RecordOrbitalState::new(*state.position(), *state.velocity());
    rec.log_orbital_state(&spacecraft, &time, &state);
    (spacecraft, time)
}

/// The whole flight.
fn record(track: &Track) -> Recording {
    let mut rec = recording();
    let moon = EntityPath::celestial_body("moon");
    for craft in thinned(track) {
        let (_, time) = log(&mut rec, "apollo11", craft);
        rec.log_temporal(&moon, &time, &Position3D(moon_position(craft.get)));
    }
    rec
}

/// Where the attitude was simulated, as a spacecraft each: the LOI-1 burn, the
/// roll in the second night as in [`Coasts::roll`], and the rest in lunar orbit.
fn record_attitudes(mission: &Mission) -> Recording {
    let mut rec = recording();
    let insertion = mission.insertion.as_ref().expect("LOI-1 was fired");
    let [median, most] = &mission.coasts.roll_motion;
    let moon = EntityPath::celestial_body("moon");
    for (name, motion) in [
        ("loi1", &insertion.motion),
        ("roll_median", median),
        ("roll_most", most),
        ("rest", &mission.coasts.rest.motion),
    ] {
        for (craft, attitude) in motion {
            let (spacecraft, time) = log(&mut rec, name, craft);
            let [x, y, z, w] = attitude.coords.into();
            let attitude = Quaternion4D(nalgebra::Vector4::new(w, x, y, z));
            rec.log_temporal(&spacecraft, &time, &attitude);
            if craft.body == KnownBody::Moon {
                rec.log_temporal(&moon, &time, &Position3D(moon_position(craft.get)));
            }
        }
    }
    rec
}

fn main() {
    println!("Apollo 11, from the launch pad to the entry interface");
    println!();
    let mission = fly();
    report_misses(&mission.misses);
    report(&mission.checks);
    report_coasts(&mission.coasts);
    let recordings = [
        (record(&mission.track), "apollo11.rrd"),
        (record_attitudes(&mission), "apollo11_attitude.rrd"),
    ];
    assert!(
        mission.checks.iter().all(Check::passes),
        "the flight is further from the published one than allowed"
    );

    // The comparison above is the point of this example; the .rrd dump is for
    // looking at the trajectory, so it is gated rather than making the example
    // require the `rerun` feature.
    #[cfg(feature = "rerun")]
    for (recording, name) in &recordings {
        let path = format!("orts/examples/apollo11/{name}");
        orts::record::rerun_export::save_as_rrd(recording, "orts-apollo11", &path).unwrap();
        println!();
        println!("Saved to {path} (open with: rerun {path})");
    }
    #[cfg(not(feature = "rerun"))]
    drop(recordings);
}
