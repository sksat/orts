use arika::body::KnownBody;
use arika::elements::Sgp4Elements;
use arika::epoch::{Epoch, Utc};
use arika::sgp4::Sgp4Propagator;
use orts::OrbitalState;
use orts::orbital::kepler::KeplerianElements;
use orts::record::entity_path::EntityPath;
use serde::Serialize;

use crate::tle::fetch_tle_by_norad_id;

/// How the orbit was specified on the command line.
#[derive(Clone)]
pub enum OrbitSpec {
    /// Circular orbit from --altitude, with optional inclination and RAAN.
    Circular {
        altitude: f64,
        r0: f64,
        /// Orbital inclination in radians (0 = equatorial).
        inclination: f64,
        /// Right Ascension of Ascending Node in radians.
        raan: f64,
    },
    /// From a parsed element set — TLE or OMM input, both decode into the
    /// canonical [`Sgp4Elements`] record (propagated with SGP4).
    ElementSet { elements: Sgp4Elements },
}

/// Per-satellite specification.
#[derive(Clone)]
pub struct SatelliteSpec {
    /// Unique identifier used in entity paths and WebSocket messages.
    pub id: String,
    /// Display name (from TLE or user-provided).
    pub name: Option<String>,
    /// Orbit specification.
    pub orbit: OrbitSpec,
    /// Orbital period of this satellite [s], from its own orbit: `2π√(r³/μ)`
    /// for a circular orbit, the element set's mean motion for a TLE / OMM.
    ///
    /// A property of the orbit, so nothing on the command line moves it —
    /// `duration` is the run's end time and lives on
    /// [`SimParams`](crate::sim::params::SimParams). Where an end time is what
    /// is wanted, the two combine as `duration.unwrap_or(period)`: with no
    /// `duration`, an orbit-only or spacecraft run covers one orbit of each
    /// satellite. A controlled run steps the fleet on one clock and takes the
    /// longest period in it, which is the smallest horizon that covers an orbit
    /// of every satellite.
    pub period: f64,
    /// Explicit ballistic coefficient Cd*A/(2m) [m²/kg] for drag.
    pub ballistic_coeff: Option<f64>,
    /// SRP cross-sectional area to mass ratio [m²/kg].
    pub srp_area_to_mass: Option<f64>,
    /// SRP radiation pressure coefficient (default: 1.5).
    pub srp_cr: Option<f64>,
    /// Environmental disturbance torques to model. Only reaches attitude
    /// dynamics; an orbit-only satellite ignores it.
    pub disturbances: orts::setup::DisturbanceTorques,
    /// Flat-panel outer surface. Present means SRP and drag both come from it.
    /// Named for the panels rather than the shape because `shape` here is the
    /// viewer's marker hint.
    pub panels: Option<orts::spacecraft::SpacecraftShape>,
    /// Attitude dynamics configuration. When present, SpacecraftDynamics is used.
    pub attitude_config: Option<crate::config::AttitudeConfig>,
    /// Viewer marker shape hint (display only; carried through to SatelliteInfo).
    pub shape: Option<crate::sim::core::MarkerShape>,
    /// Plugin controller configuration (used in Step 3: controlled.rs).
    #[allow(dead_code)]
    pub controller_config: Option<crate::config::ControllerConfig>,
    /// Enabled sensors (used in Step 3: controlled.rs).
    #[allow(dead_code)]
    pub sensors: Option<Vec<crate::config::SensorConfig>>,
    /// Reaction wheel configuration (used in Step 3: controlled.rs).
    #[allow(dead_code)]
    pub rw_config: Option<crate::config::ReactionWheelConfig>,
    /// MTQ configuration (used in Step 3: controlled.rs).
    #[allow(dead_code)]
    pub mtq_config: Option<crate::config::MtqConfig>,
    /// Thruster configuration (plugin-commanded thruster assembly).
    #[allow(dead_code)]
    pub thruster_config: Option<crate::config::ThrusterConfig>,
    /// The mechanisms the controller sets off, none triggered yet, and the switches
    /// it reads.
    pub joint_devices: crate::sim::joint_devices::JointDevices,
    /// Declared stream-io byte streams (kble bridge). Passed to the WASM
    /// controller at construction; exposed by `serve` as binary WS endpoints.
    pub streams: Vec<String>,
}

