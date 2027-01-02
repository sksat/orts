use arika::earth::{MU as MU_EARTH, R as R_EARTH};
use arika::frame::Gcrs;
use nalgebra::Vector3;
use orts::orbital::OrbitalState;
use orts::orbital::kepler::KeplerianElements;

use super::*;
use crate::flight::gravity;

#[test]
fn the_flight_agrees_with_nasa() {
    let mission = fly();
    report(&mission.checks);
    let off: Vec<_> = mission.checks.iter().filter(|c| !c.passes()).collect();
    assert!(off.is_empty(), "{off:#?}");

    report_coasts(&mission.coasts);
    // The autopilot adds up the angles of the gimbals, which makes up to 1° of a
    // difference where the spacecraft is 10° off about more than one axis.
    for off in mission.coasts.rest.off {
        assert!(
            (nasa::REST_DEADBAND - 1.0..nasa::REST_DEADBAND + 1.0).contains(&off),
            "{off}°"
        );
    }
    let Coasts {
        roll: [median, most],
        rolls_within,
        between_pulses: [half, all],
        swing,
        rest,
        ..
    } = mission.coasts;
    // Which way it turned before is not known, and a few of them are beyond: of 257,
    // a tenth, up to 15.4°.
    assert!(median < 0.7 * nasa::NIGHT_ROLL_WITHIN && most < 1.6 * nasa::NIGHT_ROLL_WITHIN);
    assert!(10 * rolls_within >= 8 * coast::ROLLS);
    let [_, reported] = nasa::BETWEEN_PULSES;
    assert!(half < reported && reported < all);
    assert!(swing < 45.0);
    // The flight plan has whole degrees, for the orbit it expected.
    for (angle, planned) in rest.antenna.into_iter().zip(nasa::REST_ANTENNA.1) {
        assert!((angle - planned).abs() < 1.5, "{:?}°", rest.antenna);
    }

    // The track is what the recording shows: one flight, without gaps or jumps.
    let track = &mission.track;
    assert_eq!(track[0].get, nasa::ascent()[0].get);
    assert_eq!(track.last().unwrap().get, nasa::ENTRY_INTERFACE.get);
    for pair in track.windows(2) {
        let [before, after] = [&pair[0], &pair[1]].map(|c| c.relative_to(KnownBody::Earth));
        let elapsed = after.get - before.get;
        assert!(
            (0.0..=output_interval(before.get) + 1e-6).contains(&elapsed),
            "{elapsed} s from {} on",
            before.get
        );
        let mean_velocity = (before.state.velocity() + after.state.velocity()) / 2.0;
        let jump = after.state.position() - before.state.position() - mean_velocity * elapsed;
        assert!(jump.norm() < 2.0, "{jump:?} at {}", after.get);
    }
    let recorded = thinned(track);
    assert_eq!(recorded.last().unwrap().get, nasa::ENTRY_INTERFACE.get);
    assert!(recorded.windows(2).all(|pair| {
        let elapsed = pair[1].get - pair[0].get;
        elapsed > 0.0 && elapsed < 2.0 * output_interval(pair[0].get)
    }));
}

#[test]
fn entry_without_mcc5_is_on_the_way_down() {
    // Both a grazing descent and the climb after it pass the entry altitude.
    assert!(nasa::ENTRY_WITHOUT_MCC5.flight_path_angle < 0.0);
    let tolerance = allowed::ENTRY_WITHOUT_MCC5[4].unwrap();
    assert!(nasa::ENTRY_WITHOUT_MCC5.flight_path_angle + tolerance < 0.0);
}

fn after_tli() -> OrbitalState<Gcrs> {
    Craft::at(&nasa::TLI).state
}

/// Seconds after [`nasa::TLI`], on the way to the Moon.
fn coast_from_tli(seconds: f64) -> OrbitalState<Gcrs> {
    let craft = Craft::at(&nasa::TLI);
    coast(&craft, craft.get + seconds)
        .relative_to(KnownBody::Earth)
        .state
}

fn specific_energy(state: &OrbitalState<Gcrs>, mu: f64) -> f64 {
    state.velocity().norm_squared() / 2.0 - mu / state.position().norm()
}

#[test]
fn keplerian_roundtrip_preserves_state() {
    let state = after_tli();
    let elements =
        KeplerianElements::from_state_vector(state.position(), state.velocity(), MU_EARTH);
    let (position, velocity) = elements.to_state_vector(MU_EARTH);
    assert!((position - state.position()).norm() < 1e-6);
    assert!((velocity - state.velocity()).norm() < 1e-9);
}

// The way to the Moon

