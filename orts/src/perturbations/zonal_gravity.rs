//! Zonal gravity (J2/J3/J4) as a frame-aware perturbation.
//!
//! Unlike the spherically symmetric central term
//! ([`PointMass`](crate::orbital::gravity::PointMass)), the zonal harmonics are
//! symmetric about the central body's *rotation pole*, so the acceleration
//! depends on the orientation of the integration frame relative to that pole.
//! [`ZonalGravity`] therefore takes the pole direction from [`EarthRotationPole`]
//! instead of assuming the frame's Z axis is the pole.
//!
//! - `SimpleEci`: pole = `+Z`, reproducing the classic frame-Z formula (for a
//!   non-Earth body this assumes its state is expressed with `+Z` along that
//!   body's spin axis).
//! - `Gcrs`: pole = the IAU 2006 CIP, so J2 is evaluated about Earth's true pole
//!   (offset ~0.1° from GCRS Z by 2024), more accurate than `SimpleEci`.
//!
//! In `Gcrs`, [`ZonalGravity::of_body`] takes the pole of any body that has one
//! in `arika` instead. Jupiter's is 26° from Earth's.
//!
//! Add it to a system that already carries a central
//! [`PointMass`](crate::orbital::gravity::PointMass) gravity field — this model
//! contributes the oblateness perturbation only, not the point-mass term.

use std::marker::PhantomData;

use arika::body::KnownBody;
use arika::epoch::{Epoch, Utc};
use arika::frame::Gcrs;
use arika::moon::moon_orientation;
use arika::rotation::{IauRotationModel, model_for_body};
use nalgebra::Vector3;

use crate::model::ExternalLoads;
use crate::model::{HasFrame, HasOrbit, Model};
use arika::earth::EarthRotationPole;

/// Zonal harmonics (J2, optional J3/J4) gravity perturbation about the
/// rotation pole supplied by [`EarthRotationPole`].
pub struct ZonalGravity<F: EarthRotationPole = arika::frame::SimpleEci> {
    /// Gravitational parameter of the central body [km³/s²].
    pub mu: f64,
    /// Equatorial radius of the central body [km].
    pub r_body: f64,
    /// J2 coefficient (dimensionless).
    pub j2: f64,
    /// J3 coefficient (dimensionless, optional).
    pub j3: Option<f64>,
    /// J4 coefficient (dimensionless, optional).
    pub j4: Option<f64>,
    pole: Pole,
    // `fn() -> F` (rather than `F`) so the marker carries no auto-trait or
    // drop obligation tied to `F`: function-pointer types are always
    // `Send + Sync`, so `ZonalGravity<F>` is `Send + Sync` regardless of `F`.
    _frame: PhantomData<fn() -> F>,
}

/// What the harmonics are symmetric about.
enum Pole {
    /// The pole that `F` has, which is Earth's.
    Frame,
    Moon,
    Iau(&'static IauRotationModel),
}

impl ZonalGravity<Gcrs> {
    /// The zonal gravity of `body` about its own pole, with the harmonics and the
    /// radius of its [`properties`](KnownBody::properties).
    ///
    /// `None` for a body with no J2 there: the Sun, Mercury, Venus, Uranus and
    /// Neptune.
    ///
    /// Evaluating it in a system without an epoch panics, except for Earth: where
    /// the pole is depends on when.
    pub fn of_body(body: KnownBody) -> Option<Self> {
        let properties = body.properties();
        let pole = match body {
            KnownBody::Earth => Pole::Frame,
            KnownBody::Moon => Pole::Moon,
            _ => Pole::Iau(model_for_body(&properties.name.to_lowercase())?),
        };
        Some(Self {
            pole,
            ..Self::new(
                properties.mu,
                properties.radius,
                properties.j2?,
                properties.j3,
                properties.j4,
            )
        })
    }
}

impl<F: EarthRotationPole> ZonalGravity<F> {
    /// Create a zonal gravity perturbation for a central body whose pole is the
    /// one of `F`: `+Z` in `SimpleEci`, and Earth's in `Gcrs`. Use
    /// [`of_body`](ZonalGravity::of_body) for another body in `Gcrs`.
    pub fn new(mu: f64, r_body: f64, j2: f64, j3: Option<f64>, j4: Option<f64>) -> Self {
        Self {
            mu,
            r_body,
            j2,
            j3,
            j4,
            pole: Pole::Frame,
            _frame: PhantomData,
        }
    }

