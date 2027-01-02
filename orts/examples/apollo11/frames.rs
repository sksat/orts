//! Between the numbers in NASA's reports and states to propagate.
//!
//! States are in GCRS axes, relative to Earth's or the Moon's centre. The
//! ephemeris is in GCRS, and the reports give positions in body-fixed
//! coordinates of 1969: taking those for GCRS would turn the trajectory by the
//! 30 years of precession up to J2000, 0.4°, or about 2,900 km at the Moon.

use arika::body::KnownBody;
use arika::earth::Geodetic;
use arika::earth::eop::{GcrsEopStorage, NutationCorrections, PolarMotion, Ut1Offset};
use arika::earth::transform::{EarthFixedTransform, EarthOrientation, EarthRotationPole};
use arika::epoch::Epoch;
use arika::frame::{Gcrs, Itrs, MeanEquinoxOfDate, Rotation, Vec3};
use arika::moon::{moon_orientation, moon_position_eci};
use nalgebra::{Matrix3, Rotation3, UnitQuaternion, Vector3};
use orts::orbital::OrbitalState;

use crate::nasa::{Checkpoint, LANDING_SITE, LANDING_SITE_RADIUS};

/// UTC at ground elapsed time `get` [s]. Orients Earth.
pub fn utc(get: f64) -> Epoch {
    Epoch::from_gregorian(1969, 7, 16, 13, 32, 0.0).add_si_seconds(get)
}

/// The epoch to evaluate the Sun and Moon ephemerides at.
///
/// TAI − UTC was 7.562 s that day (4.2131700 s + (MJD − 39126) × 0.002592 s,
/// USNO `tai-utc.dat`). arika uses 10 s for all dates before 1972, so this
/// epoch is shifted to come out at the right TDB. The Moon moves 2.4 km in the
/// difference.
pub fn ephemeris_epoch(get: f64) -> Epoch {
    utc(get).add_si_seconds(7.562 - 10.0)
}

/// Earth orientation without corrections: UT1 = UTC, and no polar motion.
///
/// UTC was kept within 0.1 s of UT2 in 1969, which is 1.5″ of rotation.
struct NoCorrections;

impl Ut1Offset for NoCorrections {
    fn dut1(&self, _utc_mjd: f64) -> f64 {
        0.0
    }
}
impl PolarMotion for NoCorrections {
    fn x_pole(&self, _utc_mjd: f64) -> f64 {
        0.0
    }
    fn y_pole(&self, _utc_mjd: f64) -> f64 {
        0.0
    }
}
impl NutationCorrections for NoCorrections {
    fn dx(&self, _utc_mjd: f64) -> f64 {
        0.0
    }
    fn dy(&self, _utc_mjd: f64) -> f64 {
        0.0
    }
}

/// Moon relative to Earth [km].
pub fn moon_position(get: f64) -> Vector3<f64> {
    moon_position_eci(&ephemeris_epoch(get).to_tdb()).into_inner()
}

/// Velocity of the Moon relative to Earth [km/s], by the five-point difference.
///
/// An [`Epoch`] resolves about 40 µs, in which the Moon moves 4 cm. Over a
/// minute that is an error of 1 mm/s, which changes from call to call and moves
/// the arrival at Earth by a kilometre; hence the long interval.
fn moon_velocity(get: f64) -> Vector3<f64> {
    let h = 1800.0;
    let difference = |h: f64| moon_position(get + h) - moon_position(get - h);
    (difference(h) * 8.0 - difference(2.0 * h)) / (12.0 * h)
}

/// The spacecraft at one instant.
#[derive(Debug, Clone)]
pub struct Craft {
    /// The body that `state` is relative to.
    pub body: KnownBody,
    /// Ground elapsed time [s].
    pub get: f64,
    pub state: OrbitalState<Gcrs>,
}

