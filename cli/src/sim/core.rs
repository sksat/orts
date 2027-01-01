use std::collections::HashMap;

use std::ops::ControlFlow;

use orts::OrbitalState;
use orts::group::HasPosition;
use orts::orbital::OrbitalSystem;
use orts::orbital::gravity::GravityField;
use orts::orbital::kepler::KeplerianElements;
use orts::perturbations::ThirdBodyGravity;
use orts::record::entity_path::EntityPath;
use orts::setup::{SatelliteParams, build_spacecraft_dynamics};
use orts::spacecraft::SpacecraftDynamics;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::config::AttitudeConfig;
use crate::satellite::{OrbitSpec, SatelliteSpec};
use crate::sim::params::SimParams;

/// Attitude telemetry payload for WebSocket protocol.
///
/// Encapsulates quaternion and angular velocity as a single unit to prevent
/// half-populated states. The `source` field distinguishes how the attitude
/// was produced (propagated dynamics vs. derived).
#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[ts(export)]
pub struct AttitudePayload {
    /// Body-to-inertial quaternion [w, x, y, z] (Hamilton scalar-first).
    pub quaternion_wxyz: [f64; 4],
    /// Angular velocity in body frame [rad/s].
    pub angular_velocity_body: [f64; 3],
    /// How this attitude was produced.
    pub source: AttitudeSource,
    /// Reaction wheel angular momentum [N·m·s] per wheel (if RW is present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rw_momentum: Option<Vec<f64>>,
}

/// What one model does to a satellite with an attitude, in its body frame.
///
/// A list rather than a map keyed by name, because
/// [`Model::name`](orts::model::Model::name) is not unique: two models of one
/// spacecraft can answer the same name, and a map would keep whichever came
/// last. The order is the order the models are evaluated in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[ts(export)]
pub struct ModelLoad {
    /// The model's own name, as `Model::name` gives it.
    ///
    /// Which model produced a load is the thing a reader of a torque is
    /// checking; `force` is the name the physical force goes by.
    pub model: String,
    /// The force this model computes, by the name `accelerations` has it under:
    /// `"drag"` for `panel_drag`.
    pub force: String,
    /// Force on the satellite [N].
    pub force_body_n: [f64; 3],
    /// Torque about the centre of mass [N·m].
    pub torque_body_nm: [f64; 3],
    /// The force on each panel that has one, for a model that sums over the
    /// satellite's panels. They add up to `force_body_n`. Omitted from the wire
    /// when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<_>", optional)]
    pub panels: Vec<PanelLoad>,
}

/// The force on one panel of a satellite, in its body frame.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[ts(export)]
pub struct PanelLoad {
    /// The panel, counted from 0 in the order the simulation holds them. A
    /// two-sided `[[satellites.panels]]` entry is two of them, front then back.
    pub panel: usize,
    /// Where the force acts, from the centre of mass [m]: the centroid of the
    /// exposed part of the panel.
    pub point_body_m: [f64; 3],
    /// Force on the satellite [N].
    pub force_body_n: [f64; 3],
}

impl ModelLoad {
    /// The load of the model called `model`, under the name of its force.
    pub fn new(
        model: String,
        force_body_n: [f64; 3],
        torque_body_nm: [f64; 3],
        panels: Vec<PanelLoad>,
    ) -> Self {
        Self {
            force: force_channel(&model).to_string(),
            model,
            force_body_n,
            torque_body_nm,
            panels,
        }
    }
}

/// Where one joint of a satellite is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[ts(export)]
pub struct JointState {
    /// The `joint` of the config.
    pub name: String,
    /// How far it has turned [rad].
    pub rotation_rad: f64,
}

/// One mechanism of a satellite.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[ts(export)]
pub struct MechanismState {
    pub name: String,
    /// Whether it has failed. The flight software is not told.
    pub faulted: bool,
}

/// How the attitude data was produced.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[ts(export)]
pub enum AttitudeSource {
    #[serde(rename = "propagated")]
    Propagated,
}

/// Viewer marker shape a satellite is rendered with when it has no 3D model.
///
/// Display concern only — carried from config through `SatelliteInfo` so a sim can
/// declare its preferred shape; the viewer may still override it per satellite.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[ts(export)]
pub enum MarkerShape {
    /// Featureless sphere (orientation not shown).
    #[serde(rename = "sphere")]
    Sphere,
    /// XYZ orientation cube (faces colored per body axis).
    #[serde(rename = "axes-cube")]
    AxesCube,
}

