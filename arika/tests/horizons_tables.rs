//! Tables out of JPL Horizons (DE441), read and joined, against what Horizons
//! gives for the same bodies at an instant between their rows.
//!
//! The tables are `tests/fixtures/horizons_*.txt`: `EPHEM_TYPE=VECTORS`,
//! `VEC_TABLE=2`, `REF_PLANE=FRAME`, across the leap second at the end of 2016.

#![cfg(feature = "alloc")]

use arika::body::KnownBody::{Earth, Jupiter, Mars, Moon, Sun};
use arika::ephemeris::{BodyEphemeris, EphemerisUnavailable};
use arika::epoch::{Epoch, Tdb};
use arika::horizons::{HorizonsEphemeris, HorizonsEphemerisError, HorizonsError, HorizonsTable};
use nalgebra::Vector3;

const MOON_UT: &str = include_str!("fixtures/horizons_moon_earth_ut.txt");
const MOON_TDB: &str = include_str!("fixtures/horizons_moon_earth_tdb.txt");
const EARTH_TDB: &str = include_str!("fixtures/horizons_earth_sun_tdb.txt");

fn table(text: &str) -> HorizonsTable {
    HorizonsTable::parse_csv(text).unwrap()
}

fn joined() -> HorizonsEphemeris {
    HorizonsEphemeris::new()
        .with_body(Moon, Earth, table(MOON_TDB))
        .and_then(|e| e.with_body(Earth, Sun, table(EARTH_TDB)))
        .unwrap()
}

/// 2016-12-31 21:00 TDB, half-way between two rows.
fn between_rows() -> Epoch<Tdb> {
    Epoch::from_jd_tdb(2457754.375)
}

fn moon_from_earth() -> [Vector3<f64>; 2] {
    [
        Vector3::new(
            2.516820760724537e5,
            -2.808069224225809e5,
            -1.060500460350441e5,
        ),
        Vector3::new(
            7.4511846438179e-1,
            6.493828733740918e-1,
            1.911421310902859e-1,
        ),
    ]
}

fn moon_from_sun() -> [Vector3<f64>; 2] {
    [
        Vector3::new(
            -2.62964287581487e7,
            1.324720054374771e8,
            5.744334008496664e7,
        ),
        Vector3::new(
            -2.90488548064238e1,
            -4.392386588551606e0,
            -1.993252438837692e0,
        ),
    ]
}

/// Within 30 m and 1 mm/s: what the cubic leaves of a row every 6 hours.
fn assert_close(found: [Vector3<f64>; 2], published: [Vector3<f64>; 2]) {
    let [dr, dv] = [0, 1].map(|i| (found[i] - published[i]).norm());
    assert!(dr < 0.03 && dv < 1e-6, "off by {dr} km, {dv} km/s");
}

/// The scale comes from the column. Read as UTC, the `JDTDB` table would have
/// the Moon 69 km away. TT is within 2 ms of TDB, so the same rows serve for it.
/// The `JDUT` table is a second longer than its dates say.
#[test]
fn both_time_scales_give_the_moon_at_the_same_instant() {
    let tt = MOON_TDB.replace("JDTDB,", "JDTT ,");
    for text in [MOON_TDB, &tt, MOON_UT] {
        let sample = table(text).interpolate(&between_rows()).unwrap();
        assert_close([sample.position, sample.velocity], moon_from_earth());
    }
}

#[test]
fn a_header_that_says_otherwise_is_refused() {
    for (says, instead, field) in [
        (": ICRF", ": Ecliptic of J2000.0", "reference frame"),
        (": KM-S", ": AU-D", "units"),
        (": GEOMETRIC", ": LT CORRECTED", "output type"),
        ("JDTDB,", "JDCT ,", "time scale"),
        (" VX,", " LT,", "set of columns"),
    ] {
        assert_eq!(MOON_TDB.matches(says).count(), 1, "{says}");
        match HorizonsTable::parse_csv(&MOON_TDB.replace(says, instead)) {
            Err(HorizonsError::UnsupportedHeader { field: found, .. }) => assert_eq!(found, field),
            other => panic!("{instead}: {other:?}"),
        }
    }
}

#[test]
fn a_header_that_leaves_something_out_is_refused() {
    for (label, field) in [
        ("JDTDB", "time scale"),
        ("Output units", "units"),
        ("Output type", "output type"),
        ("Reference frame", "reference frame"),
    ] {
        let lines = MOON_TDB.lines().filter(|line| !line.contains(label));
        let without: String = lines.flat_map(|line| [line, "\n"]).collect();
        match HorizonsTable::parse_csv(&without) {
            Err(HorizonsError::UnsupportedHeader { field: found, .. }) => assert_eq!(found, field),
            other => panic!("{label}: {other:?}"),
        }
    }
}