    /// Zonal perturbation acceleration [km/s²] about the pole direction in
    /// frame `F` at `utc`.
    ///
    /// Each zonal term is `A·r + B·p̂` where `p̂` is the pole unit vector,
    /// `ζ = r·p̂`, and `s² = (ζ/r)²`. For `p̂ = +Z` this reduces to the classic
    /// `position.z`-based formula (pinned by the characterization test).
    pub(crate) fn acceleration(&self, position: &Vector3<f64>, utc: &Epoch<Utc>) -> Vector3<f64> {
        let pole = match &self.pole {
            Pole::Frame => F::earth_pole(utc).into_inner(),
            // Its pole goes around a circle of 1.5° in 18.6 years.
            Pole::Moon => moon_orientation(&utc.to_tdb()) * Vector3::z(),
            Pole::Iau(model) => model.pole_direction(&utc.to_tdb()),
        };
        let r = *position;

        let r2 = r.norm_squared();
        let r_mag = r2.sqrt();
        let r5 = r2 * r2 * r_mag;
        let zeta = r.dot(&pole); // component along the pole
        // ζ/r = cos(colatitude) = sin(geocentric latitude φ from the equator),
        // so s2 = sin²φ — the same argument as the classic J2 formula.
        let s2 = (zeta * zeta) / r2;
        let re2 = self.r_body * self.r_body;

        // J2: a = c2·(5s²−1)·r − 2·c2·ζ·p̂
        let c2 = 1.5 * self.j2 * self.mu * re2 / r5;
        let mut accel = c2 * (5.0 * s2 - 1.0) * r - (2.0 * c2 * zeta) * pole;

        let r7 = r5 * r2;

        // J3: a = A3·r + B3·p̂
        if let Some(j3) = self.j3 {
            let re3 = re2 * self.r_body;
            let c3 = 0.5 * j3 * self.mu * re3;
            let a3 = -5.0 * c3 * zeta / r7 * (3.0 - 7.0 * s2);
            let b3 = 3.0 * c3 * (1.0 - 5.0 * s2) / r5;
            accel += a3 * r + b3 * pole;
        }

        // J4: a = A4·r + B4·p̂
        if let Some(j4) = self.j4 {
            let re4 = re2 * re2;
            let s4 = s2 * s2;
            let c4 = j4 * self.mu * re4;
            let a4 = (15.0 / 8.0) * c4 / r7 * (1.0 - 14.0 * s2 + 21.0 * s4);
            let b4 = (5.0 / 2.0) * c4 * zeta / r7 * (3.0 - 7.0 * s2);
            accel += a4 * r + b4 * pole;
        }

        accel
    }
}

impl<F: EarthRotationPole, S: HasFrame<Frame = F> + HasOrbit> Model<S> for ZonalGravity<F> {
    fn name(&self) -> &str {
        "zonal_gravity"
    }