/// A single state snapshot used in history messages.
#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[ts(export)]
pub struct HistoryState {
    #[ts(type = "string")]
    pub entity_path: EntityPath,
    pub t: f64,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub semi_major_axis: f64,
    pub eccentricity: f64,
    pub inclination: f64,
    pub raan: f64,
    pub argument_of_periapsis: f64,
    pub true_anomaly: f64,
    /// Pre-computed derived values for chart display.
    #[serde(default)]
    pub altitude: f64,
    #[serde(default)]
    pub specific_energy: f64,
    #[serde(default)]
    pub angular_momentum: f64,
    #[serde(default)]
    pub velocity_mag: f64,
    /// Per-force acceleration magnitudes [km/s²]: "gravity", "drag", "srp", etc.
    /// Omitted from the wire when empty.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    #[ts(as = "Option<_>", optional)]
    pub accelerations: HashMap<String, f64>,
    /// Each model's force and torque in the body frame, one entry per model.
    ///
    /// Every model appears, including one that only produces an acceleration:
    /// its torque is a measured zero, which is what a reader checking whether a
    /// disturbance is acting needs to see. Empty means the satellite has no
    /// models at all — an orbit-only satellite, or a sample taken before any
    /// were evaluated — and is omitted from the wire.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<_>", optional)]
    pub model_loads: Vec<ModelLoad>,
    /// Attitude telemetry (present only when SpacecraftDynamics is used).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub attitude: Option<AttitudePayload>,
    /// The joints that mechanisms move. Omitted from the wire when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<_>", optional)]
    pub joints: Vec<JointState>,
    /// The mechanisms that move them. Omitted from the wire when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<_>", optional)]
    pub mechanisms: Vec<MechanismState>,
}

impl HistoryState {
    /// The same sample with the satellite's joints and mechanisms.
    pub fn with_mechanisms(self, joints: Vec<JointState>, mechanisms: Vec<MechanismState>) -> Self {
        Self {
            joints,
            mechanisms,
            ..self
        }
    }
}

/// What every model is doing to a spacecraft at one sample.
///
/// The two breakdowns travel together because they are read together and are
/// filled from the same dynamics: `accelerations` is a channel per physical
/// force, `per_model` an entry per model. Bundling them keeps the constructors
/// below from growing another positional argument.
#[derive(Default, Clone, Debug)]
pub struct ModelLoads {
    /// Per-force acceleration magnitudes [km/s²].
    pub accelerations: HashMap<String, f64>,
    /// Each model's force and torque in the body frame.
    pub per_model: Vec<ModelLoad>,
}

impl ModelLoads {
    /// Accelerations alone, for a satellite with no attitude to disturb.
    pub fn accelerations(accelerations: HashMap<String, f64>) -> Self {
        Self {
            accelerations,
            per_model: Vec::new(),
        }
    }
}

/// Create a HistoryState from position/velocity, computing Keplerian elements and derived values.
#[allow(clippy::too_many_arguments)]
pub fn make_history_state(
    entity_path: EntityPath,
    t: f64,
    pos: &nalgebra::Vector3<f64>,
    vel: &nalgebra::Vector3<f64>,
    mu: f64,
    body_radius: f64,
    loads: ModelLoads,
    attitude: Option<AttitudePayload>,
) -> HistoryState {
    let ModelLoads {
        accelerations,
        per_model,
    } = loads;
    let elements = KeplerianElements::from_state_vector(pos, vel, mu);
    let r_mag = pos.magnitude();
    let v_mag = vel.magnitude();
    let h = pos.cross(vel);
    HistoryState {
        entity_path,
        t,
        position: [pos.x, pos.y, pos.z],
        velocity: [vel.x, vel.y, vel.z],
        semi_major_axis: elements.semi_major_axis,
        eccentricity: elements.eccentricity,
        inclination: elements.inclination,
        raan: elements.raan,
        argument_of_periapsis: elements.argument_of_periapsis,
        true_anomaly: elements.true_anomaly,
        altitude: r_mag - body_radius,
        specific_energy: v_mag * v_mag / 2.0 - mu / r_mag,
        angular_momentum: h.magnitude(),
        velocity_mag: v_mag,
        accelerations,
        model_loads: per_model,
        attitude,
        joints: Vec::new(),
        mechanisms: Vec::new(),
    }
}

