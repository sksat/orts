//! What NASA published about the flight.
//!
//! The numbers are written in the units of the reports, so that they can be held
//! against them, and converted right here: everything that comes out is in km,
//! km/s and kg.
//!
//! Sources:
//!
//! - **MR**: *Apollo 11 Mission Report*, NASA SP-238 / MSC-00171.
//!   Table 7-II (states), 7-III, 7-V and 7-VI (what each manoeuvre resulted
//!   in), 7-VII (entry interface), 8.6-II (the service propulsion engine's
//!   burns), A-I (mass properties).
//!   <https://ntrs.nasa.gov/citations/19710015566>
//! - **DB**: *CSM/LM Spacecraft Operational Data Book*, volume I, revision 3,
//!   SNA-8-D-027 (how the service propulsion engine is mounted, the service
//!   module's jets).
//!   <https://www.ibiblio.org/apollo/Documents/CSM_Data_Book_Part_I_Rev_3_Partial.pdf>
//! - **GSOP**: *Guidance System Operations Plan for Manned CM Earth Orbital and
//!   Lunar Missions Using Program Colossus*, section 3, MIT R-577 (the digital
//!   autopilot). <https://ibiblio.org/apollo/NARA-SW/R-577-sec3-rev3.pdf>
//! - **ABN**: *Apollo by the Numbers*, NASA SP-4029 (orbit insertion, masses).
//!   <https://www.nasa.gov/wp-content/uploads/2023/04/sp-4029.pdf>
//! - **FER**: *Saturn V Launch Vehicle Flight Evaluation Report AS-506*,
//!   MPR-SAT-FE-69-9 (thrust, mass and attitude on the way to orbit, S-IVB
//!   venting).
//!   <https://ibiblio.org/apollo/Documents/lvfea-AS506-Apollo11.pdf>
//! - **PAD**: the burn data read up to the crew before each manoeuvre, from the
//!   *Apollo Flight Journal*. <https://apollojournals.org/afj/ap11fj/>
//!
//! Times are ground elapsed time (GET): seconds after range zero,
//! 1969-07-16 13:32:00 UTC.

use arika::body::KnownBody;
use arika::earth::ellipsoid::{WGS84_A, WGS84_E2};

/// Ground elapsed time [s] from the `hhh:mm:ss` the reports print.
pub const fn get(hours: u32, minutes: u32, seconds: f64) -> f64 {
    hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds
}

/// Nautical mile [km]. The reports' "miles" are nautical miles.
const NMI: f64 = 1.852;
/// 1 ft/s [km/s].
const FPS: f64 = 0.3048e-3;
/// 1 ft [nautical miles].
const FOOT: f64 = 0.3048e-3 / NMI;
/// Altitude of the entry interface [nautical miles].
const ENTRY_ALTITUDE: f64 = 400_000.0 * FOOT;
/// Lunar altitudes are measured from the radius of landing site 2: 937.05
/// nautical miles for the targeted point (MR Table 5-IV). [km]
pub const LANDING_SITE_RADIUS: f64 = 937.05 * NMI;
/// Selenographic latitude and longitude of the landing [deg] (MR Table 5-IV).
pub const LANDING_SITE: [f64; 2] = [0.647, 23.505];

/// Position and inertial velocity at one instant, as MR Table 7-II lists them.
#[derive(Debug, Clone, Copy)]
pub struct Checkpoint {
    pub name: &'static str,
    /// The body that the position and the velocity are relative to.
    pub body: KnownBody,
    /// Ground elapsed time [s].
    pub get: f64,
    /// Geodetic for Earth, selenographic for the Moon [deg].
    pub latitude: f64,
    /// East positive [deg].
    pub longitude: f64,
    /// [km]
    pub altitude: f64,
    /// "Space-fixed" (inertial) speed [km/s].
    pub speed: f64,
    /// Above the local horizontal [deg].
    pub flight_path_angle: f64,
    /// East of north [deg]. North is that of Earth's equator, for the Moon too:
    /// `frames::tests::lunar_headings_are_measured_from_earths_north`. NaN where
    /// it was not published.
    pub heading: f64,
}

