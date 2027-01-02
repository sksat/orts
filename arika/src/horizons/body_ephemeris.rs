//! Horizons tables of several bodies as one [`BodyEphemeris`].

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use super::HorizonsTable;
use crate::body::KnownBody;
use crate::ephemeris::{BodyEphemeris, EphemerisUnavailable};
use crate::epoch::{Epoch, Tdb};
use crate::frame::{self, Vec3};

/// Positions and velocities of bodies out of one [`HorizonsTable`] each.
///
/// The tables need not share an origin. With the Moon from Earth and Earth from
/// the Sun, it also has the Moon from the Sun, and Earth from the Moon.
///
/// Both come from the cubic between two samples, so the samples have to be dense
/// next to the shortest period in the motion. Jupiter goes around the Sun in 12
/// years but is swung about by its moons within days: off a sample every 10 days
/// it was wrong by up to 430 km and 2.6 m/s.
#[derive(Debug, Clone, Default)]
pub struct HorizonsEphemeris {
    links: Vec<Link>,
}

/// A body and the one its table has at the origin.
#[derive(Debug, Clone)]
struct Link {
    body: KnownBody,
    center: KnownBody,
    table: HorizonsTable,
}

/// A table that [`HorizonsEphemeris::with_body`] does not take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HorizonsEphemerisError {
    /// The header names another body than the one the table was given for. The
    /// centre of mass of Jupiter and its moons (`5`) is not Jupiter (`599`).
    WrongBody { expected: KnownBody, found: String },
    /// The origin is a place on the body and not its centre.
    NotBodyCenter { center: KnownBody, site: String },
    /// The position of `body` already follows from the other tables, or it is
    /// the centre itself.
    AlreadyKnown { body: KnownBody, center: KnownBody },
    /// `body` already has a table, from another centre.
    SecondTable { body: KnownBody },
}

impl fmt::Display for HorizonsEphemerisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongBody { expected, found } => write!(
                f,
                "the Horizons table is of body {found}, not of {} ({})",
                expected.properties().name,
                ids(*expected)[0]
            ),
            Self::NotBodyCenter { center, site } => write!(
                f,
                "the Horizons table is from {site:?}, not from the centre of {}",
                center.properties().name
            ),
            Self::AlreadyKnown { body, center } => write!(
                f,
                "{} relative to {} already follows from the other tables",
                body.properties().name,
                center.properties().name
            ),
            Self::SecondTable { body } => {
                write!(f, "{} already has a table", body.properties().name)
            }
        }
    }
}

impl core::error::Error for HorizonsEphemerisError {}

/// What Horizons calls a body. The barycentre of a planet and its moons is the
/// planet only where there are none, or none that move it by a metre.
fn ids(body: KnownBody) -> &'static [&'static str] {
    match body {
        KnownBody::Sun => &["10"],
        KnownBody::Mercury => &["199", "1"],
        KnownBody::Venus => &["299", "2"],
        KnownBody::Earth => &["399"],
        KnownBody::Moon => &["301"],
        KnownBody::Mars => &["499", "4"],
        KnownBody::Jupiter => &["599"],
        KnownBody::Saturn => &["699"],
        KnownBody::Uranus => &["799"],
        KnownBody::Neptune => &["899"],
    }
}

fn check_id(expected: KnownBody, found: &Option<String>) -> Result<(), HorizonsEphemerisError> {
    match found {
        Some(found) if !ids(expected).contains(&found.as_str()) => {
            Err(HorizonsEphemerisError::WrongBody {
                expected,
                found: found.to_string(),
            })
        }
        _ => Ok(()),
    }
}

impl HorizonsEphemeris {
    /// One without any table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the table of `body` with `center` at its origin.
    ///
    /// Fails where the header of the table names other bodies. A table without a
    /// header is taken to be what the caller says. Fails as well where the
    /// tables would say where a body is in two ways.
    pub fn with_body(
        mut self,
        body: KnownBody,
        center: KnownBody,
        table: HorizonsTable,
    ) -> Result<Self, HorizonsEphemerisError> {
        check_id(body, &table.header.target)?;
        check_id(center, &table.header.center)?;
        if let Some(site) = &table.header.site {
            return Err(HorizonsEphemerisError::NotBodyCenter {
                center,
                site: site.to_string(),
            });
        }
        if self.root(body) == self.root(center) {
            return Err(HorizonsEphemerisError::AlreadyKnown { body, center });
        }
        if self.link(body).is_some() {
            return Err(HorizonsEphemerisError::SecondTable { body });
        }
        self.links.push(Link {
            body,
            center,
            table,
        });
        Ok(self)
    }

    fn link(&self, body: KnownBody) -> Option<&Link> {
        self.links.iter().find(|link| link.body == body)
    }

    /// The tables from `body` to the centre of its centre, and so on.
    /// `with_body` lets none of them lead back.
    fn links_from(&self, body: KnownBody) -> impl Iterator<Item = &Link> {
        core::iter::successors(self.link(body), |link| self.link(link.center))
    }

    fn root(&self, body: KnownBody) -> KnownBody {
        self.links_from(body)
            .last()
            .map_or(body, |link| link.center)
    }

    /// Position \[km\] and velocity \[km/s\] of `body` relative to
    /// `central_body`.
    fn state(
        &self,
        body: KnownBody,
        central_body: KnownBody,
        epoch: &Epoch<Tdb>,
    ) -> Result<[Vec3<frame::Gcrs>; 2], EphemerisUnavailable> {
        let unavailable = EphemerisUnavailable { body, central_body };
        // The first body on the way up from the one that is also on the way up
        // from the other. Going further would ask for tables that cancel out.
        let passes = |from: KnownBody, at: KnownBody| {
            from == at || self.links_from(from).any(|link| link.center == at)
        };
        let meet = core::iter::once(body)
            .chain(self.links_from(body).map(|link| link.center))
            .find(|at| passes(central_body, *at))
            .ok_or(unavailable)?;
        let to_meet = |from: KnownBody| {
            self.links_from(from)
                .take_while(|link| link.body != meet)
                .try_fold([Vec3::zeros(); 2], |[position, velocity], link| {
                    let sample = link.table.interpolate(epoch).ok_or(unavailable)?;
                    Ok([
                        position + Vec3::from_raw(sample.position),
                        velocity + Vec3::from_raw(sample.velocity),
                    ])
                })
        };
        let [position, velocity] = to_meet(body)?;
        let [origin, origin_velocity] = to_meet(central_body)?;
        Ok([position - origin, velocity - origin_velocity])
    }
}

impl BodyEphemeris for HorizonsEphemeris {
    fn position(
        &self,
        body: KnownBody,
        central_body: KnownBody,
        epoch: &Epoch<Tdb>,
    ) -> Result<Vec3<frame::Gcrs>, EphemerisUnavailable> {
        self.state(body, central_body, epoch)
            .map(|[position, _]| position)
    }

    fn velocity(
        &self,
        body: KnownBody,
        central_body: KnownBody,
        epoch: &Epoch<Tdb>,
    ) -> Result<Vec3<frame::Gcrs>, EphemerisUnavailable> {
        self.state(body, central_body, epoch)
            .map(|[_, velocity]| velocity)
    }
}