/// Rotation from the body-fixed frame of `body` to GCRS.
fn body_to_gcrs(body: KnownBody, get: f64) -> UnitQuaternion<f64> {
    match body {
        KnownBody::Earth => {
            let eop = GcrsEopStorage::new(NoCorrections);
            Gcrs::fixed_to_inertial(&EarthOrientation::new(utc(get), &eop)).into_inner()
        }
        KnownBody::Moon => moon_orientation(&ephemeris_epoch(get).to_tdb()),
        other => unreachable!("Apollo 11 did not fly near {other:?}"),
    }
}

/// Earth's north.
pub fn earth_pole(get: f64) -> Vector3<f64> {
    Gcrs::earth_pole(&utc(get)).into_inner()
}

/// Up at a latitude and longitude [deg] on the Moon, in its own axes.
fn selenographic([latitude, longitude]: [f64; 2]) -> Vector3<f64> {
    let (sin_lat, cos_lat) = latitude.to_radians().sin_cos();
    let (sin_lon, cos_lon) = longitude.to_radians().sin_cos();
    Vector3::new(cos_lat * cos_lon, cos_lat * sin_lon, sin_lat)
}

/// Up, east and north at `position`. North is that of Earth's equator.
fn local_axes(position: &Vector3<f64>, get: f64) -> [Vector3<f64>; 3] {
    let up = position.normalize();
    let east = earth_pole(get).cross(&up).normalize();
    [up, east, up.cross(&east)]
}

/// Up, along `azimuth` [deg], and to the right of it, at the launch pad at
/// ground elapsed time `get`. Up is a plumb line's: the normal of the ellipsoid.
pub fn pad_axes(pad: &Checkpoint, azimuth: f64, get: f64) -> [Vector3<f64>; 3] {
    let (sin_lat, cos_lat) = pad.latitude.to_radians().sin_cos();
    let (sin_lon, cos_lon) = pad.longitude.to_radians().sin_cos();
    let up = Vector3::new(cos_lat * cos_lon, cos_lat * sin_lon, sin_lat);
    let east = Vector3::new(-sin_lon, cos_lon, 0.0);
    let north = up.cross(&east);
    let (sin, cos) = azimuth.to_radians().sin_cos();
    let to_gcrs = body_to_gcrs(KnownBody::Earth, get);
    [up, east * sin + north * cos, east * cos - north * sin].map(|axis| to_gcrs * axis)
}

impl Craft {
    /// The state that a row of NASA's table describes.
    pub fn at(checkpoint: &Checkpoint) -> Self {
        let Checkpoint { body, get, .. } = *checkpoint;
        let latitude = checkpoint.latitude.to_radians();
        let longitude = checkpoint.longitude.to_radians();
        let altitude = checkpoint.altitude;
        let fixed = match body {
            KnownBody::Earth => Geodetic {
                latitude,
                longitude,
                altitude,
            }
            .to_ecef::<Itrs>()
            .into_inner(),
            _ => {
                let up = selenographic([checkpoint.latitude, checkpoint.longitude]);
                up * (LANDING_SITE_RADIUS + altitude)
            }
        };
        let position = body_to_gcrs(body, get) * fixed;

        let [up, east, north] = local_axes(&position, get);
        let (sin_fpa, cos_fpa) = checkpoint.flight_path_angle.to_radians().sin_cos();
        let (sin_heading, cos_heading) = checkpoint.heading.to_radians().sin_cos();
        let direction = up * sin_fpa + (east * sin_heading + north * cos_heading) * cos_fpa;

        Self {
            body,
            get,
            state: OrbitalState::new_in_frame(position, direction * checkpoint.speed),
        }
    }