/// Downsample a list of states to at most `max_points`, always preserving first and last.
///
/// Generic so that a test can count the clones: with only `T: Clone`, cloning an
/// element is the one way to read it.
pub fn downsample_states<T: Clone>(states: &[T], max_points: usize) -> Vec<T> {
    let n = states.len();
    if n <= max_points || max_points < 2 {
        return states.to_vec();
    }

    let mut result = Vec::with_capacity(max_points);
    result.push(states[0].clone());

    let interior = max_points - 2;
    for i in 1..=interior {
        let idx = i * (n - 1) / (interior + 1);
        result.push(states[idx].clone());
    }

    result.push(states[n - 1].clone());
    result
}

/// Compute acceleration breakdown as a HashMap from an OrbitalSystem.
pub fn accel_breakdown(
    system: &OrbitalSystem,
    t: f64,
    state: &OrbitalState,
) -> HashMap<String, f64> {
    system
        .acceleration_breakdown(t, state)
        .into_iter()
        .map(|(name, mag)| (name.to_string(), mag))
        .collect()
}

/// Every breakdown for the wire, from one evaluation of every model.
///
/// Telemetry reports them at one sample, and evaluating every model twice for
/// that would double the panel models' shadow geometry, which is most of their
/// cost.
pub fn spacecraft_loads(
    dynamics: &orts::spacecraft::SpacecraftDynamics<Box<dyn orts::orbital::gravity::GravityField>>,
    t: f64,
    state: &orts::effector::AugmentedState<orts::spacecraft::SpacecraftState>,
) -> ModelLoads {
    let breakdown = dynamics.load_breakdown(t, state);
    ModelLoads {
        accelerations: breakdown
            .accelerations
            .into_iter()
            .map(|(name, mag)| (force_channel(name).to_string(), mag))
            .collect(),
        // The breakdown lists the models in one order, three times.
        per_model: breakdown
            .torques
            .into_iter()
            .zip(breakdown.forces)
            .zip(breakdown.surface_loads)
            .map(|(((model, torque), (_, force)), (_, surface))| {
                ModelLoad::new(
                    model.to_string(),
                    force.into_inner().into(),
                    torque.into_inner().into(),
                    surface
                        .into_iter()
                        .map(|load| PanelLoad {
                            panel: load.panel,
                            point_body_m: load.point_body.into_inner().into(),
                            force_body_n: load.force_body.into_inner().into(),
                        })
                        .collect(),
                )
            })
            .collect(),
    }
}

/// Report a panel model under the name of the force it computes.
///
/// `accelerations` on the wire is a channel per physical force, not per model:
/// `PanelSrp` and the cannonball `SolarRadiationPressure` are two ways of
/// computing the same solar radiation pressure, and config rejects having both
/// on one satellite, so one channel serves either. The viewer's columns and its
/// four-term perturbation total are keyed on these names.
///
/// Which model produced it is carried by `SatelliteInfo::perturbations`, whose
/// business is model names.
pub fn force_channel(model_name: &str) -> &str {
    match model_name {
        "panel_drag" => "drag",
        "panel_srp" => "srp",
        other => other,
    }
}

/// Convert a SatelliteSpec to SatelliteParams for OrbitalSystem construction.
pub fn sat_params(spec: &SatelliteSpec) -> SatelliteParams {
    let has_bstar_drag = matches!(&spec.orbit, OrbitSpec::ElementSet { elements, .. } if elements.fields().bstar.abs() > 1e-15);
    SatelliteParams {
        has_drag: has_bstar_drag || spec.ballistic_coeff.is_some(),
        ballistic_coeff: spec.ballistic_coeff,
        srp_area_to_mass: spec.srp_area_to_mass,
        srp_cr: spec.srp_cr,
        disturbances: spec.disturbances,
        shape: spec.panels.clone(),
    }
}