const fn earth(name: &'static str, get: f64, at: [f64; 3], velocity: [f64; 3]) -> Checkpoint {
    Checkpoint {
        name,
        body: KnownBody::Earth,
        get,
        latitude: at[0],
        longitude: at[1],
        altitude: at[2] * NMI,
        speed: velocity[0] * FPS,
        flight_path_angle: velocity[1],
        heading: velocity[2],
    }
}

const fn moon(name: &'static str, get: f64, at: [f64; 3], velocity: [f64; 3]) -> Checkpoint {
    Checkpoint {
        body: KnownBody::Moon,
        ..earth(name, get, at, velocity)
    }
}

// Each entry: latitude [deg], longitude [deg], altitude [nautical miles]; speed
// [ft/s], flight-path angle [deg], heading [deg].

/// ABN "Earth Orbit Data" (626,909 ft).
pub const ORBIT_INSERTION: Checkpoint = earth(
    "Earth orbit insertion",
    709.33,
    [32.672, -52.6941, 626_909.0 * FOOT],
    [25_567.9, 0.012, 88.848],
);

/// From lift-off to the cut-off of the third stage: ABN "Ascent Phase".
///
/// That table has geocentric latitudes, which come out geodetic like all others
/// here.
pub fn ascent() -> [Checkpoint; 7] {
    [
        earth(
            "lift-off",
            0.63,
            [28.4470, -80.6041, 0.032],
            [1_340.7, 0.06, 90.00],
        ),
        earth(
            "maximum dynamic pressure",
            83.00,
            [28.4624, -80.5499, 7.326],
            [2_671.9, 29.23, 82.41],
        ),
        // The longitude is printed as -81.1517. That is west of the pad, and the
        // distance from it, 25.067 nautical miles, asks for this one.
        earth(
            "first stage centre engine off",
            135.20,
            [28.5739, -80.1517, 23.761],
            [6_492.8, 22.957, 76.315],
        ),
        earth(
            "first stage cut-off",
            161.63,
            [28.7007, -79.6908, 35.701],
            [9_068.6, 19.114, 75.439],
        ),
        earth(
            "second stage centre engine off",
            460.62,
            [30.9513, -69.4309, 97.280],
            [18_725.5, 0.897, 79.646],
        ),
        earth(
            "second stage cut-off",
            548.22,
            [31.7089, -64.1983, 101.142],
            [22_690.8, 0.619, 82.396],
        ),
        earth(
            "third stage cut-off",
            699.33,
            [32.4865, -53.4588, 103.202],
            [25_561.6, 0.011, 88.414],
        ),
    ]
    .map(|point| Checkpoint {
        latitude: geodetic_latitude(point.latitude, point.altitude),
        ..point
    })
}

/// From the geocentric latitude [deg] of a point at `altitude` [km].
fn geodetic_latitude(geocentric: f64, altitude: f64) -> f64 {
    let tan_geocentric = geocentric.to_radians().tan();
    let mut latitude = geocentric.to_radians();
    for _ in 0..5 {
        let normal = WGS84_A / (1.0 - WGS84_E2 * latitude.sin().powi(2)).sqrt();
        let flattening = (normal * (1.0 - WGS84_E2) + altitude) / (normal + altitude);
        latitude = (tan_geocentric / flattening).atan();
    }
    latitude.to_degrees()
}

