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
//!   MPR-SAT-FE-69-9 (S-IVB venting and mass).
//!   <https://ibiblio.org/apollo/Documents/lvfea-AS506-Apollo11.pdf>
//! - **PAD**: the burn data read up to the crew before each manoeuvre, from the
//!   *Apollo Flight Journal*. <https://apollojournals.org/afj/ap11fj/>
//!
//! Times are ground elapsed time (GET): seconds after range zero,
//! 1969-07-16 13:32:00 UTC.

use arika::body::KnownBody;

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