    /// This state in the terms of NASA's table.
    pub fn observe(&self) -> Checkpoint {
        let position = self.state.position();
        let velocity = self.state.velocity();
        let fixed = body_to_gcrs(self.body, self.get).inverse() * position;
        let (latitude, longitude, altitude) = match self.body {
            KnownBody::Earth => {
                let geodetic = Vec3::<Itrs>::from_raw(fixed).to_geodetic();
                (geodetic.latitude, geodetic.longitude, geodetic.altitude)
            }
            _ => (
                (fixed.z / fixed.norm()).asin(),
                fixed.y.atan2(fixed.x),
                fixed.norm() - LANDING_SITE_RADIUS,
            ),
        };
        let [up, east, north] = local_axes(position, self.get);
        Checkpoint {
            name: "",
            body: self.body,
            get: self.get,
            latitude: latitude.to_degrees(),
            longitude: longitude.to_degrees(),
            altitude,
            speed: velocity.norm(),
            flight_path_angle: (velocity.dot(&up) / velocity.norm()).asin().to_degrees(),
            heading: velocity.dot(&east).atan2(velocity.dot(&north)).to_degrees(),
        }
    }

    /// The same state relative to `body`.
    pub fn relative_to(&self, body: KnownBody) -> Self {
        let sign = match (self.body, body) {
            (from, to) if from == to => return self.clone(),
            (KnownBody::Earth, _) => -1.0,
            _ => 1.0,
        };
        Self {
            body,
            get: self.get,
            state: OrbitalState::new_in_frame(
                self.state.position() + moon_position(self.get) * sign,
                self.state.velocity() + moon_velocity(self.get) * sign,
            ),
        }
    }

    /// Distance to the Moon's centre [km].
    pub fn distance_to_moon(&self) -> f64 {
        match self.body {
            KnownBody::Moon => self.state.position().norm(),
            _ => (self.state.position() - moon_position(self.get)).norm(),
        }
    }

    /// `t` seconds later, in `state`.
    pub fn later(&self, t: f64, state: &OrbitalState<Gcrs>) -> Self {
        Self {
            body: self.body,
            get: self.get + t,
            state: state.clone(),
        }
    }
}

/// The platform that the guidance measures attitudes against, as it is aligned
/// for lunar orbit: x is up at the landing site at the time of `orbit`, and z is
/// forward in its plane. (The crew's "landing
/// site" and "lift-off" REFSMMAT.)
///
/// From its axes to GCRS.
pub fn platform(orbit: &Craft) -> UnitQuaternion<f64> {
    let momentum = orbit.state.position().cross(orbit.state.velocity());
    let x = body_to_gcrs(KnownBody::Moon, orbit.get) * selenographic(LANDING_SITE);
    let z = momentum.cross(&x).normalize();
    let axes = Matrix3::from_columns(&[x, z.cross(&x), z]);
    UnitQuaternion::from_rotation_matrix(&Rotation3::from_matrix_unchecked(axes))
}

/// The angles of the platform's gimbals [deg], roll, pitch and yaw, at an
/// attitude. Both are to GCRS.
///
/// The body turns from the platform by the pitch about y, then by the yaw about
/// its own z, then by the roll about its own x.
pub fn platform_angles(attitude: &UnitQuaternion<f64>, platform: &UnitQuaternion<f64>) -> [f64; 3] {
    let [x, y, z] = [Vector3::x(), Vector3::y(), Vector3::z()]
        .map(|axis| platform.inverse() * (attitude * axis));
    [(-z.y).atan2(y.y), (-x.z).atan2(x.x), x.y.asin()].map(f64::to_degrees)
}

/// The attitude at the angles of the platform's gimbals: the other way round of
/// [`platform_angles`].
pub fn attitude_at(
    [roll, pitch, yaw]: [f64; 3],
    platform: &UnitQuaternion<f64>,
) -> UnitQuaternion<f64> {
    let about = |axis, angle: f64| UnitQuaternion::from_axis_angle(&axis, angle.to_radians());
    platform
        * about(Vector3::y_axis(), pitch)
        * about(Vector3::z_axis(), yaw)
        * about(Vector3::x_axis(), roll)
}

/// A vector in GCRS axes along those of the mean equator and equinox of 1970.0,
/// which the guidance computer used.
pub fn axes_of_1970(v: &Vector3<f64>) -> Vector3<f64> {
    let epoch = Epoch::from_gregorian(1970, 1, 1, 0, 0, 0.0).to_tt();
    Rotation::<Gcrs, MeanEquinoxOfDate>::iau1976_precession(&epoch)
        .transform(&Vec3::from_raw(*v))
        .into_inner()
}