pub const TLI_IGNITION: Checkpoint = earth(
    "TLI ignition",
    get(2, 44, 16.2),
    [-5.03, 172.55, 105.8],
    [25_562.0, 0.02, 57.78],
);
/// Ten seconds after cut-off. ABN "Translunar Injection" has one more digit
/// than MR Table 7-II.
pub const TLI: Checkpoint = earth(
    "translunar injection",
    get(2, 50, 13.03),
    [9.98, -164.84, 180.581],
    [35_545.6, 7.367, 60.073],
);
pub const SEPARATION_IGNITION: Checkpoint = earth(
    "separation burn ignition",
    get(4, 40, 1.8),
    [21.16, -68.46, 16_620.8],
    [14_680.0, 64.30, 113.73],
);
#[cfg(test)]
pub const SEPARATION_CUTOFF: Checkpoint = earth(
    "separation burn cut-off",
    get(4, 40, 4.7),
    [21.16, -68.46, 16_627.3],
    [14_663.0, 64.25, 113.74],
);
pub const MCC2_IGNITION: Checkpoint = earth(
    "MCC-2 ignition",
    get(26, 44, 58.7),
    [5.99, -11.16, 109_475.3],
    [5_025.0, 77.05, 120.88],
);
pub const LOI1_IGNITION: Checkpoint = moon(
    "LOI-1 ignition",
    get(75, 49, 50.4),
    [-1.57, -169.58, 86.7],
    [8_250.0, -9.99, -62.80],
);
pub const LOI1_CUTOFF: Checkpoint = moon(
    "LOI-1 cut-off",
    get(75, 55, 48.0),
    [0.16, 167.13, 60.1],
    [5_479.0, -0.20, -66.89],
);
pub const LOI2_IGNITION: Checkpoint = moon(
    "LOI-2 ignition",
    get(80, 11, 36.8),
    [-0.02, 170.09, 61.8],
    [5_477.3, -0.49, -66.55],
);
pub const TEI_IGNITION: Checkpoint = moon(
    "TEI ignition",
    get(135, 23, 42.3),
    [-0.16, 164.02, 52.4],
    [5_376.0, -0.03, -62.77],
);
#[cfg(test)]
pub const TEI_CUTOFF: Checkpoint = moon(
    "TEI cut-off",
    get(135, 26, 13.7),
    [0.50, 154.02, 58.1],
    [8_589.0, 5.13, -62.60],
);
pub const MCC5_IGNITION: Checkpoint = earth(
    "MCC-5 ignition",
    get(150, 29, 57.4),
    [-13.16, -37.79, 169_087.2],
    [4_075.0, -80.34, 129.30],
);
pub const MODULE_SEPARATION: Checkpoint = earth(
    "CM/SM separation",
    get(194, 49, 12.7),
    [-35.09, 122.54, 1_778.3],
    [29_615.5, -35.26, 69.27],
);
/// MR Table 7-VII.
pub const ENTRY_INTERFACE: Checkpoint = earth(
    "entry interface",
    get(195, 3, 5.7),
    [-3.19, 171.96, ENTRY_ALTITUDE],
    [36_194.4, -6.48, 50.18],
);
/// Where TEI alone would have brought the spacecraft, without MCC-5 (MR Table
/// 7-VI, which gives no heading).
pub const ENTRY_WITHOUT_MCC5: Checkpoint = earth(
    "entry interface without MCC-5",
    get(195, 5, 57.0),
    [4.29, 180.15, ENTRY_ALTITUDE],
    [36_195.0, -0.70, f64::NAN],
);

/// Closest approach to the Moon that the trajectory was on (MR Table 7-III).
#[derive(Debug, Clone, Copy)]
pub struct Pericynthion {
    /// [km]
    pub altitude: f64,
    /// Ground elapsed time [s].
    pub get: f64,
}

pub const PERICYNTHION_AFTER_SEPARATION: Pericynthion = Pericynthion {
    altitude: 180.8 * NMI,
    get: get(75, 39, 30.0),
};
pub const PERICYNTHION_AFTER_MCC2: Pericynthion = Pericynthion {
    altitude: 61.5 * NMI,
    get: get(75, 53, 35.0),
};

/// One firing of the service module's engine or thrusters.
#[derive(Debug, Clone, Copy)]
pub struct Manoeuvre {
    /// The body whose local vertical `pad` refers to.
    pub reference: KnownBody,
    /// Firing time [s] (ABN).
    pub duration: f64,
    /// Velocity change achieved [km/s] (MR Tables 7-III, 7-V, 7-VI).
    pub delta_v: f64,
    /// Velocity change asked for, in the local vertical frame at ignition
    /// (forward, opposite the orbit normal, down) [km/s] (PAD, Noun 81).
    pub pad: [f64; 3],
    /// Mass at ignition and at cut-off [kg] (ABN "Selected Mission Weights").
    pub mass: [f64; 2],
    /// What the service propulsion engine did, where it was the one to fire.
    pub sps: Option<Sps>,
}