    fn eval(&self, _t: f64, state: &S, epoch: Option<&Epoch>) -> ExternalLoads<F> {
        assert!(
            epoch.is_some() || matches!(self.pole, Pole::Frame),
            "the zonal gravity of a body about its own pole needs an absolute epoch: give the \
             system one (`with_epoch`)"
        );
        // The pole is epoch-independent for `SimpleEci`; for `Gcrs` without an
        // epoch, fall back to J2000 (mirrors the drag model's convention).
        let dummy = Epoch::from_jd(2451545.0);
        let utc = epoch.unwrap_or(&dummy);
        ExternalLoads::acceleration(self.acceleration(state.orbit().position(), utc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OrbitalState;
    use arika::earth::{J2 as J2_E, J3 as J3_E, J4 as J4_E, MU as MU_E, R as R_E};
    use arika::frame::SimpleEci;
    use proptest::prelude::*;

    fn zonal(j3: Option<f64>, j4: Option<f64>) -> ZonalGravity<SimpleEci> {
        ZonalGravity::new(MU_E, R_E, J2_E, j3, j4)
    }

    /// Independent textbook reference: the zonal (J2/J3/J4) perturbation about
    /// the +Z pole in the classic component form (Vallado). Written separately
    /// from `ZonalGravity`'s frame-covariant `A·r + B·p̂` formulation, so
    /// agreement is a genuine cross-check rather than a tautology.
    fn textbook_zonal_plus_z(j3: Option<f64>, j4: Option<f64>, pos: &Vector3<f64>) -> Vector3<f64> {
        let (x, y, z) = (pos.x, pos.y, pos.z);
        let r2 = pos.norm_squared();
        let r = r2.sqrt();
        let r5 = r2 * r2 * r;
        let r7 = r5 * r2;
        let s2 = z * z / r2;
        let re2 = R_E * R_E;

        let c2 = 1.5 * J2_E * MU_E * re2 / r5;
        let mut a = Vector3::new(
            c2 * x * (5.0 * s2 - 1.0),
            c2 * y * (5.0 * s2 - 1.0),
            c2 * z * (5.0 * s2 - 3.0),
        );
        if let Some(j3) = j3 {
            let c3 = 0.5 * j3 * MU_E * re2 * R_E;
            a += Vector3::new(
                -c3 * 5.0 * x * z / r7 * (3.0 - 7.0 * s2),
                -c3 * 5.0 * y * z / r7 * (3.0 - 7.0 * s2),
                c3 / r5 * (3.0 - 30.0 * s2 + 35.0 * s2 * s2),
            );
        }
        if let Some(j4) = j4 {
            let re4 = re2 * re2;
            let s4 = s2 * s2;
            a += Vector3::new(
                (15.0 / 8.0) * j4 * MU_E * re4 * x / r7 * (1.0 - 14.0 * s2 + 21.0 * s4),
                (15.0 / 8.0) * j4 * MU_E * re4 * y / r7 * (1.0 - 14.0 * s2 + 21.0 * s4),
                (5.0 / 8.0) * j4 * MU_E * re4 * z / r7 * (15.0 - 70.0 * s2 + 63.0 * s4),
            );
        }
        a
    }

    /// With pole = +Z (`SimpleEci`), `ZonalGravity`'s `A·r + B·p̂` form must match
    /// the classic component-form textbook reference to f64 round-off, across
    /// J2 / J3 / J4 variants and representative positions.
    #[test]
    fn matches_textbook_zonal_for_simple_eci() {
        let epoch = Epoch::from_gregorian(2024, 3, 20, 12, 0, 0.0); // ignored: SimpleEci pole = +Z
        let cases = [
            (None, None),
            (Some(J3_E), None),
            (None, Some(J4_E)),
            (Some(J3_E), Some(J4_E)),
        ];
        let positions = [
            Vector3::new(6778.0, 0.0, 0.0),         // equatorial
            Vector3::new(0.0, 0.0, 7000.0),         // polar
            Vector3::new(4000.0, -3000.0, 5000.0),  // generic
            Vector3::new(42164.0, 0.0, 0.0),        // GEO
            Vector3::new(-5000.0, 2000.0, -3000.0), // generic
        ];
        for (j3, j4) in cases {
            let zg = zonal(j3, j4);
            for p in positions {
                let a_ref = textbook_zonal_plus_z(j3, j4, &p);
                let a_new = zg.acceleration(&p, &epoch);
                let rel = (a_new - a_ref).norm() / a_ref.norm().max(1e-30);
                assert!(
                    rel < 1e-12,
                    "j3={j3:?} j4={j4:?} pos={p:?}: rel err {rel:e} (ref={a_ref:?}, new={a_new:?})"
                );
            }
        }
    }

    /// Garbage in → garbage out: a non-finite or degenerate position must not
    /// be silently turned into an all-finite (wrong) acceleration (CLAUDE.md:
    /// pin NaN/∞ behaviour too). The exact NaN pattern differs from the
    /// component-form textbook reference — the pole generalization uses
    /// `ζ = r·p̂`, and `inf·0` in that dot product yields NaN where component
    /// extraction did not — which is fine: inf positions are non-physical, and
    /// finite inputs are pinned exactly by [`matches_textbook_zonal_for_simple_eci`].
    #[test]
    fn non_finite_inputs_yield_non_finite_output() {
        let epoch = Epoch::from_gregorian(2024, 3, 20, 12, 0, 0.0);
        let zg = zonal(Some(J3_E), Some(J4_E));
        for p in [
            Vector3::new(f64::NAN, 0.0, 7000.0),
            Vector3::new(7000.0, f64::INFINITY, 0.0),
            Vector3::new(0.0, 0.0, 0.0), // zero radius → 0/0
        ] {
            let a = zg.acceleration(&p, &epoch);
            assert!(
                !a.iter().all(|c| c.is_finite()),
                "non-finite/degenerate input {p:?} must not yield an all-finite acceleration, got {a:?}"
            );
        }
    }

    /// What a moon is pulled with beyond the point mass of its planet, out of the
    /// orbit that JPL Horizons gives for it, is `of_body`.
    ///
    /// Each row is a moon relative to the centre of its planet (`500@599`, ICRF
    /// axes, TDB): the position [km], and the velocity [km/s] two and one minutes
    /// before and one and two after. What is left over is the harmonics that
    /// `KnownBody` does not have. Mars is not even round around its equator.
    #[test]
    fn a_moon_feels_the_zonal_gravity_of_its_planet() {
        let moons = [
            // Amalthea.
            (
                KnownBody::Jupiter,
                2454159.501388889,
                [
                    -9.743079424359901e3,
                    1.640658695945518e5,
                    7.691336851140215e4,
                ],
                [
                    [
                        -2.643450671824892e1,
                        -7.419046888078275e-1,
                        -8.775570665323288e-1,
                    ],
                    [
                        -2.64251074394627e1,
                        -9.514277281123047e-1,
                        -9.758313533831782e-1,
                    ],
                    [-2.640023554616859e1, -1.370293299975881, -1.172173432112958],
                    [-2.638476413622788e1, -1.579603776205197, -1.270226185229298],
                ],
                0.006,
            ),
            // Mimas.
            (
                KnownBody::Saturn,
                2454159.558333333,
                [
                    1.363051159415762e5,
                    1.192114368673151e5,
                    -2.145319119713808e4,
                ],
                [
                    [
                        -9.417134163466866,
                        1.110571246124693e1,
                        -4.033669043881484e-1,
                    ],
                    [
                        -9.468766435229291,
                        1.106121059834081e1,
                        -3.953024847195439e-1,
                    ],
                    [
                        -9.571368340228476,
                        1.097147578157188e1,
                        -3.791500283687049e-1,
                    ],
                    [
                        -9.622335652058711,
                        1.092624508540801e1,
                        -3.710623794476107e-1,
                    ],
                ],
                0.012,
            ),
            // Phobos.
            (
                KnownBody::Mars,
                2454159.632638889,
                [
                    -5.448168794199695e3,
                    5.00562970173729e3,
                    5.524260017652932e3,
                ],
                [
                    [-1.485889211463865, -1.580354671838321, 7.366956008944466e-2],
                    [-1.468524917075271, -1.5971735389466, 5.564233169224631e-2],
                    [-1.432940122199891, -1.629865681229639, 1.956240187860599e-2],
                    [-1.41472699544531, -1.645732354635157, 1.517092707353565e-3],
                ],
                0.15,
            ),
        ];
        for (planet, jd_tdb, position, velocities, within) in moons {
            let position = Vector3::from(position);
            let [v0, v1, v2, v3] = velocities.map(Vector3::from);
            let acceleration = ((v2 - v1) * 8.0 - (v3 - v0)) / (12.0 * 60.0);
            let mu = planet.properties().mu;
            let pull = acceleration + position * mu / position.norm().powi(3);

            let epoch = Epoch::from_jd_tdb(jd_tdb).to_tt().to_tai().to_utc();
            let off = |zonal: ZonalGravity<Gcrs>| {
                (zonal.acceleration(&position, &epoch) - pull).norm() / pull.norm()
            };
            let own = off(ZonalGravity::of_body(planet).unwrap());
            assert!(own < within, "{planet:?}: off by {own}");

            // About Earth's pole it is not.
            let p = planet.properties();
            let earths = off(ZonalGravity::new(p.mu, p.radius, p.j2.unwrap(), None, None));
            assert!(earths > 0.2, "{planet:?}: {earths}");
        }
    }

    /// For the Moon the pole has to come from the orientation with libration,
    /// which is 1.5° away from the one without.
    #[test]
    fn a_body_is_symmetric_about_the_pole_it_is_drawn_with() {
        let epoch = Epoch::from_gregorian(2024, 3, 20, 12, 0, 0.0);
        for body in [KnownBody::Moon, KnownBody::Mars, KnownBody::Jupiter] {
            let name = body.properties().name.to_lowercase();
            let axes = arika::rotation::body_orientation(&name, &epoch.to_tdb()).unwrap();
            let zonal = ZonalGravity::of_body(body).unwrap();
            let height = 3.0 * body.properties().radius;
            let over_pole = axes * Vector3::new(0.0, 0.0, height);
            let pull = zonal.acceleration(&over_pole, &epoch);
            let sideways = pull.cross(&over_pole).norm() / (pull.norm() * height);
            assert!(sideways < 1e-12, "{body:?}: {sideways}");
        }
    }

    #[test]
    fn of_earth_is_what_new_makes_in_gcrs() {
        let epoch = Epoch::from_gregorian(2024, 3, 20, 12, 0, 0.0);
        let at = Vector3::new(4000.0, -3000.0, 5000.0);
        let new: ZonalGravity<Gcrs> = ZonalGravity::new(MU_E, R_E, J2_E, Some(J3_E), Some(J4_E));
        let of_body = ZonalGravity::of_body(KnownBody::Earth).unwrap();
        assert_eq!(
            of_body.acceleration(&at, &epoch),
            new.acceleration(&at, &epoch)
        );
    }

    #[test]
    #[should_panic(expected = "needs an absolute epoch")]
    fn of_body_without_an_epoch_is_refused() {
        let zonal = ZonalGravity::of_body(KnownBody::Moon).unwrap();
        let state =
            OrbitalState::<Gcrs>::new_in_frame(Vector3::new(2000.0, 0.0, 0.0), Vector3::y());
        Model::<OrbitalState<Gcrs>>::eval(&zonal, 0.0, &state, None);
    }

    #[test]
    fn a_body_without_j2_has_none() {
        for body in [KnownBody::Sun, KnownBody::Venus, KnownBody::Neptune] {
            assert!(ZonalGravity::of_body(body).is_none(), "{body:?}");
        }
    }

    /// The `Model` impl wires `acceleration` into `ExternalLoads`.
    #[test]
    fn model_eval_matches_acceleration() {
        let zg = zonal(None, None);
        let state = OrbitalState::new(
            Vector3::new(6778.0, 100.0, 200.0),
            Vector3::new(0.0, 7.5, 0.0),
        );
        let loads = Model::<OrbitalState>::eval(&zg, 0.0, &state, None);
        let a = zg.acceleration(state.position(), &Epoch::from_jd(2451545.0));
        assert_eq!(loads.acceleration_inertial.into_inner(), a);
    }

    proptest! {
        /// Property generalization of the characterization test: for `SimpleEci`
        /// (pole = +Z), `ZonalGravity`'s `A·r + B·p̂` form equals the component-form
        /// textbook reference at *any* position, for every J2/J3/J4 variant.
        /// Bounded in absolute terms scaled by the (non-vanishing) point-mass
        /// acceleration `μ/r²`, so the J2 zero-crossing geometry (where the zonal
        /// term itself vanishes) doesn't blow up a relative error.
        #[test]
        fn zonal_gravity_matches_textbook_over_random_positions(
            x in -60000.0f64..60000.0,
            y in -60000.0f64..60000.0,
            z in -60000.0f64..60000.0,
            j3_on in any::<bool>(),
            j4_on in any::<bool>(),
        ) {
            let r = Vector3::new(x, y, z);
            prop_assume!(r.norm() > 100.0); // skip near-origin (formula is singular at r=0)

            let j3 = j3_on.then_some(J3_E);
            let j4 = j4_on.then_some(J4_E);
            let zg = zonal(j3, j4);

            let epoch = Epoch::from_gregorian(2024, 3, 20, 12, 0, 0.0); // ignored: SimpleEci pole = +Z
            let a_ref = textbook_zonal_plus_z(j3, j4, &r);
            let a_new = zg.acceleration(&r, &epoch);

            let pm = MU_E / r.norm_squared(); // point-mass acceleration magnitude
            let diff = (a_new - a_ref).norm();
            prop_assert!(
                diff <= 1e-9 * pm,
                "diff {diff:e} exceeds 1e-9·|pm| ({:e}) at {r:?}",
                1e-9 * pm
            );
        }
    }
}