/// Difference between two angles [deg], across the ±180° seam.
pub fn angle_difference(a: f64, b: f64) -> f64 {
    (a - b + 540.0).rem_euclid(360.0) - 180.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flight::coast;

    /// Turning by one angle at a time shows which axis and which way it is.
    #[test]
    fn platform_angles_are_the_turns_from_the_platform() {
        let platform = UnitQuaternion::from_euler_angles(0.3, -0.8, 2.0);
        let about = |axis, angle: f64| UnitQuaternion::from_axis_angle(&axis, angle.to_radians());
        let [x, y, z] = [Vector3::x_axis(), Vector3::y_axis(), Vector3::z_axis()];
        let attitude = platform * about(y, 130.0) * about(z, -20.0) * about(x, 75.0);
        let angles = platform_angles(&attitude, &platform);
        for (angle, expected) in angles.into_iter().zip([75.0, 130.0, -20.0]) {
            assert!((angle - expected).abs() < 1e-9, "{angles:?}");
        }
        assert!(attitude_at([75.0, 130.0, -20.0], &platform).angle_to(&attitude) < 1e-9);
    }
    use crate::nasa;

    #[test]
    fn a_checkpoint_survives_the_round_trip() {
        for point in [nasa::TLI, nasa::LOI1_IGNITION, nasa::ENTRY_INTERFACE] {
            let back = Craft::at(&point).observe();
            assert!((back.latitude - point.latitude).abs() < 1e-9, "{back:?}");
            assert!((back.longitude - point.longitude).abs() < 1e-9, "{back:?}");
            assert!((back.altitude - point.altitude).abs() < 1e-5, "{back:?}");
            assert!((back.speed - point.speed).abs() < 1e-6, "{back:?}");
            assert!((back.heading - point.heading).abs() < 1e-9, "{back:?}");
            let angle = back.flight_path_angle - point.flight_path_angle;
            assert!(angle.abs() < 1e-9, "{back:?}");
        }
    }

    /// The round trip above holds for any pole and any orientation of the
    /// bodies, as it uses the same ones both ways. What tells is a coast from
    /// one published state to the next one: 15 hours from the Moon out to
    /// 313,000 km from Earth, with nothing solved for.
    #[test]
    fn lunar_headings_are_measured_from_earths_north() {
        let arrival = coast(&Craft::at(&nasa::TEI_CUTOFF), nasa::MCC5_IGNITION.get)
            .relative_to(KnownBody::Earth)
            .observe();
        let latitude = arrival.latitude - nasa::MCC5_IGNITION.latitude;
        let longitude = angle_difference(arrival.longitude, nasa::MCC5_IGNITION.longitude);
        // With the Moon's own north the latitude is 3.6° off.
        assert!(latitude.abs() < 0.05, "latitude off by {latitude:.3}°");
        assert!(longitude.abs() < 0.05, "longitude off by {longitude:.3}°");
    }

    /// 22 hours without a burn, from one published state to the next. This
    /// ties down the orientation of Earth and the time of day.
    #[test]
    fn earth_states_are_consistent_with_each_other() {
        let point = nasa::MCC2_IGNITION;
        let arrival = coast(&Craft::at(&nasa::SEPARATION_CUTOFF), point.get).observe();
        let latitude = arrival.latitude - point.latitude;
        let longitude = angle_difference(arrival.longitude, point.longitude);
        let altitude = arrival.altitude - point.altitude;
        let speed = arrival.speed - point.speed;
        assert!(latitude.abs() < 0.02, "latitude off by {latitude:.3}°");
        assert!(longitude.abs() < 0.02, "longitude off by {longitude:.3}°");
        assert!(altitude.abs() < 28.0, "altitude off by {altitude:.1} km");
        assert!(speed.abs() < 3e-4, "speed off by {speed:.5} km/s");
    }
}