/// From ft/s and lb.
const fn burn(
    reference: KnownBody,
    duration: f64,
    delta_v: f64,
    pad: [f64; 3],
    mass: [f64; 2],
) -> Manoeuvre {
    Manoeuvre {
        reference,
        duration,
        delta_v: delta_v * FPS,
        pad: [pad[0] * FPS, pad[1] * FPS, pad[2] * FPS],
        mass: [mass[0] * POUND, mass[1] * POUND],
        sps: None,
    }
}

/// The same of the service propulsion engine.
const fn sps_burn(
    reference: KnownBody,
    duration: f64,
    delta_v: f64,
    pad: [f64; 3],
    sps: Sps,
) -> Manoeuvre {
    let [ignition, cutoff] = sps.mass_properties;
    Manoeuvre {
        mass: [ignition.mass, cutoff.mass],
        sps: Some(sps),
        ..burn(reference, duration, delta_v, pad, [0.0; 2])
    }
}

pub const SEPARATION: Manoeuvre = sps_burn(
    KnownBody::Earth,
    2.93,
    19.7,
    [5.1, 0.0, 19.0],
    Sps {
        docked: true,
        mass_properties: [
            mass_row(
                96_566.6,
                [1_038.1, 2.7, 4.3],
                [56_902.0, 531_918.0, 534_766.0],
                [-7_670.0, -9_219.0, 3_270.0],
            ),
            mass_row(
                96_418.2,
                [1_038.3, 2.7, 4.2],
                [56_770.0, 531_482.0, 534_354.0],
                [-7_711.0, -9_170.0, 3_305.0],
            ),
        ],
        gimbal: Gimbal {
            initial: [0.93, -0.15],
            steady: None,
            cutoff: [1.28, -0.19],
        },
        delta_v: inertial([-9.76, 14.94, 8.56]),
        attitude: None,
    },
);
pub const MCC2: Manoeuvre = sps_burn(
    KnownBody::Earth,
    3.13,
    20.9,
    [11.8, -0.3, 17.7],
    Sps {
        docked: true,
        mass_properties: [
            mass_row(
                96_418.2,
                [1_038.3, 2.7, 4.2],
                [56_770.0, 531_482.0, 534_354.0],
                [-7_711.0, -9_170.0, 3_305.0],
            ),
            mass_row(
                96_204.2,
                [1_038.4, 2.7, 4.2],
                [56_667.0, 531_148.0, 534_113.0],
                [-7_709.0, -9_147.0, 3_274.0],
            ),
        ],
        gimbal: Gimbal {
            initial: [0.97, -0.15],
            steady: None,
            cutoff: [1.19, -0.19],
        },
        delta_v: inertial([-14.19, 13.17, 7.56]),
        attitude: None,
    },
);
pub const LOI1: Manoeuvre = sps_burn(
    KnownBody::Moon,
    357.53,
    2_917.5,
    [-2_889.7, -394.4, -68.6],
    Sps {
        docked: true,
        mass_properties: [
            mass_row(
                96_061.6,
                [1_038.6, 2.7, 4.2],
                [56_564.0, 530_636.0, 533_613.0],
                [-7_785.0, -9_063.0, 3_310.0],
            ),
            mass_row(
                72_037.6,
                [1_079.1, 1.7, 2.9],
                [44_117.0, 412_855.0, 419_920.0],
                [-5_737.0, -5_166.0, 382.0],
            ),
        ],
        gimbal: Gimbal {
            initial: [0.97, -0.15],
            steady: Some([1.23, -0.06]),
            cutoff: [2.03, -0.57],
        },
        delta_v: inertial([327.12, 2_361.28, 1_681.85]),
        attitude: Some(PlatformAngles {
            platform: LANDING,
            angles: [358.0, 226.0, 347.0],
        }),
    },
);
pub const LOI2: Manoeuvre = sps_burn(
    KnownBody::Moon,
    16.88,
    158.8,
    [-140.8, 0.0, -74.3],
    Sps {
        docked: true,
        mass_properties: [
            mass_row(
                72_019.9,
                [1_079.2, 1.8, 2.9],
                [44_102.0, 412_733.0, 419_798.0],
                [-5_745.0, -5_160.0, 366.0],
            ),
            mass_row(
                70_905.9,
                [1_081.5, 1.6, 2.9],
                [43_539.0, 407_341.0, 413_864.0],
                [-5_403.0, -5_208.0, 316.0],
            ),
        ],
        gimbal: Gimbal {
            initial: [1.65, -0.69],
            steady: Some([1.90, -0.32]),
            cutoff: [1.81, -0.44],
        },
        delta_v: inertial([92.53, 118.18, 51.61]),
        attitude: Some(PlatformAngles {
            platform: LANDING,
            angles: [0.0, 196.0, 359.0],
        }),
    },
);
pub const TEI: Manoeuvre = sps_burn(
    KnownBody::Moon,
    151.41,
    3_279.0,
    [3_201.1, 681.8, -265.0],
    Sps {
        docked: false,
        mass_properties: [
            mass_row(
                36_965.7,
                [943.8, 3.0, 5.3],
                [20_681.0, 56_775.0, 63_303.0],
                [-1_979.0, 709.0, 336.0],
            ),
            mass_row(
                26_792.7,
                [961.4, -0.1, 6.8],
                [15_495.0, 49_843.0, 51_454.0],
                [-824.0, 180.0, -232.0],
            ),
        ],
        gimbal: Gimbal {
            initial: [-0.55, 0.69],
            steady: Some([-0.12, 0.48]),
            cutoff: [-0.33, -0.94],
        },
        delta_v: inertial([932.77, -2_556.06, -1_835.66]),
        attitude: Some(PlatformAngles {
            platform: LUNAR_LIFTOFF,
            angles: [181.0, 54.0, 14.0],
        }),
    },
);
/// The thrusters fired this one. Its propellant is not in the weights table;
/// 4.8 ft/s takes about 0.05 % of the mass.
pub const MCC5: Manoeuvre = burn(
    KnownBody::Earth,
    10.0,
    4.8,
    [-4.8, 0.0, 0.1],
    [26_025.0, 26_011.0],
);

