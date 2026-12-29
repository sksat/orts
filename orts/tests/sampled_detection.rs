//! What a group sees inside an adaptive step.
//!
//! An 8th-order step in low orbit is minutes long, so a satellite can dip into
//! the atmosphere and come back out, or pass over a ground station, between the
//! two ends of one. The oracle is the two-body orbit in closed form, through
//! Kepler's equation.

use std::ops::ControlFlow;

use arika::earth::{Geodetic, MU, R};
use arika::epoch::{Epoch, Utc};
use arika::frame::{SimpleEci, Vec3};
use nalgebra::Vector3;
use orts::OrbitalState;
use orts::group::IntegratorConfig;
use orts::group::independent::IndependentGroup;
use orts::orbital::two_body::TwoBodySystem;
use orts::visibility::{ContactWindow, GroundStation, VisibilityMonitor};
use utsuroi::{IntegrationError, Tolerances};

const DAY: f64 = 86_400.0;
const INTERVAL: f64 = 10.0;

fn adaptive() -> [IntegratorConfig; 2] {
    let tolerances = Tolerances {
        atol: 1e-10,
        rtol: 1e-8,
    };
    let dt = 10.0;
    [
        IntegratorConfig::Dp45 {
            dt,
            tolerances: tolerances.clone(),
        },
        IntegratorConfig::Dop853 { dt, tolerances },
    ]
}

/// An orbit inclined about the x axis, at apoapsis on `-x` at `t = 0`.
struct Orbit {
    a: f64,
    e: f64,
    inclination: f64,
}

impl Orbit {
    fn mean_motion(&self) -> f64 {
        (MU / self.a.powi(3)).sqrt()
    }

    fn at(&self, t: f64) -> OrbitalState {
        let (a, e, n) = (self.a, self.e, self.mean_motion());
        let mean = core::f64::consts::PI + n * t;
        let mut ecc = mean;
        for _ in 0..20 {
            ecc -= (ecc - e * ecc.sin() - mean) / (1.0 - e * ecc.cos());
        }
        let b = a * (1.0 - e * e).sqrt();
        let rate = n / (1.0 - e * ecc.cos());
        let (x, y) = (a * (ecc.cos() - e), b * ecc.sin());
        let (vx, vy) = (-a * ecc.sin() * rate, b * ecc.cos() * rate);
        let (sin, cos) = self.inclination.sin_cos();
        OrbitalState::new(
            Vector3::new(x, y * cos, y * sin),
            Vector3::new(vx, vy * cos, vy * sin),
        )
    }

    /// When the first descent from apoapsis crosses radius `r`.
    fn first_descent_through(&self, r: f64) -> f64 {
        let ecc = core::f64::consts::TAU - ((1.0 - r / self.a) / self.e).acos();
        (ecc - self.e * ecc.sin() - core::f64::consts::PI) / self.mean_motion()
    }
}

/// Periapsis 97 km up: under 100 km for a minute or so each orbit.
fn dipping_orbit() -> Orbit {
    let e = 0.1;
    Orbit {
        a: (R + 97.0) / (1.0 - e),
        e,
        inclination: 0.9,
    }
}

fn group(integrator: IntegratorConfig, initial: OrbitalState) -> IndependentGroup<TwoBodySystem> {
    IndependentGroup::new(integrator).add_satellite("sat", initial, TwoBodySystem { mu: MU })
}

fn entry_check(_t: f64, state: &OrbitalState) -> ControlFlow<String> {
    if state.position().magnitude() < R + 100.0 {
        ControlFlow::Break("entry".to_string())
    } else {
        ControlFlow::Continue(())
    }
}

