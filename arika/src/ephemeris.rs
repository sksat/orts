//! Where celestial bodies are relative to one another.
//!
//! [`BodyEphemeris`] is the one source that a change of central body takes both
//! the position and the velocity from. [`AnalyticalEphemeris`] puts the series
//! of [`crate::sun`], [`crate::moon`] and [`crate::planets`] behind it.

use crate::body::KnownBody;
use crate::epoch::{Epoch, Tdb};
use crate::frame::{self, Vec3};
use crate::moon::moon_position_eci;
use crate::sun::sun_position_from_body;

/// There is no position of one body relative to another: the ephemeris does not
/// hold one of the two, or the epoch is outside the time it spans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EphemerisUnavailable {
    /// The body whose position was asked for.
    pub body: KnownBody,
    /// The body it was to be relative to.
    pub central_body: KnownBody,
}

impl core::fmt::Display for EphemerisUnavailable {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "the ephemeris has no position of {} relative to {} at this epoch",
            self.body.properties().name,
            self.central_body.properties().name
        )
    }
}

impl core::error::Error for EphemerisUnavailable {}

/// Positions and velocities of celestial bodies relative to one another, in
/// GCRS axes. The origin is the central body asked for, not Earth.
///
/// `horizons::HorizonsEphemeris` has them out of JPL's tables. Implement this to
/// supply them from elsewhere, such as a SPICE kernel.
pub trait BodyEphemeris: Send + Sync {
    /// Position of `body` relative to `central_body` \[km\]: the geometric one,
    /// without light time or aberration.
    fn position(
        &self,
        body: KnownBody,
        central_body: KnownBody,
        epoch: &Epoch<Tdb>,
    ) -> Result<Vec3<frame::Gcrs>, EphemerisUnavailable>;

    /// Velocity of `body` relative to `central_body` \[km/s\].
    ///
    /// By default the five-point difference of [`position`](Self::position)
    /// over an hour either way, which therefore has to be available that far
    /// around `epoch`. Override it where the source has velocities of its own.
    ///
    /// The step is this long because the series take a Julian Date in one `f64`,
    /// which resolves 40 µs. The Moon moves 4 cm in that, and a difference over
    /// ±1 s is off by up to 16 mm/s. Over this step it is within 0.1 mm/s.
    fn velocity(
        &self,
        body: KnownBody,
        central_body: KnownBody,
        epoch: &Epoch<Tdb>,
    ) -> Result<Vec3<frame::Gcrs>, EphemerisUnavailable> {
        const STEP: f64 = 1800.0;
        let utc = epoch.to_tt().to_tai().to_utc();
        let at = |dt: f64| self.position(body, central_body, &utc.add_si_seconds(dt).to_tdb());
        let near = at(STEP)? - at(-STEP)?;
        let far = at(2.0 * STEP)? - at(-2.0 * STEP)?;
        Ok((near * 8.0 - far) / (12.0 * STEP))
    }
}

/// The analytical series of this crate: Meeus for the Sun and the Moon, and
/// Standish's elements for Mercury to Saturn. Uranus and Neptune are
/// unavailable.
///
/// Good for the Moon: on one day in 2022 it was 5 km and 3 cm/s from JPL's
/// DE441. Less so for the rest: the Sun from Earth was off by 17,000 km and
/// 13 m/s that day, and Jupiter from the Sun by 980,000 km and 13 m/s on one in
/// 2007, which is too much for a flyby: take `horizons::HorizonsEphemeris` there.
#[derive(Debug, Default, Clone, Copy)]
pub struct AnalyticalEphemeris;