/// A burn of the service propulsion engine.
#[derive(Debug, Clone, Copy)]
pub struct Sps {
    /// Whether the lunar module was in front.
    pub docked: bool,
    /// At ignition and at cut-off (MR Table A-I).
    pub mass_properties: [MassRow; 2],
    pub gimbal: Gimbal,
    /// Velocity change by the engine [km/s], in the axes of the mean equator and
    /// equinox of 1970.0 (MR Table 8.6-II).
    ///
    /// The table has it with the opposite sign: as printed, LOI-1 would speed the
    /// spacecraft up. It fits the change of what was still to be gained.
    pub delta_v: [f64; 3],
    /// Read up to the crew for the time of ignition (PAD).
    pub attitude: Option<PlatformAngles>,
}

/// Mass and where it is, in the spacecraft's axes and stations.
#[derive(Debug, Clone, Copy)]
pub struct MassRow {
    /// [kg]
    pub mass: f64,
    /// Station along x [m], and how far to y and z.
    pub center_of_mass: [f64; 3],
    /// Moments of inertia about x, y and z [kg·m²].
    pub moments: [f64; 3],
    /// Products of inertia `∫xy dm`, `∫xz dm` and `∫yz dm` [kg·m²].
    pub products: [f64; 3],
}

/// From lb, in and slug·ft².
const fn mass_row(
    mass: f64,
    center_of_mass: [f64; 3],
    moments: [f64; 3],
    products: [f64; 3],
) -> MassRow {
    MassRow {
        mass: mass * POUND,
        center_of_mass: scaled(center_of_mass, INCH),
        moments: scaled(moments, SLUG_FT2),
        products: scaled(products, SLUG_FT2),
    }
}

const fn scaled(of: [f64; 3], unit: f64) -> [f64; 3] {
    [of[0] * unit, of[1] * unit, of[2] * unit]
}

/// From the change in what was still to be gained [ft/s].
const fn inertial(to_be_gained: [f64; 3]) -> [f64; 3] {
    scaled(to_be_gained, -FPS)
}

