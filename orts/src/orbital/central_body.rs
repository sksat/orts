//! Changing the body that a trajectory is integrated around.
//!
//! [`BodyCentricState`] is a state together with the body it is relative to and
//! its epoch, and [`relative_to`](BodyCentricState::relative_to) gives the same
//! state relative to another body. [`SphereCrossing`] stops a propagation at a
//! distance from a body, such as the radius of its
//! [`sphere_of_influence`].
//!
//! A change of central body ends one propagation and starts the next one: stop
//! at the crossing, take the state relative to the other body, and integrate it
//! from there with a new stepper and with that body's forces. [`third_bodies`]
//! gives the gravity of all the others, whichever body is the central one.

use std::marker::PhantomData;
use std::sync::Arc;

use arika::body::KnownBody;
use arika::earth::transform::EphemerisFrameBridge;
use arika::ephemeris::{BodyEphemeris, EphemerisUnavailable};
use arika::epoch::Epoch;
use arika::frame::{Gcrs, SimpleEci, Vec3};
use nalgebra::Vector3;
use utsuroi::{Crossing, RootEvent};

use crate::OrbitalState;
use crate::model::{HasFrame, HasOrbit};
use crate::perturbations::ThirdBodyGravity;

/// Radius \[km\] of the sphere of influence of a body that orbits another one
/// with the semi-major axis `semi_major_axis` \[km\]: `a (μ / μ_primary)^(2/5)`.
///
/// Inside it, the perturbation of a two-body orbit around the smaller body is
/// relatively the smaller one. It is a place to change the central body at, not
/// a limit of either's gravity: both act on both sides.
pub fn sphere_of_influence(semi_major_axis: f64, mu: f64, mu_primary: f64) -> f64 {
    semi_major_axis * (mu / mu_primary).powf(0.4)
}

/// Frames whose axes do not turn, which the position and the velocity of a body can
/// both be taken into by one rotation.
///
/// `Cirs` is not one: its axes follow Earth's pole, and the Sun moves by about a
/// metre per second in them for that alone.
pub trait FixedAxes: EphemerisFrameBridge {}

impl FixedAxes for Gcrs {}
impl FixedAxes for SimpleEci {}

/// Position and velocity relative to the centre of a body, at an epoch.
///
/// The axes are those of `F` whichever body it is: `Gcrs` stands for the
/// directions of its axes here, with the origin moved to that body.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyCentricState<F: FixedAxes = SimpleEci> {
    central_body: KnownBody,
    epoch: Epoch,
    state: OrbitalState<F>,
}

impl<F: FixedAxes> BodyCentricState<F> {
    /// `state`, which is relative to `central_body`, at `epoch`.
    pub fn new(central_body: KnownBody, epoch: Epoch, state: OrbitalState<F>) -> Self {
        Self {
            central_body,
            epoch,
            state,
        }
    }

    /// The body that [`state`](Self::state) is relative to.
    pub fn central_body(&self) -> KnownBody {
        self.central_body
    }

    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    pub fn state(&self) -> &OrbitalState<F> {
        &self.state
    }

    /// The same position and velocity at the same epoch, relative to `body`.
    pub fn relative_to(
        &self,
        body: KnownBody,
        ephemeris: &dyn BodyEphemeris,
    ) -> Result<Self, EphemerisUnavailable> {
        if body == self.central_body {
            return Ok(self.clone());
        }
        let tdb = self.epoch.to_tdb();
        let axes = F::ephemeris_rotation(&self.epoch);
        let position = ephemeris.position(body, self.central_body, &tdb)?;
        let velocity = ephemeris.velocity(body, self.central_body, &tdb)?;
        Ok(Self {
            central_body: body,
            epoch: self.epoch,
            state: OrbitalState::new_in_frame(
                self.state.position() - axes.transform(&position).into_inner(),
                self.state.velocity() - axes.transform(&velocity).into_inner(),
            ),
        })
    }
}