#[test]
fn an_entry_that_ends_inside_a_step_is_seen_at_the_first_sample_past_it() {
    let orbit = dipping_orbit();
    let crossing = orbit.first_descent_through(R + 100.0);
    let expected = (crossing / INTERVAL).ceil() * INTERVAL;
    for integrator in adaptive() {
        // One target a day away, and the same day cut into targets that are no
        // multiples of the interval.
        for targets in [vec![DAY], (1..=300).map(|n| f64::from(n) * 288.7).collect()] {
            let mut group = group(integrator.clone(), orbit.at(0.0))
                .with_sample_interval(INTERVAL)
                .with_event_checker(entry_check);
            let stopped = targets.iter().find_map(|&target| {
                let outcome = group.propagate_to(target).unwrap();
                outcome.terminations.into_iter().next()
            });
            let t = stopped.expect("the orbit dips below 100 km").t;
            // The samples are what bounds the delay; the end of a step or of a
            // target can only fall in between and come first.
            assert!(
                t >= crossing && t <= expected,
                "{integrator:?}: stopped at {t}, crossed at {crossing}"
            );
            let entry = group.satellites().next().unwrap();
            assert_eq!(entry.t, t);
            let off = (entry.state.position() - orbit.at(t).position()).magnitude();
            assert!(off < 1e-2, "{integrator:?}: {off} km from the orbit");
        }
    }
}

#[test]
fn contacts_do_not_depend_on_how_wide_the_steps_are() {
    let orbit = Orbit {
        a: R + 500.0,
        e: 1e-3,
        inclination: 0.9,
    };
    let epoch = Epoch::<Utc>::from_iso8601("2026-01-01T00:00:00Z").unwrap();
    let contacts = |feed: &mut dyn FnMut(&mut dyn FnMut(f64, &OrbitalState))| {
        let station = GroundStation {
            name: "gs".into(),
            geodetic: Geodetic {
                latitude: 35.0_f64.to_radians(),
                longitude: 139.0_f64.to_radians(),
                altitude: 0.0,
            },
            min_elevation: 5.0_f64.to_radians(),
        };
        let mut monitor = VisibilityMonitor::<SimpleEci>::new(epoch, (), vec![station]);
        feed(&mut |t, state| monitor.update(t, &Vec3::from_raw(*state.position())));
        let windows: Vec<ContactWindow> = monitor.finish().into_iter().map(|c| c.window).collect();
        windows
    };

    // The closed-form orbit, every second.
    let expected = contacts(&mut |sample| {
        for n in 0..=DAY as u32 {
            let t = f64::from(n);
            sample(t, &orbit.at(t));
        }
    });
    assert!(expected.len() >= 4, "{} contacts", expected.len());

    for integrator in adaptive() {
        let got = contacts(&mut |sample| {
            sample(0.0, &orbit.at(0.0));
            let _ = group(integrator.clone(), orbit.at(0.0))
                .with_sample_interval(INTERVAL)
                .propagate_to_with(DAY, |_, t, state| sample(t, state))
                .unwrap();
        });
        assert_eq!(got.len(), expected.len(), "{integrator:?}");
        for (got, expected) in got.iter().zip(&expected) {
            // Interpolating the elevation linearly over 10 s is what is left.
            assert!((got.aos - expected.aos).abs() < 0.5, "{got:?} {expected:?}");
            assert!((got.los - expected.los).abs() < 0.5, "{got:?} {expected:?}");
            assert!((got.max_elevation_time - expected.max_elevation_time).abs() <= INTERVAL);
        }
    }
}

#[test]
fn sampling_leaves_the_trajectory_as_it_is() {
    for integrator in adaptive() {
        let orbit = dipping_orbit();
        let end = |sampled: bool| {
            let mut group = group(integrator.clone(), orbit.at(0.0));
            if sampled {
                group = group.with_sample_interval(INTERVAL);
            }
            group.propagate_to(DAY).unwrap();
            group.satellites().next().unwrap().state.clone()
        };
        assert_eq!(end(true), end(false), "{integrator:?}");
    }
}

#[test]
fn an_interval_that_cannot_advance_is_refused() {
    let integrators = adaptive()
        .into_iter()
        .chain([IntegratorConfig::Rk4 { dt: 10.0 }]);
    for integrator in integrators {
        for interval in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let result = group(integrator.clone(), dipping_orbit().at(0.0))
                .with_sample_interval(interval)
                .propagate_to(100.0);
            assert!(
                matches!(result, Err(IntegrationError::InvalidStepSize { .. })),
                "{integrator:?} took {interval}"
            );
        }
    }
}