/// Pitch and yaw of the engine in its gimbals, as the crew's indicator shows
/// them [deg] (MR Table 8.6-II).
#[derive(Debug, Clone, Copy)]
pub struct Gimbal {
    pub initial: [f64; 2],
    /// `None` where the burn ended within seconds, and so the number belongs to
    /// some moment of the start.
    /// `None` where the burn ended within seconds, before the engine settled for
    /// long.
    pub steady: Option<[f64; 2]>,
    pub cutoff: [f64; 2],
}

/// An attitude as the angles of the guidance platform's gimbals.
#[derive(Debug, Clone, Copy)]
pub struct PlatformAngles {
    /// Ground elapsed time [s] at which the platform is along the local
    /// vertical of the landing site.
    pub platform: f64,
    /// Roll, pitch and yaw [deg].
    pub angles: [f64; 3],
}

/// The lunar module's landing and lift-off (MR Table 5-I and section 3).
pub const LANDING: f64 = get(102, 45, 39.9);
pub const LUNAR_LIFTOFF: f64 = get(124, 22, 0.8);

/// How the service propulsion engine is mounted (DB section 4.4.5).
pub mod sps {
    /// Station where the gimbal axes cross [m].
    pub const GIMBAL_STATION: f64 = 833.2 * super::INCH;
    /// Pitch and yaw of the thrust when the indicator shows zero [deg].
    pub const MOUNTED_PITCH: f64 = -2.15;
    pub const MOUNTED_YAW: f64 = 0.95;
    /// How far the actuators reach to each side of that [deg].
    pub const GIMBAL_LIMIT: f64 = 4.5;
    /// How fast they move [rad/s].
    pub const GIMBAL_RATE: f64 = 0.15;
}

/// The service module's jets (DB section 4.4.4.1.3), and how the digital
/// autopilot fires them (GSOP section 3.2.4).
pub mod rcs {
    use super::INCH;
    /// [N]
    pub const THRUST: f64 = 102.8 * 4.448_221_615;
    /// Away from the spacecraft [deg].
    pub const CANT: f64 = 10.0;
    /// Of the four groups of jets from the body axes, clockwise as seen from
    /// ahead [deg].
    pub const QUAD_ROTATION: f64 = 7.25;
    /// From the centre line [m].
    pub const RADIUS: f64 = 83.56 * INCH;
    /// From the middle of the group to a roll jet [m].
    pub const ROLL_JET_ASIDE: f64 = 3.125 * INCH;
    /// Stations of the jets that push clockwise as the crew sees it, the other
    /// way, forward and aft [m].
    pub const CLOCKWISE_STATION: f64 = 958.03 * INCH;
    pub const COUNTERCLOCKWISE_STATION: f64 = 959.91 * INCH;
    pub const FORWARD_STATION: f64 = 952.22 * INCH;
    pub const AFT_STATION: f64 = 965.72 * INCH;
    /// [s]. About what such an engine has. Only the propellant depends on it,
    /// which is not looked at.
    pub const SPECIFIC_IMPULSE: f64 = 280.0;
    /// The shortest pulse [s], and its impulse [N·s]: the area under the curve of
    /// the thrust in the Apollo Operations Handbook, Volume 1, Figure 2.5-9.
    pub const SHORTEST_PULSE: f64 = 0.014;
    pub const SHORTEST_IMPULSE: f64 = 5.4;
}

/// The roll of the second night [s]: from when the crew reported it to when the
/// ground said that the spacecraft had been "remaining well within a circle of
/// 10 degrees radius throughout the night" (*Apollo Flight Journal*).
pub const NIGHT_ROLL: [f64; 2] = [get(36, 1, 2.0), get(48, 10, 13.0)];
/// [deg]
pub const NIGHT_ROLL_WITHIN: f64 = 10.0;
/// When the crew had the autopilot hold the attitude before it, for the rates to
/// get down [s], and the gimbal angles then, roll, pitch and yaw [deg]: 35:20:13
/// and 35:18:18 (*Apollo Flight Journal*).
pub const SLOW_ROLL_WAIT: f64 = get(35, 20, 13.0);
pub const SLOW_ROLL_FROM: [f64; 3] = [45.11, 90.21, 359.84];
/// Seconds between two pulses of the jets that the report takes to fit the
/// torque of the Moon's gravity on the docked spacecraft, for which it has twice
/// the actual one (MR section 8.6.4).
pub const BETWEEN_PULSES: [f64; 2] = [15.0, 18.0];