/// The gravity of `bodies` besides that of the central body, as point masses, for a
/// propagation that starts from `from`.
///
/// Give the same `bodies` whichever of them is the central one. Then a change of
/// central body does not add or drop the gravity of any: the one that was the central
/// body becomes one of these.
///
/// Give the system they go into the epoch of `from` too, by its `with_epoch`, and
/// start at the time 0. Without an epoch a [`ThirdBodyGravity`] does not pull at all.
///
/// Fails where the ephemeris has no position of one of them at the epoch of `from`.
/// Where the ephemeris ends later on, the acceleration is NaN, and an adaptive stepper
/// stops with an error.
///
/// # Panics
///
/// Where `bodies` names one twice, or not the central body. The system pulls with the
/// gravity of that one on its own, which would be gone once another is the central
/// body.
pub fn third_bodies<F: FixedAxes>(
    from: &BodyCentricState<F>,
    bodies: &[KnownBody],
    ephemeris: &Arc<dyn BodyEphemeris>,
) -> Result<Vec<ThirdBodyGravity>, EphemerisUnavailable> {
    let central_body = from.central_body;
    assert!(
        bodies.contains(&central_body),
        "{central_body:?} is the central body, but not among {bodies:?}"
    );
    for (i, body) in bodies.iter().enumerate() {
        assert!(!bodies[..i].contains(body), "{body:?} is there twice");
    }
    let others = bodies.iter().filter(|&&body| body != central_body);
    others
        .map(|&body| {
            ephemeris.position(body, central_body, &from.epoch.to_tdb())?;
            let ephemeris = Arc::clone(ephemeris);
            Ok(ThirdBodyGravity::custom(
                third_body_name(body),
                body.properties().mu,
                move |epoch| {
                    ephemeris
                        .position(body, central_body, epoch)
                        .unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
                },
            ))
        })
        .collect()
}

/// As the constructors of [`ThirdBodyGravity`] name theirs.
fn third_body_name(body: KnownBody) -> &'static str {
    match body {
        KnownBody::Sun => "third_body_sun",
        KnownBody::Mercury => "third_body_mercury",
        KnownBody::Venus => "third_body_venus",
        KnownBody::Earth => "third_body_earth",
        KnownBody::Moon => "third_body_moon",
        KnownBody::Mars => "third_body_mars",
        KnownBody::Jupiter => "third_body_jupiter",
        KnownBody::Saturn => "third_body_saturn",
        KnownBody::Uranus => "third_body_uranus",
        KnownBody::Neptune => "third_body_neptune",
    }
}

/// The instant a trajectory crosses a sphere around a body, to stop a
/// propagation at: a [`RootEvent`] for a stepper's `advance_to_roots`.
///
/// The body moves along `ephemeris`, and need not be the one that the
/// propagation is relative to. Where the ephemeris ends, the value is NaN and
/// the propagation stops with `IntegrationError::NonFiniteRootValue`.
///
/// As for any root event, a step that enters the sphere and leaves it again
/// reports nothing. Where a trajectory may cross it that fast, advance the
/// stepper by less than the crossing takes at a time.
pub struct SphereCrossing<'a, F: FixedAxes = SimpleEci> {
    body: KnownBody,
    radius: f64,
    crossing: Crossing,
    central_body: KnownBody,
    start: Epoch,
    ephemeris: &'a dyn BodyEphemeris,
    /// Of the propagation, which has to be that of the state it starts from.
    axes: PhantomData<F>,
}

impl<'a, F: FixedAxes> SphereCrossing<'a, F> {
    /// Entering the sphere of `radius` \[km\] around `body`, in a propagation
    /// that starts from `from` at the time 0.
    ///
    /// Fails where the ephemeris has no position of `body` at that epoch.
    ///
    /// # Panics
    ///
    /// Where `radius` is not a positive finite number.
    pub fn entering(
        from: &BodyCentricState<F>,
        body: KnownBody,
        radius: f64,
        ephemeris: &'a dyn BodyEphemeris,
    ) -> Result<Self, EphemerisUnavailable> {
        Self::new(from, body, radius, Crossing::Falling, ephemeris)
    }

