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
//!   in), 7-VII (entry interface).
//!   <https://ntrs.nasa.gov/citations/19710015566>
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
    }
}

pub const SEPARATION: Manoeuvre = burn(
    KnownBody::Earth,
    2.93,
    19.7,
    [5.1, 0.0, 19.0],
    [96_566.6, 96_418.2],
);
pub const MCC2: Manoeuvre = burn(
    KnownBody::Earth,
    3.13,
    20.9,
    [11.8, -0.3, 17.7],
    [96_418.2, 96_204.2],
);
pub const LOI1: Manoeuvre = burn(
    KnownBody::Moon,
    357.53,
    2_917.5,
    [-2_889.7, -394.4, -68.6],
    [96_061.6, 72_037.6],
);
pub const LOI2: Manoeuvre = burn(
    KnownBody::Moon,
    16.88,
    158.8,
    [-140.8, 0.0, -74.3],
    [72_019.9, 70_905.9],
);
pub const TEI: Manoeuvre = burn(
    KnownBody::Moon,
    151.41,
    3_279.0,
    [3_201.1, 681.8, -265.0],
    [36_965.7, 26_792.7],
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