/// The rest period before the landing [s]: from when the ground asked for
/// [`REST_DEADBAND`] to when it woke the crew (*Apollo Flight Journal*).
pub const REST: [f64; 2] = [get(84, 36, 43.0), get(93, 33, 4.0)];
/// The attitude held against the stars in it, which the command module pilot
/// reported at 83:00:54 (*Apollo Flight Journal*), the same as in the Flight Plan.
pub const REST_ATTITUDE: PlatformAngles = PlatformAngles {
    platform: LANDING,
    angles: [82.0, 229.0, 0.0],
};
/// Pitch and yaw [deg] at which the high gain antenna finds Earth in that
/// attitude, and when (Flight Plan p. 3-54). Yaw is from the nose about the
/// body's z axis, pitch from there to its −z axis.
pub const REST_ANTENNA: (f64, [f64; 2]) = (get(83, 8, 0.0), [8.0, 270.0]);
/// How far the autopilot let the spacecraft turn from there about each axis
/// [deg]: asked for by the ground at 84:36:25, instead of 5°. It also saw that
/// the jets of quads B and C were not in use.
pub const REST_DEADBAND: f64 = 10.0;

/// Apocynthion and pericynthion altitude after each insertion burn [km] (MR
/// Table 7-V).
pub const ORBIT_AFTER_LOI1: [f64; 2] = [169.7 * NMI, 60.0 * NMI];
pub const ORBIT_AFTER_LOI2: [f64; 2] = [66.1 * NMI, 54.5 * NMI];

/// Thrust the guidance computer assumes for the service propulsion engine when
/// it estimates how far the spacecraft turns during a burn: the rated 20,500
/// lbf (ABN "Launch Vehicle/Spacecraft Key Facts"). [N]
pub const SPS_RATED_THRUST: f64 = 20_500.0 * 4.448_221_615;
/// [kg]
const POUND: f64 = 0.453_592_37;
/// [m]
const INCH: f64 = 0.0254;
/// [kg·m²]
const SLUG_FT2: f64 = 1.355_817_948_331_400_4;

/// The S-IVB stage's second burn.
pub mod s_ivb {
    /// Firing time [s] (ABN).
    pub const DURATION: f64 = 346.83;
    /// Velocity change [km/s] (MR Table 7-III).
    pub const DELTA_V: f64 = 10_441.0 * super::FPS;
    /// Vehicle mass at full thrust and at cut-off [kg] (FER Table 20-7).
    pub const MASS: [f64; 2] = [133_883.0, 63_189.0];
    /// The hydrogen tank vented, pushing the vehicle forward, from and to these
    /// times [s] (FER section 7.5).
    pub const VENTING: [f64; 2] = [758.5, 9_320.4];
}

/// The launch vehicle on its way to orbit, as measured (FER). Tables are of
/// (ground elapsed time [s], value), straight in between.
pub mod saturn_v {
    /// Direction of the pitch-over, east of north [deg] (section 11).
    pub const AZIMUTH: f64 = 72.058;
    /// From here on the guidance platform keeps the axes of the pad [s].
    pub const PLATFORM_RELEASE: f64 = -16.97;
    /// Of the first two stages [m].
    pub const DIAMETER: f64 = 10.06;