    /// Leaving the sphere: otherwise as [`entering`](Self::entering).
    pub fn leaving(
        from: &BodyCentricState<F>,
        body: KnownBody,
        radius: f64,
        ephemeris: &'a dyn BodyEphemeris,
    ) -> Result<Self, EphemerisUnavailable> {
        Self::new(from, body, radius, Crossing::Rising, ephemeris)
    }

    fn new(
        from: &BodyCentricState<F>,
        body: KnownBody,
        radius: f64,
        crossing: Crossing,
        ephemeris: &'a dyn BodyEphemeris,
    ) -> Result<Self, EphemerisUnavailable> {
        assert!(
            radius.is_finite() && radius > 0.0,
            "the radius of a sphere must be positive and finite, got {radius}"
        );
        let sphere = Self {
            body,
            radius,
            crossing,
            central_body: from.central_body,
            start: from.epoch,
            ephemeris,
            axes: PhantomData,
        };
        sphere.centre(0.0)?;
        Ok(sphere)
    }

    /// Centre of the sphere relative to the central body \[km\], `t` seconds
    /// after the start.
    fn centre(&self, t: f64) -> Result<Vector3<f64>, EphemerisUnavailable> {
        if self.body == self.central_body {
            return Ok(Vector3::zeros());
        }
        let epoch = self.start.add_si_seconds(t);
        let position = self
            .ephemeris
            .position(self.body, self.central_body, &epoch.to_tdb())?;
        Ok(F::ephemeris_rotation(&epoch)
            .transform(&position)
            .into_inner())
    }
}