#[test]
fn tables_with_different_origins_join() {
    let ephemeris = joined();
    let at = between_rows();
    let state = |body, center| {
        [
            ephemeris.position(body, center, &at).unwrap().into_inner(),
            ephemeris.velocity(body, center, &at).unwrap().into_inner(),
        ]
    };
    assert_close(state(Moon, Sun), moon_from_sun());
    assert_close(state(Sun, Moon), moon_from_sun().map(|v| -v));
    assert_close(state(Earth, Moon), moon_from_earth().map(|v| -v));
    assert_close(
        state(Earth, Sun),
        [0, 1].map(|i| moon_from_sun()[i] - moon_from_earth()[i]),
    );
    assert_eq!(state(Moon, Moon), [Vector3::zeros(); 2]);
}

#[test]
fn what_no_table_says_is_unavailable() {
    let ephemeris = joined();
    let unavailable = |body, central_body| Err(EphemerisUnavailable { body, central_body });
    assert_eq!(
        ephemeris.position(Mars, Sun, &between_rows()),
        unavailable(Mars, Sun)
    );

    // Past the rows of the Moon, but not of Earth.
    let later = Epoch::from_jd_tdb(2457754.9);
    assert_eq!(
        ephemeris.position(Moon, Sun, &later),
        unavailable(Moon, Sun)
    );
    assert_eq!(
        ephemeris.velocity(Moon, Sun, &later),
        unavailable(Moon, Sun)
    );
    assert!(ephemeris.position(Earth, Sun, &later).is_ok());
}

/// From Mars to the Moon goes by Earth, which both tables have at the origin.
/// That the Sun's table ends before is no matter.
#[test]
fn only_the_tables_in_between_are_asked() {
    let still = |x: f64, from: f64, to: f64| {
        let row = |jd: f64| format!("{jd}, A.D., {x}, 0, 0, 0, 0, 0,\n");
        table(&format!("$$SOE\n{}{}$$EOE\n", row(from), row(to)))
    };
    let ephemeris = HorizonsEphemeris::new()
        .with_body(Moon, Earth, table(MOON_TDB))
        .and_then(|e| e.with_body(Mars, Earth, still(1.0e8, 2457754.0, 2457755.0)))
        .and_then(|e| e.with_body(Earth, Sun, still(1.5e8, 2457753.0, 2457754.0)))
        .unwrap();
    let from_mars = ephemeris.position(Moon, Mars, &between_rows()).unwrap();
    let expected = moon_from_earth()[0] - Vector3::new(1.0e8, 0.0, 0.0);
    assert!((from_mars.into_inner() - expected).norm() < 0.03);
    assert!(ephemeris.position(Moon, Sun, &between_rows()).is_err());
}

#[test]
fn a_table_of_another_body_is_refused() {
    let new = HorizonsEphemeris::new;
    let wrong = |expected, found: &str| {
        Some(HorizonsEphemerisError::WrongBody {
            expected,
            found: found.into(),
        })
    };
    let refused = |body, center, text: &str| new().with_body(body, center, table(text)).err();
    assert_eq!(refused(Mars, Earth, MOON_TDB), wrong(Mars, "301"));
    assert_eq!(refused(Moon, Sun, MOON_TDB), wrong(Sun, "399"));

    let nameless = MOON_TDB.replace("Moon (301)", "Moon");
    assert_eq!(refused(Moon, Earth, &nameless), wrong(Moon, "Moon"));

    let barycenter = EARTH_TDB.replace("Earth (399)", "Jupiter Barycenter (5)");
    assert_eq!(refused(Jupiter, Sun, &barycenter), wrong(Jupiter, "5"));

    let site = MOON_TDB.replace("BODY CENTER", "Goldstone");
    assert_eq!(
        refused(Moon, Earth, &site),
        Some(HorizonsEphemerisError::NotBodyCenter {
            center: Earth,
            site: "Goldstone".into(),
        })
    );
}

#[test]
fn a_second_way_to_a_body_is_refused() {
    let bare = |text: &str| table(&text[text.find("$$SOE").unwrap()..]);
    let again = |body, center| joined().with_body(body, center, bare(MOON_TDB)).err();
    for (body, center) in [(Moon, Sun), (Sun, Moon), (Earth, Moon), (Mars, Mars)] {
        assert_eq!(
            again(body, center),
            Some(HorizonsEphemerisError::AlreadyKnown { body, center })
        );
    }
    assert_eq!(
        again(Moon, Mars),
        Some(HorizonsEphemerisError::SecondTable { body: Moon })
    );
    assert!(again(Sun, Mars).is_none());
}