/// Build the dynamics for one attitude satellite.
///
/// The single place any entry point turns a spec into `SpacecraftDynamics`, so
/// `orts run` and `orts serve` cannot end up with different model sets for the
/// same config. They could before: each added the gravity-gradient torque on
/// its own line, and a third such line sat in `run` after the other two moved
/// into `orts::setup`, so `run` evaluated the torque twice and ignored
/// `gravity_gradient = false`.
pub fn spacecraft_dynamics_for(
    spec: &SatelliteSpec,
    att: &AttitudeConfig,
    params: &SimParams,
    third_bodies: &[ThirdBodyGravity],
) -> Result<SpacecraftDynamics<Box<dyn GravityField>>, String> {
    if spec.disturbances.residual_dipole.is_some()
        && !orts::magnetic::field_is_modelled(params.body)
    {
        log::warn!(
            "{}: residual_dipole has no magnetic field model for {} (only Earth's is \
             modelled), so its torque is zero",
            spec.id,
            params.body.properties().name
        );
    }
    build_spacecraft_dynamics(
        &params.body,
        params.central_gravity(),
        params.epoch,
        &sat_params(spec),
        third_bodies,
        att.inertia_matrix(),
        params.build_atmosphere_model(),
    )
    .map_err(|e| format!("solar force models: {e}"))
}

/// How far apart [s] the states are that an adaptive integrator is asked about
/// for surface impact, atmospheric entry and ground-station contacts.
///
/// Its steps can be minutes wide, so their ends alone would pass over a contact
/// or an entry that lasts for less. 10 s is the `dt` the CLI defaults to: a
/// satellite in low orbit moves about 75 km.
pub const EVENT_SAMPLE_INTERVAL_S: f64 = 10.0;