impl<F, S> RootEvent<S> for SphereCrossing<'_, F>
where
    F: FixedAxes,
    S: HasFrame<Frame = F> + HasOrbit,
{
    /// Distance from the sphere \[km\], positive outside.
    fn value(&self, t: f64, state: &S) -> f64 {
        match self.centre(t) {
            Ok(centre) => (state.orbit().position() - centre).norm() - self.radius,
            Err(_) => f64::NAN,
        }
    }

    fn crossing(&self) -> Crossing {
        self.crossing
    }
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use super::*;
    use crate::orbital::OrbitalSystem;
    use crate::orbital::gravity::PointMass;
    use arika::ephemeris::AnalyticalEphemeris;
    use arika::epoch::Tdb;
    use nalgebra::vector;
    use utsuroi::{
        AdaptiveStepper853, Dop853, DynamicalSystem, IntegrationError, RootOutcome, RootSearch,
        RootSet, RootSlot, Tolerances,
    };

    /// A body whose state relative to another one is known at one epoch, moving
    /// in a straight line.
    struct Straight {
        body: KnownBody,
        central_body: KnownBody,
        epoch: Epoch,
        position: Vector3<f64>,
        velocity: Vector3<f64>,
        /// Seconds from `epoch` that it is known for.
        span: f64,
    }

    impl BodyEphemeris for Straight {
        fn position(
            &self,
            body: KnownBody,
            central_body: KnownBody,
            epoch: &Epoch<Tdb>,
        ) -> Result<Vec3<Gcrs>, EphemerisUnavailable> {
            let t = epoch.duration_since(&self.epoch).as_si_seconds();
            let position = Vec3::from_raw(self.position + self.velocity * t);
            if t.abs() > self.span {
                return Err(EphemerisUnavailable { body, central_body });
            }
            match (body, central_body) {
                _ if (body, central_body) == (self.body, self.central_body) => Ok(position),
                _ if (central_body, body) == (self.body, self.central_body) => Ok(-position),
                _ => Err(EphemerisUnavailable { body, central_body }),
            }
        }
    }

    fn tdb(jd: f64) -> Epoch {
        Epoch::from_jd_tdb(jd).to_tt().to_tai().to_utc()
    }

    fn gcrs(position: Vector3<f64>, velocity: Vector3<f64>) -> OrbitalState<Gcrs> {
        OrbitalState::new_in_frame(position, velocity)
    }

    /// Orion at the Moon on 2022-11-21 and New Horizons at Jupiter on
    /// 2007-02-28, each from two centres, and the one centre from the other, by
    /// three queries to JPL Horizons (ICRF axes, geometric, TDB).
    fn published() -> [(Straight, BodyCentricState<Gcrs>, BodyCentricState<Gcrs>); 2] {
        let artemis = tdb(2459904.5);
        let jupiter = tdb(2454159.5);
        [
            (
                Straight {
                    body: KnownBody::Moon,
                    central_body: KnownBody::Earth,
                    epoch: artemis,
                    position: vector![
                        -3.571525728656412E+05,
                        -1.241766886289185E+05,
                        -3.881609272531757E+04
                    ],
                    velocity: vector![
                        4.099740446629247E-01,
                        -8.331649166495954E-01,
                        -4.588269531342592E-01
                    ],
                    span: 7200.0,
                },
                BodyCentricState::new(
                    KnownBody::Earth,
                    artemis,
                    gcrs(
                        vector![
                            -3.390454506000784E+05,
                            -1.656679629269235E+05,
                            -6.066853136798558E+04
                        ],
                        vector![
                            -6.726383710547029E-03,
                            -9.950254481575847E-02,
                            -6.460634701582182E-02
                        ],
                    ),
                ),
                BodyCentricState::new(
                    KnownBody::Moon,
                    artemis,
                    gcrs(
                        vector![
                            1.810712226556276E+04,
                            -4.149127429800494E+04,
                            -2.185243864266801E+04
                        ],
                        vector![
                            -4.167004283734717E-01,
                            7.336623718338369E-01,
                            3.942206061184374E-01
                        ],
                    ),
                ),
            ),
            (
                Straight {
                    body: KnownBody::Jupiter,
                    central_body: KnownBody::Sun,
                    epoch: jupiter,
                    position: vector![
                        -3.117407398217251E+08,
                        -6.801520767994392E+08,
                        -2.839441425574594E+08
                    ],
                    velocity: vector![
                        1.188073881871874E+01,
                        -4.012659894148379E+00,
                        -2.009313548942031E+00
                    ],
                    span: 7200.0,
                },
                BodyCentricState::new(
                    KnownBody::Sun,
                    jupiter,
                    gcrs(
                        vector![
                            -3.135002476725348E+08,
                            -6.786478059426062E+08,
                            -2.835960632451347E+08
                        ],
                        vector![
                            8.293486024448633E-01,
                            -2.086561205007864E+01,
                            -8.520017483606726E+00
                        ],
                    ),
                ),
                BodyCentricState::new(
                    KnownBody::Jupiter,
                    jupiter,
                    gcrs(
                        vector![
                            -1.759507850809721E+06,
                            1.504270856832945E+06,
                            3.480793123246678E+05
                        ],
                        vector![
                            -1.105139021627388E+01,
                            -1.685295215593026E+01,
                            -6.510703934664695E+00
                        ],
                    ),
                ),
            ),
        ]
    }

    /// How far apart two states are [km] and [km/s], which have to be relative
    /// to the same body at the same epoch.
    fn apart<F: FixedAxes>(a: &BodyCentricState<F>, b: &BodyCentricState<F>) -> [f64; 2] {
        assert_eq!(a.central_body(), b.central_body());
        assert_eq!(a.epoch(), b.epoch());
        [
            (a.state().position() - b.state().position()).norm(),
            (a.state().velocity() - b.state().velocity()).norm(),
        ]
    }

    /// Going there and back again would pass with the sign the wrong way round,
    /// so each way is held to what JPL gives for it.
    #[test]
    fn a_state_comes_out_as_jpl_gives_it_from_the_other_body() {
        for (ephemeris, primary, secondary) in published() {
            for (from, to) in [(&primary, &secondary), (&secondary, &primary)] {
                let moved = from.relative_to(to.central_body(), &ephemeris).unwrap();
                let [position, velocity] = apart(&moved, to);
                let what = format!("{:?}: {position:.1e} km", to.central_body());
                assert!(position < 1e-4, "{what}");
                assert!(velocity < 1e-8, "{what}, {velocity:.1e} km/s");
            }
        }
    }

    /// The same with the crate's own series, which is 5 km and 3 cm/s off for
    /// the Moon here.
    #[test]
    fn the_analytical_ephemeris_gives_the_moon_centred_state_within_its_error() {
        let [(_, earth, moon), _] = published();
        let moved = earth
            .relative_to(KnownBody::Moon, &AnalyticalEphemeris)
            .unwrap();
        let [position, velocity] = apart(&moved, &moon);
        assert!(position < 6.0, "{position:.1} km");
        assert!(velocity < 4e-5, "{:.1} cm/s", velocity * 1e5);
    }

    #[test]
    fn a_body_the_ephemeris_does_not_have_is_an_error() {
        let [(ephemeris, earth, _), _] = published();
        let expected = EphemerisUnavailable {
            body: KnownBody::Mars,
            central_body: KnownBody::Earth,
        };
        let moved = earth.relative_to(KnownBody::Mars, &ephemeris);
        assert_eq!(moved.unwrap_err(), expected);
        let sphere = SphereCrossing::entering(&earth, KnownBody::Mars, 1e5, &ephemeris);
        assert_eq!(sphere.err(), Some(expected));
    }

    /// Curtis, *Orbital Mechanics for Engineering Students*, table A.2.
    #[test]
    fn spheres_of_influence_are_those_of_the_textbook() {
        for (body, primary, semi_major_axis, expected) in [
            (KnownBody::Moon, KnownBody::Earth, 384.4e3, 66_100.0),
            (KnownBody::Earth, KnownBody::Sun, 149.6e6, 925_000.0),
            (KnownBody::Jupiter, KnownBody::Sun, 778.6e6, 48.2e6),
        ] {
            let [mu, mu_primary] = [body, primary].map(|body| body.properties().mu);
            let radius = sphere_of_influence(semi_major_axis, mu, mu_primary);
            let off = radius / expected - 1.0;
            assert!(off.abs() < 2e-3, "{body:?}: {radius:.0} km");
        }
    }

    /// No forces: a straight line.
    struct Drift;

    impl DynamicalSystem for Drift {
        type State = OrbitalState<Gcrs>;

        fn derivatives(&self, _t: f64, state: &Self::State) -> Self::State {
            OrbitalState::from_derivative_in_frame(*state.velocity(), Vector3::zeros())
        }
    }

    /// Fly in a straight line for `duration` s, or until `sphere`.
    fn drift(
        from: &BodyCentricState<Gcrs>,
        sphere: &SphereCrossing<'_, Gcrs>,
        duration: f64,
    ) -> Result<Option<f64>, IntegrationError> {
        let tolerances = Tolerances {
            atol: 1e-9,
            rtol: 1e-9,
        };
        let events: [&dyn RootEvent<OrbitalState<Gcrs>>; 1] = [sphere];
        let mut slots = [RootSlot::new()];
        let mut roots = RootSet::new(&events, &mut slots, RootSearch::default()).unwrap();
        let mut stepper = Dop853.stepper(&Drift, from.state().clone(), 0.0, 10.0, tolerances);
        // Without an error to limit it, one step would reach across the sphere.
        let mut target = 0.0;
        while target < duration {
            target = f64::min(target + 1000.0, duration);
            let outcome = stepper.advance_to_roots(
                target,
                |_, _| {},
                |_, _| ControlFlow::<()>::Continue(()),
                &mut roots,
            )?;
            if let RootOutcome::Roots { t, .. } = outcome {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }

    /// Two straight lines are at a distance from each other when a quadratic
    /// equation says so.
    #[test]
    fn a_moving_sphere_is_entered_and_left_when_the_quadratic_says() {
        let epoch = Epoch::from_gregorian(2022, 11, 21, 0, 0, 0.0);
        let radius = 66_100.0;
        let moon = Straight {
            body: KnownBody::Moon,
            central_body: KnownBody::Earth,
            epoch,
            position: vector![380_000.0, 0.0, 0.0],
            velocity: vector![0.1, 1.0, 0.0],
            span: 1e6,
        };
        let (position, velocity) = (
            vector![250_000.0, 40_000.0, 20_000.0],
            vector![1.5, 0.5, 0.0],
        );
        let (r, v) = (position - moon.position, velocity - moon.velocity);
        let (a, b, c) = (v.dot(&v), r.dot(&v), r.dot(&r) - radius * radius);
        let root = (b * b - a * c).sqrt();
        let [enters, leaves] = [(-b - root) / a, (-b + root) / a];

        let earth = BodyCentricState::new(KnownBody::Earth, epoch, gcrs(position, velocity));
        let around_moon = earth.relative_to(KnownBody::Moon, &moon).unwrap();
        for from in [&earth, &around_moon] {
            let entering = SphereCrossing::entering(from, KnownBody::Moon, radius, &moon).unwrap();
            let leaving = SphereCrossing::leaving(from, KnownBody::Moon, radius, &moon).unwrap();
            for (sphere, expected) in [(&entering, enters), (&leaving, leaves)] {
                let t = drift(from, sphere, 3e5).unwrap().expect("it crosses");
                assert!((t - expected).abs() < 1e-3, "at {t} s for {expected} s");
            }
            assert_eq!(drift(from, &entering, enters - 1.0).unwrap(), None);
        }
    }

    #[test]
    fn a_propagation_stops_where_the_ephemeris_ends() {
        let [(ephemeris, earth, _), _] = published();
        let sphere = SphereCrossing::leaving(&earth, KnownBody::Moon, 66_100.0, &ephemeris);
        let end = drift(&earth, &sphere.unwrap(), 10_000.0);
        assert!(
            matches!(end, Err(IntegrationError::NonFiniteRootValue { .. })),
            "{end:?}"
        );
    }

    /// The Sun, Earth and the Moon on 2022-11-21, and Orion, relative to Earth: by JPL
    /// Horizons, as in [`published`].
    struct NearOrion;

    impl NearOrion {
        fn from_earth(body: KnownBody) -> Option<Vector3<f64>> {
            match body {
                KnownBody::Earth => Some(Vector3::zeros()),
                KnownBody::Moon => Some(published()[0].0.position),
                KnownBody::Sun => Some(vector![
                    -7.760990804917160E+07,
                    -1.154189216452329E+08,
                    -5.003251556549419E+07
                ]),
                _ => None,
            }
        }
    }

    impl BodyEphemeris for NearOrion {
        fn position(
            &self,
            body: KnownBody,
            central_body: KnownBody,
            epoch: &Epoch<Tdb>,
        ) -> Result<Vec3<Gcrs>, EphemerisUnavailable> {
            let days = epoch.jd() - 2459904.5;
            match (Self::from_earth(body), Self::from_earth(central_body)) {
                (Some(body), Some(central)) if days.abs() < 1.0 => {
                    Ok(Vec3::from_raw(body - central))
                }
                _ => Err(EphemerisUnavailable { body, central_body }),
            }
        }
    }

    const SYSTEM: [KnownBody; 3] = [KnownBody::Sun, KnownBody::Earth, KnownBody::Moon];

    fn gravity_around(from: &BodyCentricState<Gcrs>) -> OrbitalSystem<Gcrs> {
        let ephemeris: Arc<dyn BodyEphemeris> = Arc::new(NearOrion);
        let mu = from.central_body().properties().mu;
        let system = OrbitalSystem::new(mu, Box::new(PointMass)).with_epoch(from.epoch());
        third_bodies(from, &SYSTEM, &ephemeris)
            .unwrap()
            .into_iter()
            .fold(system, OrbitalSystem::with_model)
    }

    /// Against the pull of the three bodies on Orion less their pull on the central
    /// body, added up here.
    #[test]
    fn the_same_bodies_pull_whichever_is_the_central_one() {
        let pull = |on: Vector3<f64>, except: Option<KnownBody>| -> Vector3<f64> {
            SYSTEM
                .into_iter()
                .filter(|&body| Some(body) != except)
                .map(|body| {
                    let towards = NearOrion::from_earth(body).unwrap() - on;
                    towards * (body.properties().mu / towards.norm().powi(3))
                })
                .sum()
        };
        let [(_, earth, moon), _] = published();
        let orion = *earth.state().position();
        for from in [&earth, &moon] {
            let central = from.central_body();
            let of_central = pull(NearOrion::from_earth(central).unwrap(), Some(central));
            let expected = pull(orion, None) - of_central;
            let got = gravity_around(from).derivatives(0.0, from.state());
            let off = (got.velocity() - expected).norm() / expected.norm();
            assert!(off < 1e-8, "around {central:?}: {off:.1e}");
        }
    }

    #[test]
    fn gravity_ends_a_propagation_where_the_ephemeris_does() {
        let [(_, earth, _), _] = published();
        let system = gravity_around(&earth);
        let tolerances = Tolerances {
            atol: 1e-9,
            rtol: 1e-9,
        };
        let mut stepper = Dop853.stepper(&system, earth.state().clone(), 0.0, 10.0, tolerances);
        let run = |stepper: &mut AdaptiveStepper853<'_, _>, t| {
            stepper.advance_to(t, |_, _| {}, |_, _| ControlFlow::<()>::Continue(()))
        };
        assert!(run(&mut stepper, 80_000.0).is_ok());
        assert!(run(&mut stepper, 100_000.0).is_err());
    }

    #[test]
    fn a_third_body_the_ephemeris_does_not_have_is_an_error() {
        let [(_, earth, _), _] = published();
        let ephemeris: Arc<dyn BodyEphemeris> = Arc::new(NearOrion);
        let bodies = third_bodies(&earth, &[KnownBody::Earth, KnownBody::Mars], &ephemeris);
        let expected = EphemerisUnavailable {
            body: KnownBody::Mars,
            central_body: KnownBody::Earth,
        };
        assert_eq!(bodies.err(), Some(expected));
    }

    #[test]
    #[should_panic(expected = "not among")]
    fn the_central_body_has_to_be_one_of_the_bodies() {
        let [(_, _, moon), _] = published();
        let ephemeris: Arc<dyn BodyEphemeris> = Arc::new(NearOrion);
        let _ = third_bodies(&moon, &[KnownBody::Sun, KnownBody::Earth], &ephemeris);
    }

    #[test]
    #[should_panic(expected = "twice")]
    fn a_body_pulls_once() {
        let [(_, earth, _), _] = published();
        let ephemeris: Arc<dyn BodyEphemeris> = Arc::new(NearOrion);
        let _ = third_bodies(
            &earth,
            &[KnownBody::Earth, KnownBody::Sun, KnownBody::Sun],
            &ephemeris,
        );
    }

    #[test]
    #[should_panic(expected = "positive and finite")]
    fn a_sphere_of_no_size_is_refused() {
        let [(ephemeris, earth, _), _] = published();
        let _ = SphereCrossing::entering(&earth, KnownBody::Moon, 0.0, &ephemeris);
    }
}