impl SatelliteSpec {
    /// Build the satellite's initial Cartesian state (in `SimpleEci`).
    ///
    /// For a TLE/OMM orbit this propagates the SGP4 mean elements to `epoch`
    /// and rotates the resulting TEME state into `SimpleEci` — the physically
    /// correct path (SGP4 mean elements are *not* osculating Keplerian
    /// elements). `epoch` is the wall-clock instant at which the state is
    /// evaluated: for a satellite present from the start it is the simulation
    /// epoch (which, absent `--epoch`, defaults to the *first* element set's
    /// epoch — so tsince = 0 for that satellite, but non-zero for any other
    /// TLE/OMM whose own epoch differs); for a satellite added mid-run it is
    /// the simulation epoch advanced by the current sim time, so SGP4 is
    /// propagated to the moment it enters. It is required for a TLE/OMM orbit
    /// and ignored for a circular orbit.
    ///
    /// Returns `Err` if SGP4 initialization or propagation fails (e.g. a
    /// malformed element set), so a caller on a fallible boundary — a dynamic
    /// `add_satellite` over WebSocket — can reject it instead of crashing the
    /// server. SGP4/TEME is Earth-centered; callers must ensure the central
    /// body is Earth (see `validate_element_set_body`).
    pub fn initial_state(
        &self,
        mu: f64,
        epoch: Option<Epoch<Utc>>,
    ) -> Result<OrbitalState, String> {
        self.initial_state_in_frame::<arika::frame::SimpleEci>(mu, epoch)
    }

    /// [`initial_state`](Self::initial_state) in an explicit inertial frame.
    ///
    /// A Keplerian element set is frame-agnostic (it is interpreted in
    /// whichever frame the propagation runs in), while an SGP4 state is born
    /// in TEME and has to be rotated: `F::teme_transform` is what says how,
    /// so a new frame cannot silently inherit another's rotation.
    pub fn initial_state_in_frame<F: crate::sim::frame::RunFrame>(
        &self,
        mu: f64,
        epoch: Option<Epoch<Utc>>,
    ) -> Result<OrbitalState<F>, String> {
        match &self.orbit {
            OrbitSpec::Circular {
                r0,
                inclination,
                raan,
                ..
            } => {
                let elements = KeplerianElements {
                    semi_major_axis: *r0,
                    eccentricity: 0.0,
                    inclination: *inclination,
                    raan: *raan,
                    argument_of_periapsis: 0.0,
                    true_anomaly: 0.0,
                };
                let (pos, vel) = elements.to_state_vector(mu);
                Ok(OrbitalState::new_in_frame(pos, vel))
            }
            OrbitSpec::ElementSet { elements, .. } => {
                let epoch = epoch.ok_or("a TLE/OMM orbit requires a simulation epoch")?;
                let propagator = Sgp4Propagator::from_elements(elements)
                    .map_err(|e| format!("SGP4 initialization failed: {e}"))?;
                let (r_teme, v_teme) = propagator
                    .propagate(epoch)
                    .map_err(|e| format!("SGP4 propagation to {epoch:?} failed: {e}"))?;
                // TEME → the integration frame; ω = 0 (both inertial).
                let (pos, vel) = F::teme_transform(&epoch).transform_state(&r_teme, &v_teme);
                Ok(OrbitalState::new_in_frame(
                    pos.into_inner(),
                    vel.into_inner(),
                ))
            }
        }
    }

    /// Altitude for display purposes.
    /// `mu` is the simulation's gravitational parameter (the gravity field's
    /// GM when one is configured), not necessarily the body's constant.
    pub fn altitude(&self, body: &KnownBody, mu: f64) -> f64 {
        match &self.orbit {
            OrbitSpec::Circular { altitude, .. } => *altitude,
            OrbitSpec::ElementSet { elements } => {
                let a = elements.semi_major_axis(mu);
                let perigee_r = a * (1.0 - elements.fields().eccentricity);
                perigee_r - body.properties().radius
            }
        }
    }