    /// [N]. First stage: figure 5-3. Second stage: section 6. How fast the
    /// thrust falls after a cut-off is from the impulses given for it.
    pub const THRUST: &[[f64; 2]] = &[
        [0.0, 34.38e6],
        [10.0, 34.45e6],
        [20.0, 34.60e6],
        [30.0, 34.92e6],
        [40.0, 35.43e6],
        [50.0, 36.05e6],
        [60.0, 36.85e6],
        [70.0, 37.65e6],
        [80.0, 38.40e6],
        [90.0, 38.97e6],
        [100.0, 39.38e6],
        [110.0, 39.68e6],
        [120.0, 39.88e6],
        [130.0, 40.00e6],
        // Centre engine off.
        [135.20, 40.04e6],
        [135.86, 31.98e6],
        [141.0, 31.72e6],
        [150.0, 31.83e6],
        [161.63, 32.02e6],
        [162.29, 0.0],
        // Second stage, with the mixture changing once at each end.
        [164.0, 0.0],
        [166.2, 4.390e6],
        [168.5, 4.390e6],
        [168.5, 5.141_516e6],
        // Centre engine off.
        [460.62, 5.141_516e6],
        [461.04, 4.093_107e6],
        [498.0, 4.093_107e6],
        [498.0, 3.082_769e6],
        [544.0, 3.059_402e6],
        [548.22, 2.783_479e6],
        [548.64, 0.0],
        // Third stage.
        [552.2, 0.0],
    ];

    /// [kg] (Tables 20-1, 20-3 and 20-9). During the second stage's burn it
    /// falls in proportion to the impulse, given wherever the thrust has a corner.
    pub const MASS: &[[f64; 2]] = &[
        [0.30, 2_899_008.0],
        [135.20, 1_110_189.0],
        [161.63, 827_292.0],
        [162.30, 823_625.0],
        // The first stage drops off.
        [162.30, 658_547.0],
        [166.2, 657_459.0],
        [168.5, 655_041.0],
        // The interstage, and the escape tower.
        [192.3, 625_739.0],
        [192.3, 621_757.0],
        [197.9, 614_862.0],
        [197.9, 610_820.0],
        [460.62, 287_360.0],
        [461.04, 286_896.0],
        [498.0, 250_669.0],
        [544.0, 216_840.0],
        [548.22, 213_888.0],
        [549.0, 213_757.0],
        // The second stage drops off.
        [549.0, 166_634.0],
    ];

    /// From upright towards down-range [deg]: figure 11-1. Held from 160 s on.
    pub const PITCH: &[[f64; 2]] = &[
        [13.2, 0.0],
        [20.0, 1.11],
        [30.0, 3.99],
        [40.0, 8.53],
        [50.0, 14.67],
        [60.0, 21.85],
        [70.0, 29.15],
        [80.0, 36.59],
        [90.0, 42.83],
        [100.0, 48.62],
        [110.0, 53.84],
        [120.0, 57.68],
        [130.0, 61.87],
        [140.0, 64.93],
        [150.0, 67.42],
        [160.0, 69.71],
        [GUIDANCE_START, 69.71],
    ];
    /// The guidance takes over from the program [s].
    pub const GUIDANCE_START: f64 = 204.07;
    /// How fast the vehicle turned to what the guidance first asked for
    /// [deg/s]: figure 10-4.
    pub const GUIDANCE_TURN_RATE: f64 = 1.0;
    /// What the guidance asked for, read off figure 10-4 to about 1 deg [deg].
    /// Only compared with.
    #[cfg(test)]
    pub const GUIDANCE_PITCH: &[[f64; 2]] = &[
        [212.0, 61.0],
        [300.0, 70.0],
        [400.0, 82.0],
        [500.0, 91.5],
        [600.0, 102.5],
    ];

    /// The third stage reaches full thrust [s].
    pub const S_IVB_MAINSTAGE: f64 = 554.7;
    /// Then [kg].
    pub const S_IVB_MASS: f64 = 166_396.0;
    /// [N] (section 7).
    pub const S_IVB_THRUST: f64 = 901_223.0;
    /// [kg/s]: to 135,182 kg at [`S_IVB_CUTOFF`].
    pub const S_IVB_FLOW: f64 = (S_IVB_MASS - 135_182.0) / (S_IVB_CUTOFF - S_IVB_MAINSTAGE);
    /// How long its thrust takes to fall after the cut-off [s].
    pub const S_IVB_TAIL: f64 = 0.42;
    /// [s]
    pub const S_IVB_CUTOFF: f64 = 699.34;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ABN gives the pad's place a second time, with the geodetic latitude.
    #[test]
    fn the_pad_is_where_the_other_table_has_it() {
        let pad = ascent()[0];
        assert!((pad.latitude - 28.608_422).abs() < 1e-4, "{}", pad.latitude);
    }
}