impl BodyEphemeris for AnalyticalEphemeris {
    fn position(
        &self,
        body: KnownBody,
        central_body: KnownBody,
        epoch: &Epoch<Tdb>,
    ) -> Result<Vec3<frame::Gcrs>, EphemerisUnavailable> {
        // Through the Sun these two would lose digits to its distance.
        match (body, central_body) {
            (KnownBody::Moon, KnownBody::Earth) => return Ok(moon_position_eci(epoch)),
            (KnownBody::Earth, KnownBody::Moon) => return Ok(-moon_position_eci(epoch)),
            _ => {}
        }
        let to_sun = |from: KnownBody| match from {
            KnownBody::Sun => Ok(Vec3::zeros()),
            from => sun_position_from_body(from, epoch)
                .map_err(|_| EphemerisUnavailable { body, central_body }),
        };
        Ok(to_sun(central_body)? - to_sun(body)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nalgebra::Vector3;

    /// States that JPL Horizons gives (DE441; ICRF axes, geometric), at TDB
    /// Julian dates: position [km] and velocity [km/s].
    struct Published {
        body: KnownBody,
        central_body: KnownBody,
        jd_tdb: f64,
        position: Vector3<f64>,
        velocity: Vector3<f64>,
        /// How far the series may be off, as a fraction of each.
        within: [f64; 2],
    }

    fn published() -> [Published; 3] {
        [
            Published {
                body: KnownBody::Moon,
                central_body: KnownBody::Earth,
                jd_tdb: 2459904.5,
                position: Vector3::new(
                    -3.571525728656412E+05,
                    -1.241766886289185E+05,
                    -3.881609272531757E+04,
                ),
                velocity: Vector3::new(
                    4.099740446629247E-01,
                    -8.331649166495954E-01,
                    -4.588269531342592E-01,
                ),
                within: [2e-5, 4e-5],
            },
            Published {
                body: KnownBody::Sun,
                central_body: KnownBody::Earth,
                jd_tdb: 2459904.5,
                position: Vector3::new(
                    -7.760990804917160E+07,
                    -1.154189216452329E+08,
                    -5.003251556549419E+07,
                ),
                velocity: Vector3::new(
                    2.584102479919673E+01,
                    -1.425683144964796E+01,
                    -6.181546816598844E+00,
                ),
                within: [2e-4, 5e-4],
            },
            Published {
                body: KnownBody::Jupiter,
                central_body: KnownBody::Sun,
                jd_tdb: 2454159.5,
                position: Vector3::new(
                    -3.117407398217251E+08,
                    -6.801520767994392E+08,
                    -2.839441425574594E+08,
                ),
                velocity: Vector3::new(
                    1.188073881871874E+01,
                    -4.012659894148379E+00,
                    -2.009313548942031E+00,
                ),
                within: [2e-3, 2e-3],
            },
        ]
    }

    /// Against JPL, both ways round. A sign the wrong way round would be off by
    /// twice the distance.
    #[test]
    fn analytical_states_agree_with_jpl() {
        for published in published() {
            let Published {
                body, central_body, ..
            } = published;
            let epoch = Epoch::from_jd_tdb(published.jd_tdb);
            for (sign, body, central_body) in
                [(1.0, body, central_body), (-1.0, central_body, body)]
            {
                let position = AnalyticalEphemeris
                    .position(body, central_body, &epoch)
                    .unwrap();
                let velocity = AnalyticalEphemeris
                    .velocity(body, central_body, &epoch)
                    .unwrap();
                let off = (position.into_inner() * sign - published.position).norm()
                    / published.position.norm();
                let speed_off = (velocity.into_inner() * sign - published.velocity).norm()
                    / published.velocity.norm();
                let [allowed, allowed_speed] = published.within;
                let what = format!("{body:?} from {central_body:?}: {off:.2e}, {speed_off:.2e}");
                assert!(off < allowed && speed_off < allowed_speed, "{what}");
            }
        }
    }
    /// Over one second the Moon's velocity changes by what it falls towards
    /// Earth in it, 3 mm/s. Taken over ±1 s, the velocity jumps by more.
    #[test]
    fn the_velocity_is_smooth() {
        let start = Epoch::from_gregorian(2022, 11, 21, 0, 0, 0.0);
        let [position, velocity] = [
            AnalyticalEphemeris::position,
            <AnalyticalEphemeris as BodyEphemeris>::velocity,
        ]
        .map(|state| {
            move |t: f64| {
                let epoch = start.add_si_seconds(t).to_tdb();
                state(
                    &AnalyticalEphemeris,
                    KnownBody::Moon,
                    KnownBody::Earth,
                    &epoch,
                )
                .unwrap()
                .into_inner()
            }
        });
        for t in (0..50).map(|k| f64::from(k) * 12_345.678) {
            let r = position(t);
            let fall = r * (-(crate::earth::MU + crate::moon::MU) / r.norm().powi(3));
            let off = (velocity(t + 1.0) - velocity(t) - fall).norm();
            assert!(off < 2e-7, "{:.2} mm/s", off * 1e6);
        }
    }

    #[test]
    fn a_body_without_a_series_is_an_error() {
        let epoch = Epoch::j2000().to_tdb();
        for (body, central_body) in [
            (KnownBody::Uranus, KnownBody::Sun),
            (KnownBody::Sun, KnownBody::Uranus),
        ] {
            let expected = EphemerisUnavailable { body, central_body };
            let position = AnalyticalEphemeris.position(body, central_body, &epoch);
            assert_eq!(position.unwrap_err(), expected);
            let velocity = AnalyticalEphemeris.velocity(body, central_body, &epoch);
            assert_eq!(velocity.unwrap_err(), expected);
        }
    }
}