    pub fn entity_path(&self) -> EntityPath {
        entity_path_for_id(&self.id)
    }
}

/// The recording entity a satellite id names. Shared with config validation,
/// which checks id uniqueness before any [`SatelliteSpec`] exists (resolving
/// one can require a network fetch).
pub fn entity_path_for_id(id: &str) -> EntityPath {
    EntityPath::parse(&format!("/world/sat/{id}"))
}

/// Reject a fleet whose ids are not unique.
///
/// The id is the fleet's addressing scheme: [`SatelliteSpec::entity_path`]
/// derives the recording entity from it, the CSV writer sections by it, and
/// the command / lookup paths resolve it through a first match or a `HashMap`
/// insert. Two satellites sharing an id therefore write into one entity and
/// only one of them can be addressed — with no error anywhere.
///
/// `SimConfig::validate` catches this for config files, where it can name the
/// offending `[[satellites]]` index; this covers the fleets built outside a
/// config file (repeated `--sat id=…`), where the specs only exist as a list.
/// Compared on the resolved [`EntityPath`], not on the id text: `EntityPath`
/// drops empty segments, so `a` and `/a` (or `a/b` and `a//b`) are two id
/// strings naming one entity.
pub fn ensure_unique_ids(specs: &[SatelliteSpec]) -> Result<(), String> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, spec) in specs.iter().enumerate() {
        validate_id(&spec.id).map_err(|e| format!("satellite #{i}: {e}"))?;
        if let Some(first) = seen.insert(spec.entity_path().to_string(), i) {
            return Err(format!(
                "duplicate satellite id '{}': satellites #{first} and #{i} would share \
                 one recording entity, and one CSV section with it; ids must be unique",
                spec.id
            ));
        }
    }
    Ok(())
}

/// Reject an id that cannot name an entity of its own.
///
/// The id is appended to `/world/sat/`, and [`EntityPath::parse`] keeps every
/// segment that is not empty — nothing else, no trimming — so an id built only
/// out of separators resolves to the `/world/sat` root that the whole fleet
/// shares. The condition here mirrors that filter.
pub fn validate_id(id: &str) -> Result<(), String> {
    if id.split('/').all(|segment| segment.is_empty()) {
        return Err(format!(
            "satellite id '{id}' contributes no path segment, so the recording entity \
             collapses to the '/world/sat' root shared by the whole fleet"
        ));
    }
    if id.contains(char::is_control) {
        return Err(format!(
            "satellite id {id:?} contains a control character; a line break would split its \
             rows in the CSV"
        ));
    }
    Ok(())
}

/// Satellite info sent in the WebSocket info message.
#[derive(Serialize, Clone, Debug, ts_rs::TS)]
#[ts(export)]
pub struct SatelliteInfo {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    pub altitude: f64,
    pub period: f64,
    /// Names of active perturbation force models (e.g. "drag", "srp", "third_body_sun").
    pub perturbations: Vec<String>,
    /// Models whose torque the samples carry without an acceleration: a replayed
    /// recording has the one and not the other. A run that evaluates its models
    /// names them all in `perturbations`, and leaves this off the wire.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<_>", optional)]
    pub torque_models: Vec<String>,
    /// Sim-declared viewer marker shape hint (display only; the viewer may override it).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shape: Option<crate::sim::core::MarkerShape>,
    /// The flat panels its drag and SRP are computed on. `PanelLoad::panel`
    /// counts them. Omitted from the wire for a satellite without any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<_>", optional)]
    pub panels: Vec<PanelGeometry>,
}

/// One flat panel of a satellite, in its body frame from the centre of mass.
#[derive(Serialize, Clone, Debug, PartialEq, ts_rs::TS)]
#[ts(export)]
pub struct PanelGeometry {
    /// Centre of pressure when the whole panel is exposed [m].
    pub center_m: [f64; 3],
    /// Outward unit normal.
    pub normal: [f64; 3],
    pub area_m2: f64,
    /// The corners in order around the edge [m]. Absent for a panel given by its
    /// area alone, whose outline nobody stated.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub corners_m: Option<Vec<[f64; 3]>>,
}