/// Terminate a satellite on surface impact or atmospheric entry.
///
/// Generic over the state so the orbit-only, spacecraft and controlled paths
/// share one termination rule: all three only need the position.
pub fn body_event_checker<S: HasPosition>(
    params: &SimParams,
) -> impl Fn(f64, &S) -> ControlFlow<String> + Send + 'static {
    let props = params.body.properties();
    let body_radius = props.radius;
    let atmosphere_altitude = props.atmosphere_altitude;
    move |_t: f64, state: &S| {
        let r = state.position().magnitude();
        if r < body_radius {
            ControlFlow::Break(format!("collision at {:.1} km altitude", r - body_radius))
        } else if let Some(atm_alt) = atmosphere_altitude {
            if r < body_radius + atm_alt {
                ControlFlow::Break(format!(
                    "atmospheric entry at {:.1} km altitude",
                    r - body_radius
                ))
            } else {
                ControlFlow::Continue(())
            }
        } else {
            ControlFlow::Continue(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orts::record::entity_path::EntityPath;

    const TEST_MU: f64 = 398600.4418;
    const TEST_BODY_RADIUS: f64 = 6378.137;

    #[test]
    fn history_state_has_entity_path() {
        let hs = make_history_state(
            EntityPath::parse("/world/sat/test-sat"),
            10.0,
            &nalgebra::Vector3::new(6778.0, 0.0, 0.0),
            &nalgebra::Vector3::new(0.0, 7.669, 0.0),
            TEST_MU,
            TEST_BODY_RADIUS,
            ModelLoads::default(),
            None,
        );
        assert_eq!(hs.entity_path, EntityPath::parse("/world/sat/test-sat"));
        assert!((hs.t - 10.0).abs() < 1e-9);
        assert!(hs.attitude.is_none());
    }

    #[test]
    fn history_state_entity_path_serialized() {
        let hs = make_history_state(
            EntityPath::parse("/world/sat/my-sat"),
            5.0,
            &nalgebra::Vector3::new(6778.0, 0.0, 0.0),
            &nalgebra::Vector3::new(0.0, 7.669, 0.0),
            TEST_MU,
            TEST_BODY_RADIUS,
            ModelLoads::default(),
            None,
        );
        let json = serde_json::to_string(&hs).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["entity_path"], "/world/sat/my-sat");
        // attitude should be absent (skip_serializing_if)
        assert!(v.get("attitude").is_none());
    }

    #[test]
    fn attitude_payload_roundtrip() {
        let payload = AttitudePayload {
            quaternion_wxyz: [1.0, 0.0, 0.0, 0.0],
            angular_velocity_body: [0.01, -0.02, 0.03],
            source: AttitudeSource::Propagated,
            rw_momentum: None,
        };
        let json = serde_json::to_string(&payload).unwrap();
        let deserialized: AttitudePayload = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.quaternion_wxyz, payload.quaternion_wxyz);
        assert_eq!(
            deserialized.angular_velocity_body,
            payload.angular_velocity_body
        );
        assert_eq!(deserialized.source, AttitudeSource::Propagated);
    }

    #[test]
    fn history_state_with_attitude() {
        let attitude = Some(AttitudePayload {
            quaternion_wxyz: [0.707, 0.0, 0.707, 0.0],
            angular_velocity_body: [0.0, 0.1, 0.0],
            source: AttitudeSource::Propagated,
            rw_momentum: None,
        });
        let hs = make_history_state(
            EntityPath::parse("/world/sat/att-sat"),
            20.0,
            &nalgebra::Vector3::new(6778.0, 0.0, 0.0),
            &nalgebra::Vector3::new(0.0, 7.669, 0.0),
            TEST_MU,
            TEST_BODY_RADIUS,
            ModelLoads::default(),
            attitude,
        );
        assert!(hs.attitude.is_some());
        let att = hs.attitude.unwrap();
        assert!((att.quaternion_wxyz[0] - 0.707).abs() < 1e-9);

        // Serialization should include attitude
        let hs2 = make_history_state(
            EntityPath::parse("/world/sat/att-sat"),
            20.0,
            &nalgebra::Vector3::new(6778.0, 0.0, 0.0),
            &nalgebra::Vector3::new(0.0, 7.669, 0.0),
            TEST_MU,
            TEST_BODY_RADIUS,
            ModelLoads::default(),
            Some(AttitudePayload {
                quaternion_wxyz: [0.707, 0.0, 0.707, 0.0],
                angular_velocity_body: [0.0, 0.1, 0.0],
                source: AttitudeSource::Propagated,
                rw_momentum: None,
            }),
        );
        let json = serde_json::to_string(&hs2).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(v.get("attitude").is_some());
        assert_eq!(v["attitude"]["source"], "propagated");
    }

    #[test]
    fn attitude_payload_deserialize_from_json() {
        let json = r#"{"quaternion_wxyz":[1,0,0,0],"angular_velocity_body":[0,0,0],"source":"propagated"}"#;
        let payload: AttitudePayload = serde_json::from_str(json).unwrap();
        assert_eq!(payload.quaternion_wxyz, [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(payload.source, AttitudeSource::Propagated);
    }

    /// The loads travel as a list, because `Model::name` is not unique:
    /// two models answering one name would collapse into a single entry in a
    /// map, and the second one's load would be the only one to arrive.
    #[test]
    fn two_models_of_one_name_both_reach_the_wire() {
        let state = HistoryState {
            model_loads: vec![
                ModelLoad::new("thruster".to_string(), [0.0; 3], [1.0, 0.0, 0.0], vec![]),
                ModelLoad::new("thruster".to_string(), [0.0; 3], [0.0, 2.0, 0.0], vec![]),
            ],
            ..make_history_state(
                EntityPath::parse("/world/sat/two"),
                0.0,
                &nalgebra::Vector3::new(6778.0, 0.0, 0.0),
                &nalgebra::Vector3::new(0.0, 7.669, 0.0),
                TEST_MU,
                TEST_BODY_RADIUS,
                ModelLoads::default(),
                None,
            )
        };
        let json = serde_json::to_string(&state).unwrap();
        let back: HistoryState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.model_loads.len(), 2, "both entries survive: {json}");
        assert_eq!(back.model_loads[1].torque_body_nm, [0.0, 2.0, 0.0]);
    }

    /// A sample with no model leaves the field off the wire, so a reader can
    /// tell "no model produces a load" from a measured zero.
    #[test]
    fn a_sample_without_loads_omits_the_field() {
        let state = make_history_state(
            EntityPath::parse("/world/sat/quiet"),
            0.0,
            &nalgebra::Vector3::new(6778.0, 0.0, 0.0),
            &nalgebra::Vector3::new(0.0, 7.669, 0.0),
            TEST_MU,
            TEST_BODY_RADIUS,
            ModelLoads::default(),
            None,
        );
        let json = serde_json::to_string(&state).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value.get("model_loads").is_none(), "{json}");

        // And a zero torque a model did report is on the wire as zero.
        let measured = HistoryState {
            model_loads: vec![ModelLoad::new(
                "gravity_gradient".to_string(),
                [0.0; 3],
                [0.0, 0.0, 0.0],
                vec![],
            )],
            ..state
        };
        let json = serde_json::to_string(&measured).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["model_loads"][0]["model"], "gravity_gradient");
    }
}