#[test]
fn translunar_energy_conservation() {
    // Only the Sun, the Moon and Earth's oblateness change it. At 55 hours the
    // spacecraft is still outside the Moon's sphere of influence.
    let initial = specific_energy(&after_tli(), MU_EARTH);
    let last = specific_energy(&coast_from_tli(55.0 * 3600.0), MU_EARTH);
    let relative_change = ((last - initial) / initial).abs();
    assert!(relative_change < 0.5, "{relative_change}");
}

#[test]
fn translunar_trajectory_leaves_leo() {
    let altitude = coast_from_tli(3600.0).position().norm() - R_EARTH;
    assert!(altitude > 1000.0, "{altitude:.0} km after an hour");
}

#[test]
fn translunar_trajectory_leaves_geo() {
    let distance = coast_from_tli(6.0 * 3600.0).position().norm();
    assert!(distance > 42_164.0, "{distance:.0} km after six hours");
}

#[test]
fn translunar_outbound_velocity_decreases() {
    let initial = after_tli().velocity().norm();
    let later = coast_from_tli(12.0 * 3600.0).velocity().norm();
    assert!(later < initial, "{later:.3} km/s from {initial:.3} km/s");
}

// The forces

#[test]
fn translunar_system_has_third_body_models() {
    let system = gravity(KnownBody::Earth, nasa::TLI.get);
    let names = system.model_names();
    assert!(names.contains(&"third_body_sun"), "{names:?}");
    assert!(names.contains(&"third_body_moon"), "{names:?}");
}

#[test]
fn translunar_system_has_body_radius() {
    let system = gravity(KnownBody::Earth, nasa::TLI.get);
    assert_eq!(system.body_radius, Some(R_EARTH));
}

fn acceleration_after_tli(name: &str) -> f64 {
    gravity(KnownBody::Earth, nasa::TLI.get)
        .acceleration_breakdown(0.0, &after_tli())
        .into_iter()
        .find(|(n, _)| *n == name)
        .unwrap()
        .1
}

#[test]
fn tli_gravity_dominates_acceleration() {
    let earth = acceleration_after_tli("gravity");
    for other in ["third_body_sun", "third_body_moon"] {
        let acceleration = acceleration_after_tli(other);
        assert!(earth > acceleration * 1e4, "{other}: {acceleration:.3e}");
    }
}

#[test]
fn tli_gravity_magnitude() {
    let expected = MU_EARTH / after_tli().position().norm_squared();
    let error = (acceleration_after_tli("gravity") / expected - 1.0).abs();
    assert!(error < 0.01, "{error}");
}

// From the parking orbit to the Moon, by hand. The orbit had apsides of 186.0
// and 183.2 km (ABN "Earth Orbit Data").
const PARKING_ORBIT_RADIUS: f64 = R_EARTH + (186.0 + 183.2) / 2.0;

#[test]
fn parking_orbit_period() {
    let period =
        2.0 * std::f64::consts::PI * (PARKING_ORBIT_RADIUS.powi(3) / MU_EARTH).sqrt() / 60.0;
    assert!((period - 88.18).abs() < 0.5, "{period:.2} min");
}

/// A level impulse of 3.041 km/s from a circular parking orbit.
fn after_ideal_tli() -> OrbitalState<Gcrs> {
    let speed = (MU_EARTH / PARKING_ORBIT_RADIUS).sqrt();
    let parked = OrbitalState::new_in_frame(
        Vector3::new(PARKING_ORBIT_RADIUS, 0.0, 0.0),
        Vector3::new(0.0, speed, 0.0),
    );
    parked.apply_delta_v(Vector3::new(0.0, 3.041, 0.0))
}

#[test]
fn tli_delta_v_produces_correct_c3() {
    let c3 = specific_energy(&after_ideal_tli(), MU_EARTH) * 2.0;
    assert!(c3 < 0.0 && c3 > -5.0, "{c3:.3} km²/s²");
}

#[test]
fn tli_delta_v_creates_highly_eccentric_orbit() {
    let state = after_ideal_tli();
    let elements =
        KeplerianElements::from_state_vector(state.position(), state.velocity(), MU_EARTH);
    assert!(elements.eccentricity > 0.90, "{}", elements.eccentricity);
}

// The Moon during the flight

#[test]
fn moon_position_at_tli_epoch() {
    let distance = moon_position(nasa::TLI.get).norm();
    assert!((350_000.0..420_000.0).contains(&distance), "{distance}");
}

#[test]
fn moon_position_at_loi_epoch() {
    let distance = moon_position(nasa::LOI1_IGNITION.get).norm();
    assert!((350_000.0..420_000.0).contains(&distance), "{distance}");
}

#[test]
fn moon_moves_during_transit() {
    let moved = moon_position(nasa::LOI1_IGNITION.get) - moon_position(nasa::TLI.get);
    assert!(moved.norm() > 10_000.0, "{} km", moved.norm());
}