impl From<orts::record::recording::PanelGeometry> for PanelGeometry {
    fn from(panel: orts::record::recording::PanelGeometry) -> Self {
        Self {
            center_m: panel.center_m,
            normal: panel.normal,
            area_m2: panel.area_m2,
            corners_m: panel.corners_m,
        }
    }
}

impl SatelliteSpec {
    /// What a client is told about this satellite. `perturbations` are the
    /// models of the system that integrates it.
    pub fn info(&self, body: &KnownBody, mu: f64, perturbations: Vec<String>) -> SatelliteInfo {
        SatelliteInfo {
            id: self.entity_path().to_string(),
            name: self.name.clone(),
            altitude: self.altitude(body, mu),
            period: self.period,
            perturbations,
            torque_models: vec![],
            shape: self.shape,
            panels: self.panel_geometry().into_iter().map(Into::into).collect(),
        }
    }

    /// The panels drag and radiation pressure are computed on, in the order the
    /// force models number them. Empty for a satellite with no panel model.
    pub fn panel_geometry(&self) -> Vec<orts::record::recording::PanelGeometry> {
        match &self.panels {
            Some(orts::spacecraft::SpacecraftShape::Panels(panels)) => {
                panels.iter().map(Into::into).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// Parse a satellite specification string (key=value,key=value).
///
/// `mu` sizes the circular orbit's period; pass the simulation's μ (the
/// gravity field's GM when one is configured).
pub fn parse_sat_spec(s: &str, body: KnownBody, mu: f64) -> Result<SatelliteSpec, String> {
    fn number<T: std::str::FromStr>(key: &str, value: &str) -> Result<T, String> {
        value
            .trim()
            .parse()
            .map_err(|_| format!("Invalid {key}: {value}"))
    }

    let mut id = String::new();
    let mut name: Option<String> = None;
    let mut altitude: Option<f64> = None;
    let mut inclination: Option<f64> = None;
    let mut raan: Option<f64> = None;
    let mut norad_id: Option<u32> = None;
    let mut tle_line1: Option<String> = None;
    let mut tle_line2: Option<String> = None;
    let mut ballistic_coeff: Option<f64> = None;
    let mut srp_area_to_mass: Option<f64> = None;
    let mut srp_cr: Option<f64> = None;

    // Every part is read or refused: a part skipped here would run a
    // different orbit than the one written (#558).
    let mut seen: Vec<&str> = Vec::new();
    for part in s.split(',') {
        if part.trim().is_empty() {
            continue;
        }
        let Some((key, value)) = part.split_once('=') else {
            return Err(format!("expected key=value, got '{part}'"));
        };
        let key = key.trim();
        if seen.contains(&key) {
            return Err(format!("{key} is given twice"));
        }
        seen.push(key);
        match key {
            "id" => id = value.trim().to_string(),
            "name" => name = Some(value.trim().to_string()),
            "altitude" => altitude = Some(number("altitude", value)?),
            "inclination" => inclination = Some(number("inclination", value)?),
            "raan" => raan = Some(number("raan", value)?),
            "norad-id" => norad_id = Some(number("norad-id", value)?),
            "tle-line1" => tle_line1 = Some(value.trim().to_string()),
            "tle-line2" => tle_line2 = Some(value.trim().to_string()),
            "ballistic-coeff" => ballistic_coeff = Some(number("ballistic-coeff", value)?),
            "srp-area-to-mass" => srp_area_to_mass = Some(number("srp-area-to-mass", value)?),
            "srp-cr" => srp_cr = Some(number("srp-cr", value)?),
            k => return Err(format!("Unknown satellite spec key: {k}")),
        }
    }

    // One orbit per satellite, as a config's `orbit = { type = ... }` has:
    // the choice below would otherwise read one kind and drop the others.
    let kinds: Vec<&str> = [
        (
            altitude.is_some() || inclination.is_some() || raan.is_some(),
            "a circular orbit (altitude / inclination / raan)",
        ),
        (
            tle_line1.is_some() || tle_line2.is_some(),
            "a TLE (tle-line1 / tle-line2)",
        ),
        (norad_id.is_some(), "a NORAD id (norad-id)"),
    ]
    .into_iter()
    .filter_map(|(given, kind)| given.then_some(kind))
    .collect();
    if kinds.len() > 1 {
        return Err(format!(
            "one orbit per satellite, got {}",
            kinds.join(" and ")
        ));
    }
    if tle_line1.is_some() != tle_line2.is_some() {
        return Err("tle-line1 and tle-line2 must be given together".to_string());
    }

    // Determine orbit
    let (orbit, period, derived_name) = if let Some(norad) = norad_id {
        let parsed = fetch_tle_by_norad_id(norad)?;
        let elements = parsed.elements;
        let period = elements.period();
        let obj_name = parsed.object_name.clone();
        (OrbitSpec::ElementSet { elements }, period, obj_name)
    } else if let (Some(l1), Some(l2)) = (tle_line1, tle_line2) {
        let text = format!("{l1}\n{l2}");
        let parsed = arika::tle::parse(&text).map_err(|e| format!("Failed to parse TLE: {e}"))?;
        let elements = parsed.elements;
        let period = elements.period();
        let obj_name = parsed.object_name.clone();
        (OrbitSpec::ElementSet { elements }, period, obj_name)
    } else {
        let alt = altitude.unwrap_or(400.0);
        let r0 = body.properties().radius + alt;
        let period = 2.0 * std::f64::consts::PI * (r0.powi(3) / mu).sqrt();
        let inc = inclination.unwrap_or(0.0).to_radians();
        let ra = raan.unwrap_or(0.0).to_radians();
        (
            OrbitSpec::Circular {
                altitude: alt,
                r0,
                inclination: inc,
                raan: ra,
            },
            period,
            None,
        )
    };

    if id.is_empty() {
        id = "auto".to_string();
    }

    Ok(SatelliteSpec {
        id,
        name: name.or(derived_name),
        orbit,
        period,
        ballistic_coeff,
        srp_area_to_mass,
        srp_cr,
        // The `--sat` shorthand carries no attitude keys, so a disturbance
        // selection here could never take effect. Panel geometry is nested, so
        // it has no key=value spelling either.
        disturbances: orts::setup::DisturbanceTorques::default(),
        panels: None,
        attitude_config: None, // CLI --sat does not yet support attitude; use config file
        shape: None,
        controller_config: None,
        sensors: None,
        rw_config: None,
        mtq_config: None,
        thruster_config: None,
        joint_devices: Default::default(),
        streams: Vec::new(),
    })
}

pub fn parse_body(s: &str) -> KnownBody {
    try_parse_body(s).unwrap_or_else(|| panic!("Unknown body: {s}"))
}

/// Non-panicking body lookup, sharing the same name table as [`parse_body`].
/// Used by config validation to reject an unknown body up front (with a clear
/// error) instead of panicking later when the params are built.
pub fn try_parse_body(s: &str) -> Option<KnownBody> {
    Some(match s {
        "sun" => KnownBody::Sun,
        "mercury" => KnownBody::Mercury,
        "venus" => KnownBody::Venus,
        "earth" => KnownBody::Earth,
        "moon" => KnownBody::Moon,
        "mars" => KnownBody::Mars,
        "jupiter" => KnownBody::Jupiter,
        "saturn" => KnownBody::Saturn,
        "uranus" => KnownBody::Uranus,
        "neptune" => KnownBody::Neptune,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_with_a_control_character_is_refused() {
        for id in ["a\nb", "a\rb", "a\tb"] {
            let error = validate_id(id).expect_err(id);
            assert!(error.contains("control character"), "{error}");
        }
        assert!(validate_id("alpha,beta").is_ok());
        assert!(validate_id("衛星").is_ok());
    }

    #[test]
    fn parse_sat_spec_circular_altitude() {
        let spec = parse_sat_spec("altitude=800,id=sso", KnownBody::Earth, arika::earth::MU)
            .expect("a valid spec");
        assert_eq!(spec.id, "sso");
        assert!(
            matches!(spec.orbit, OrbitSpec::Circular { altitude, .. } if (altitude - 800.0).abs() < 1e-9)
        );
        assert!(spec.period > 0.0);
    }

    #[test]
    fn parse_sat_spec_default_id() {
        let spec = parse_sat_spec("altitude=600", KnownBody::Earth, arika::earth::MU)
            .expect("a valid spec");
        assert!(!spec.id.is_empty());
    }

    #[test]
    fn parse_sat_spec_with_name() {
        let spec = parse_sat_spec(
            "altitude=800,id=sso,name=SSO 800km",
            KnownBody::Earth,
            arika::earth::MU,
        )
        .expect("a valid spec");
        assert_eq!(spec.id, "sso");
        assert_eq!(spec.name.as_deref(), Some("SSO 800km"));
    }

    #[test]
    fn parse_sat_spec_tle_lines() {
        let spec = parse_sat_spec(
            "tle-line1=1 25544U 98067A   24079.50000000  .00016717  00000-0  30000-4 0  9996,tle-line2=2 25544  51.6400 208.6520 0007417  35.3910 324.7580 15.49561654480008,id=iss",
            KnownBody::Earth,
            arika::earth::MU,
        ).expect("a valid spec");
        assert_eq!(spec.id, "iss");
        assert!(matches!(spec.orbit, OrbitSpec::ElementSet { .. }));
    }

    #[test]
    fn satellite_spec_initial_state_circular() {
        let spec = parse_sat_spec("altitude=400,id=test", KnownBody::Earth, arika::earth::MU)
            .expect("a valid spec");
        let mu = KnownBody::Earth.properties().mu;
        let state = spec.initial_state(mu, None).unwrap();
        let r = state.position().magnitude();
        let expected_r = 6378.137 + 400.0;
        assert!(
            (r - expected_r).abs() < 1e-6,
            "r = {r}, expected {expected_r}"
        );
    }

    #[test]
    fn satellite_spec_initial_state_inclined() {
        let mu = KnownBody::Earth.properties().mu;
        let spec = parse_sat_spec(
            "altitude=800,inclination=98.6,id=sso-test",
            KnownBody::Earth,
            arika::earth::MU,
        )
        .expect("a valid spec");
        let state = spec.initial_state(mu, None).unwrap();

        let r = state.position().magnitude();
        let expected_r = 6378.137 + 800.0;
        assert!(
            (r - expected_r).abs() < 1e-6,
            "r = {r}, expected {expected_r}"
        );

        let v = state.velocity().magnitude();
        let expected_v = (mu / expected_r).sqrt();
        assert!(
            (v - expected_v).abs() < 1e-6,
            "v = {v}, expected {expected_v}"
        );

        let h = state.position().cross(state.velocity());
        let i = (h[2] / h.magnitude()).acos();
        let expected_i = 98.6_f64.to_radians();
        assert!(
            (i - expected_i).abs() < 1e-10,
            "inclination = {:.4}°, expected {:.4}°",
            i.to_degrees(),
            expected_i.to_degrees()
        );
    }

    #[test]
    fn satellite_spec_initial_state_inclined_with_raan() {
        let mu = KnownBody::Earth.properties().mu;
        let spec = parse_sat_spec(
            "altitude=400,inclination=51.6,raan=90,id=iss-like",
            KnownBody::Earth,
            arika::earth::MU,
        )
        .expect("a valid spec");
        let state = spec.initial_state(mu, None).unwrap();

        let h = state.position().cross(state.velocity());
        let i = (h[2] / h.magnitude()).acos();
        assert!(
            (i - 51.6_f64.to_radians()).abs() < 1e-10,
            "inclination = {:.4}°, expected 51.6°",
            i.to_degrees()
        );

        let k = nalgebra::Vector3::new(0.0, 0.0, 1.0);
        let n = k.cross(&h);
        let raan = n[1].atan2(n[0]);
        let raan = if raan < 0.0 {
            raan + 2.0 * std::f64::consts::PI
        } else {
            raan
        };
        assert!(
            (raan - 90.0_f64.to_radians()).abs() < 1e-10,
            "RAAN = {:.4}°, expected 90°",
            raan.to_degrees()
        );
    }

    #[test]
    fn satellite_spec_initial_state_equatorial_default() {
        let mu = KnownBody::Earth.properties().mu;
        let spec = parse_sat_spec("altitude=400,id=test", KnownBody::Earth, arika::earth::MU)
            .expect("a valid spec");
        let state = spec.initial_state(mu, None).unwrap();
        assert!(
            state.position()[2].abs() < 1e-10,
            "equatorial orbit should have z ≈ 0, got {}",
            state.position()[2]
        );
    }

    #[test]
    fn satellite_spec_entity_path() {
        let spec = parse_sat_spec("altitude=400,id=my-sat", KnownBody::Earth, arika::earth::MU)
            .expect("a valid spec");
        let path = spec.entity_path();
        assert_eq!(path.to_string(), "/world/sat/my-sat");
    }

    /// Two `--sat` flags with the same id resolve to one entity path, so the
    /// fleet has to be rejected as a whole — no single flag is wrong.
    #[test]
    fn ensure_unique_ids_rejects_a_repeated_id() {
        let specs = [
            parse_sat_spec("altitude=400,id=a", KnownBody::Earth, arika::earth::MU)
                .expect("a valid spec"),
            parse_sat_spec("altitude=800,id=a", KnownBody::Earth, arika::earth::MU)
                .expect("a valid spec"),
        ];
        assert_eq!(
            specs[0].entity_path().to_string(),
            specs[1].entity_path().to_string(),
            "the collision this guards is the shared entity path"
        );
        let err = ensure_unique_ids(&specs).expect_err("a repeated id must be rejected");
        assert!(err.contains("duplicate satellite id 'a'"), "msg: {err}");
    }

    #[test]
    fn ensure_unique_ids_accepts_distinct_ids() {
        let specs = [
            parse_sat_spec("altitude=400,id=a", KnownBody::Earth, arika::earth::MU)
                .expect("a valid spec"),
            parse_sat_spec("altitude=800,id=b", KnownBody::Earth, arika::earth::MU)
                .expect("a valid spec"),
        ];
        ensure_unique_ids(&specs).expect("distinct ids must be accepted");
    }

    /// A spec with a part `parse_sat_spec` would not read is refused, rather
    /// than run as a different orbit (#558).
    ///
    /// Measured before: `altitude800` ran the default 400 km orbit,
    /// `inclination51.6` left the inclination at 0, and a lone `tle-line1`
    /// ran a 400 km circle, all with exit 0.
    #[test]
    fn a_spec_with_a_part_it_would_not_read_is_refused() {
        const L1: &str = "1 25544U 98067A   24079.50000000  .00016717  00000-0  30000-4 0  9996";
        const L2: &str = "2 25544  51.6400 208.6520 0007417  35.3910 324.7580 15.49561654480008";
        for (spec, says) in [
            ("altitude800".to_string(), "altitude800"),
            (
                "altitude=800,inclination51.6".to_string(),
                "inclination51.6",
            ),
            (format!("tle-line1={L1}"), "tle-line2"),
            (format!("tle-line2={L2}"), "tle-line1"),
            ("altitude=400,altitude=800".to_string(), "altitude"),
            (
                format!("altitude=800,tle-line1={L1},tle-line2={L2}"),
                "altitude",
            ),
            ("inclination=51.6,norad-id=25544".to_string(), "norad-id"),
        ] {
            let err = match parse_sat_spec(&spec, KnownBody::Earth, arika::earth::MU) {
                Err(e) => e,
                Ok(_) => panic!("{spec} must be refused"),
            };
            assert!(err.contains(says), "{spec}: {err}");
        }
    }

    /// What the spec may still leave out: a trailing comma, and the circular
    /// orbit's keys, which have defaults.
    #[test]
    fn a_spec_may_leave_out_what_has_a_default() {
        for spec in ["altitude=800,", "inclination=51.6", "id=a"] {
            parse_sat_spec(spec, KnownBody::Earth, arika::earth::MU)
                .unwrap_or_else(|e| panic!("{spec}: {e}"));
        }
    }
}
