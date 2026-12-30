use std::collections::HashMap;

use orts::record::entity_path::EntityPath;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::pacing::Pacing;
use crate::config::{SatelliteConfig, SimConfig};
use crate::satellite::SatelliteInfo;
use crate::sim::core::HistoryState;

/// Client-to-server WebSocket message, sent as a text message.
///
/// A binary message on `/ws` is not one of these: it is a controller
/// component, answered with `controller_uploaded` or `error`.
///
/// The `#[derive(TS)]` here (and on every type reachable from this enum)
/// generates the TypeScript wire types consumed by the viewer; see
/// `viewer/src/protocol/generated/`. Regenerate with `cargo test -p orts-cli`.
#[derive(Deserialize, Debug, TS)]
#[serde(tag = "type")]
#[ts(export)]
pub enum ClientMessage {
    #[serde(rename = "query_range")]
    QueryRange {
        t_min: f64,
        t_max: f64,
        #[ts(optional)]
        max_points: Option<usize>,
        #[ts(optional, type = "string")]
        entity_path: Option<EntityPath>,
    },
    /// Start a simulation from idle state.
    ///
    /// `pacing` is how fast it runs against the wall clock; left out, the
    /// server's own (`orts serve --realtime`, else accelerated). It is not a
    /// `SimConfig` key: the config describes the simulation, which `orts run`
    /// reads as well, while the pacing is how `orts serve` plays it out.
    #[serde(rename = "start_simulation")]
    StartSimulation {
        config: Box<SimConfig>,
        #[serde(default)]
        #[ts(optional)]
        pacing: Option<Pacing>,
    },
    /// Add a satellite to a running simulation.
    #[serde(rename = "add_satellite")]
    AddSatellite {
        #[serde(flatten)]
        satellite: Box<SatelliteConfig>,
    },
    /// Pause a running simulation.
    #[serde(rename = "pause_simulation")]
    PauseSimulation,
    /// Resume a paused simulation.
    #[serde(rename = "resume_simulation")]
    ResumeSimulation,
    /// Terminate the simulation and return to idle.
    #[serde(rename = "terminate_simulation")]
    TerminateSimulation,
}

/// The keys a variant reads beside the `type` tag, or `None` where there is
/// nothing to compare against.
///
/// `serde_ignored` cannot see inside an internally tagged enum, so
/// [`crate::config::unread_client_message_keys`] compares a message's own keys
/// against this list to find the ones nothing reads. It lives here so that a
/// field added to a variant above and not listed here is one line away rather
/// than one file away — miss it and that field's typos go back to being
/// dropped in silence.
///
/// `None` for `add_satellite`, whose whole envelope is the flattened
/// `SatelliteConfig` that function inspects as a payload, and for a `type` no
/// variant answers to, which fails to deserialize and is reported as an error.
pub fn variant_envelope_keys(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "query_range" => Some(&["t_min", "t_max", "max_points", "entity_path"]),
        "start_simulation" => Some(&["config", "pacing"]),
        "pause_simulation" | "resume_simulation" | "terminate_simulation" => Some(&[]),
        _ => None,
    }
}

/// Server-to-client WebSocket message.
// `State` is much larger than the other variants, which for an enum held in
// bulk would waste the difference on every element. This one is built, written
// to a socket as JSON, and dropped — nothing stores a `WsMessage`, and boxing
// the payload would put an allocation on the path of every sample instead.
#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Clone, Debug, TS)]
#[serde(tag = "type")]
#[ts(export)]
pub enum WsMessage {
    /// Simulation metadata sent once when a client connects.
    #[serde(rename = "info")]
    Info {
        mu: f64,
        dt: f64,
        output_interval: f64,
        stream_interval: f64,
        central_body: String,
        central_body_radius: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        epoch_jd: Option<f64>,
        satellites: Vec<SatelliteInfo>,
        /// The pacing the simulation runs at. `orts serve` always sends it;
        /// `orts replay`, which plays a recording and runs no simulation,
        /// leaves it out.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        pacing: Option<Pacing>,
    },
    /// A single simulation state snapshot.
    #[serde(rename = "state")]
    State {
        #[ts(type = "string")]
        entity_path: EntityPath,
        t: f64,
        position: [f64; 3],
        velocity: [f64; 3],
        semi_major_axis: f64,
        eccentricity: f64,
        inclination: f64,
        raan: f64,
        argument_of_periapsis: f64,
        true_anomaly: f64,
        /// Pre-computed derived values for chart display (avoids client-side recomputation).
        altitude: f64,
        specific_energy: f64,
        angular_momentum: f64,
        velocity_mag: f64,
        /// Omitted from the wire when empty.
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        #[ts(as = "Option<_>", optional)]
        accelerations: HashMap<String, f64>,
        /// Each model's force and torque in the body frame, one entry per model.
        ///
        /// Every model appears, including one that only produces an
        /// acceleration: its torque is a measured zero. A list rather than a map,
        /// because `Model::name` is not unique. Omitted from the wire when the
        /// satellite has no models at all.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(as = "Option<_>", optional)]
        model_loads: Vec<crate::sim::core::ModelLoad>,
        /// Attitude telemetry (present only when SpacecraftDynamics is used).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        attitude: Option<crate::sim::core::AttitudePayload>,
        /// The joints that mechanisms move. Omitted from the wire when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(as = "Option<_>", optional)]
        joints: Vec<crate::sim::core::JointState>,
        /// The mechanisms that move them. Omitted from the wire when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(as = "Option<_>", optional)]
        mechanisms: Vec<crate::sim::core::MechanismState>,
    },
    /// Bounded history overview sent on connect.
    ///
    /// The server is deliberately time-range-agnostic: it ships a fixed
    /// downsampled overview of the full simulation (capped at
    /// `OVERVIEW_MAX_POINTS_PER_ENTITY` per satellite) regardless of how
    /// long it has been running. Clients that need higher-resolution data
    /// for a specific display window pull it via a follow-up
    /// [`ClientMessage::QueryRange`] request. See
    /// [`HistoryBuffer::overview`](crate::commands::serve::history::HistoryBuffer::overview)
    /// for the incrementally-maintained cache that makes the handshake
    /// O(1) in sim duration.
    #[serde(rename = "history")]
    History { states: Vec<HistoryState> },
    /// Response to a client query_range request.
    #[serde(rename = "query_range_response")]
    QueryRangeResponse {
        t_min: f64,
        t_max: f64,
        states: Vec<HistoryState>,
    },
    /// Notification that a satellite's simulation has terminated.
    #[serde(rename = "simulation_terminated")]
    SimulationTerminated {
        #[ts(type = "string")]
        entity_path: EntityPath,
        t: f64,
        reason: String,
    },
    /// Server status (sent on connect when idle).
    #[serde(rename = "status")]
    Status {
        state: String,
        /// The pacing a `start_simulation` that names none runs at. Sent with
        /// the `idle` status a connection opens with; left out of the status
        /// changes broadcast while a simulation runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        default_pacing: Option<Pacing>,
    },
    /// Confirmation that a satellite was added.
    #[serde(rename = "satellite_added")]
    SatelliteAdded { satellite: SatelliteInfo, t: f64 },
    /// Notification that high-resolution textures are now available for a body.
    #[serde(rename = "textures_ready")]
    TexturesReady { body: String },
    /// The connection kept the controller component its client sent as a
    /// binary message. A controller config on the same connection names it by
    /// `sha256`. Kept means stored: whether it compiles and runs is found out
    /// when a controller is built from it.
    #[serde(rename = "controller_uploaded")]
    ControllerUploaded {
        /// SHA-256 of the bytes, 64 lowercase hexadecimal digits.
        sha256: String,
        /// Length of the component in bytes.
        size: usize,
    },
    /// Error response.
    #[serde(rename = "error")]
    Error { message: String },
}

/// A sample as it is sent while the simulation runs: the same fields as in a
/// history, one by one so that a new one cannot be left out here.
impl From<HistoryState> for WsMessage {
    fn from(sample: HistoryState) -> Self {
        let HistoryState {
            entity_path,
            t,
            position,
            velocity,
            semi_major_axis,
            eccentricity,
            inclination,
            raan,
            argument_of_periapsis,
            true_anomaly,
            altitude,
            specific_energy,
            angular_momentum,
            velocity_mag,
            accelerations,
            model_loads,
            attitude,
            joints,
            mechanisms,
        } = sample;
        WsMessage::State {
            entity_path,
            t,
            position,
            velocity,
            semi_major_axis,
            eccentricity,
            inclination,
            raan,
            argument_of_periapsis,
            true_anomaly,
            altitude,
            specific_energy,
            angular_momentum,
            velocity_mag,
            accelerations,
            model_loads,
            attitude,
            joints,
            mechanisms,
        }
    }
}

/// `sample` as the JSON of a `state` message.
pub fn state_json(sample: &HistoryState) -> String {
    serde_json::to_string(&WsMessage::from(sample.clone())).expect("failed to serialize state")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::core::make_history_state;
    use orts::record::entity_path::EntityPath;

    const TEST_MU: f64 = 398600.4418;
    const TEST_BODY_RADIUS: f64 = 6378.137;

    fn make_state(t: f64) -> HistoryState {
        let pos = nalgebra::Vector3::new(6778.0 + t, t * 0.1, 0.0);
        let vel = nalgebra::Vector3::new(0.0, 7.669, 0.0);
        make_history_state(
            EntityPath::parse("/world/sat/default"),
            t,
            &pos,
            &vel,
            TEST_MU,
            TEST_BODY_RADIUS,
            crate::sim::core::ModelLoads::default(),
            None,
        )
    }

    #[test]
    fn history_message_serialization() {
        let msg = WsMessage::History {
            states: vec![make_state(0.0), make_state(10.0)],
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "history");
        let states = v["states"].as_array().unwrap();
        assert_eq!(states.len(), 2);
        assert_eq!(states[0]["t"], 0.0);
        assert_eq!(states[0]["position"].as_array().unwrap().len(), 3);
        assert_eq!(states[0]["velocity"].as_array().unwrap().len(), 3);
        assert_eq!(states[1]["t"], 10.0);
    }

    #[test]
    fn history_message_empty_states() {
        let msg = WsMessage::History { states: vec![] };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "history");
        assert_eq!(v["states"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn client_message_query_range_deserialize() {
        let json = r#"{"type":"query_range","t_min":10.0,"t_max":50.0,"max_points":100}"#;
        let msg: ClientMessage = serde_json::from_str(json).unwrap();
        match msg {
            ClientMessage::QueryRange {
                t_min,
                t_max,
                max_points,
                entity_path,
            } => {
                assert!((t_min - 10.0).abs() < 1e-9);
                assert!((t_max - 50.0).abs() < 1e-9);
                assert_eq!(max_points, Some(100));
                assert_eq!(entity_path, None);
            }
            _ => panic!("unexpected variant"),
        }
    }

    #[test]
    fn client_message_query_range_without_max_points() {
        let json = r#"{"type":"query_range","t_min":0.0,"t_max":100.0}"#;
        let msg: ClientMessage = serde_json::from_str(json).unwrap();
        match msg {
            ClientMessage::QueryRange {
                max_points,
                entity_path,
                ..
            } => {
                assert_eq!(max_points, None);
                assert_eq!(entity_path, None);
            }
            _ => panic!("unexpected variant"),
        }
    }

    #[test]
    fn client_message_query_range_with_entity_path() {
        let json =
            r#"{"type":"query_range","t_min":0.0,"t_max":100.0,"entity_path":"/world/sat/iss"}"#;
        let msg: ClientMessage = serde_json::from_str(json).unwrap();
        match msg {
            ClientMessage::QueryRange { entity_path, .. } => {
                assert_eq!(entity_path, Some(EntityPath::parse("/world/sat/iss")));
            }
            _ => panic!("unexpected variant"),
        }
    }

    #[test]
    fn query_range_response_serialization() {
        let msg = WsMessage::QueryRangeResponse {
            t_min: 10.0,
            t_max: 50.0,
            states: vec![make_state(20.0), make_state(30.0)],
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "query_range_response");
        assert_eq!(v["t_min"], 10.0);
        assert_eq!(v["t_max"], 50.0);
        assert_eq!(v["states"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn info_message_has_satellites_array() {
        let msg = WsMessage::Info {
            mu: 398600.4418,
            dt: 10.0,
            output_interval: 10.0,
            stream_interval: 10.0,
            central_body: "earth".to_string(),
            central_body_radius: 6378.137,
            epoch_jd: Some(2460390.0),
            satellites: vec![
                SatelliteInfo {
                    id: "sso".to_string(),
                    name: Some("SSO 800km".to_string()),
                    altitude: 800.0,
                    period: 6052.5,
                    perturbations: vec![],
                    torque_models: vec![],
                    shape: None,
                    panels: vec![],
                },
                SatelliteInfo {
                    id: "iss".to_string(),
                    name: Some("ISS (ZARYA)".to_string()),
                    altitude: 420.0,
                    period: 5560.0,
                    perturbations: vec![],
                    torque_models: vec![],
                    shape: None,
                    panels: vec![],
                },
            ],
            pacing: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "info");
        let sats = v["satellites"].as_array().unwrap();
        assert_eq!(sats.len(), 2);
        assert_eq!(sats[0]["id"], "sso");
        assert_eq!(sats[0]["name"], "SSO 800km");
        assert_eq!(sats[1]["id"], "iss");
        assert!(v.get("altitude").is_none());
        assert!(v.get("period").is_none());
        assert!(v.get("satellite_name").is_none());
    }

    #[test]
    fn info_message_with_epoch() {
        let msg = WsMessage::Info {
            mu: 398600.4418,
            dt: 10.0,
            output_interval: 10.0,
            stream_interval: 10.0,
            central_body: "earth".to_string(),
            central_body_radius: 6378.137,
            epoch_jd: Some(2460390.0),
            satellites: vec![SatelliteInfo {
                id: "default".to_string(),
                name: None,
                altitude: 400.0,
                period: 5554.0,
                perturbations: vec![],
                torque_models: vec![],
                shape: None,
                panels: vec![],
            }],
            pacing: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "info");
        assert_eq!(v["epoch_jd"], 2460390.0);
        assert!(v["satellites"].is_array());
    }

    #[test]
    fn info_message_without_epoch() {
        let msg = WsMessage::Info {
            mu: 398600.4418,
            dt: 10.0,
            output_interval: 10.0,
            stream_interval: 10.0,
            central_body: "earth".to_string(),
            central_body_radius: 6378.137,
            epoch_jd: None,
            satellites: vec![],
            pacing: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "info");
        assert!(v.get("epoch_jd").is_none());
    }

    #[test]
    fn info_message_with_satellite_info() {
        let msg = WsMessage::Info {
            mu: 398600.4418,
            dt: 10.0,
            output_interval: 10.0,
            stream_interval: 10.0,
            central_body: "earth".to_string(),
            central_body_radius: 6378.137,
            epoch_jd: Some(2460390.0),
            satellites: vec![SatelliteInfo {
                id: "iss".to_string(),
                name: Some("ISS (ZARYA)".to_string()),
                altitude: 420.0,
                period: 5560.0,
                perturbations: vec![],
                torque_models: vec![],
                shape: None,
                panels: vec![],
            }],
            pacing: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["satellites"][0]["name"], "ISS (ZARYA)");
        assert_eq!(v["satellites"][0]["id"], "iss");
    }

    /// A `start_simulation` may name a pacing; one that names none leaves it
    /// to the server.
    #[test]
    fn start_simulation_carries_an_optional_pacing() {
        let pacing_of = |json: &str| match serde_json::from_str::<ClientMessage>(json).unwrap() {
            ClientMessage::StartSimulation { pacing, .. } => pacing,
            other => panic!("not a start: {other:?}"),
        };
        let config = r#""config":{"satellites":[]}"#;
        assert_eq!(
            pacing_of(&format!(r#"{{"type":"start_simulation",{config}}}"#)),
            None
        );
        assert_eq!(
            pacing_of(&format!(
                r#"{{"type":"start_simulation",{config},"pacing":"realtime"}}"#
            )),
            Some(Pacing::Realtime)
        );
        assert_eq!(
            pacing_of(&format!(
                r#"{{"type":"start_simulation",{config},"pacing":"accelerated"}}"#
            )),
            Some(Pacing::Accelerated)
        );
    }

    /// A pacing the server does not know is refused rather than run at some
    /// other speed than the one asked for.
    #[test]
    fn start_simulation_refuses_an_unknown_pacing() {
        let json = r#"{"type":"start_simulation","config":{"satellites":[]},"pacing":"fast"}"#;
        serde_json::from_str::<ClientMessage>(json).expect_err("unknown pacing");
    }

    /// `info` names the pacing when there is one (`serve`) and leaves the key
    /// out when there is none (`replay`).
    #[test]
    fn info_names_its_pacing_only_when_it_has_one() {
        let info = |pacing| WsMessage::Info {
            mu: 398600.4418,
            dt: 10.0,
            output_interval: 10.0,
            stream_interval: 10.0,
            central_body: "earth".to_string(),
            central_body_radius: 6378.137,
            epoch_jd: None,
            satellites: vec![],
            pacing,
        };
        let v = serde_json::to_value(info(Some(Pacing::Realtime))).unwrap();
        assert_eq!(v["pacing"], "realtime");
        let v = serde_json::to_value(info(None)).unwrap();
        assert!(v.get("pacing").is_none(), "{v}");
    }

    /// The idle status carries the server's default pacing; the status
    /// changes broadcast while running leave the key out.
    #[test]
    fn status_carries_the_default_pacing_only_when_given() {
        let idle = WsMessage::Status {
            state: "idle".to_string(),
            default_pacing: Some(Pacing::Accelerated),
        };
        let v = serde_json::to_value(idle).unwrap();
        assert_eq!(v["default_pacing"], "accelerated");
        let paused = WsMessage::Status {
            state: "paused".to_string(),
            default_pacing: None,
        };
        let v = serde_json::to_value(paused).unwrap();
        assert!(v.get("default_pacing").is_none(), "{v}");
    }

    #[test]
    fn client_message_pause_simulation() {
        let json = r#"{"type":"pause_simulation"}"#;
        let msg: ClientMessage = serde_json::from_str(json).unwrap();
        assert!(matches!(msg, ClientMessage::PauseSimulation));
    }

    #[test]
    fn client_message_resume_simulation() {
        let json = r#"{"type":"resume_simulation"}"#;
        let msg: ClientMessage = serde_json::from_str(json).unwrap();
        assert!(matches!(msg, ClientMessage::ResumeSimulation));
    }

    #[test]
    fn client_message_terminate_simulation() {
        let json = r#"{"type":"terminate_simulation"}"#;
        let msg: ClientMessage = serde_json::from_str(json).unwrap();
        assert!(matches!(msg, ClientMessage::TerminateSimulation));
    }

    #[test]
    fn state_message_has_entity_path() {
        let msg = WsMessage::State {
            entity_path: EntityPath::parse("/world/sat/iss"),
            t: 100.0,
            position: [6778.0, 0.0, 0.0],
            velocity: [0.0, 7.669, 0.0],
            semi_major_axis: 6778.0,
            eccentricity: 0.001,
            inclination: 0.9,
            raan: 1.2,
            argument_of_periapsis: 0.5,
            true_anomaly: 2.1,
            altitude: 399.863,
            specific_energy: -0.1,
            angular_momentum: 51988.882,
            velocity_mag: 7.669,
            accelerations: HashMap::new(),
            model_loads: Vec::new(),
            attitude: None,
            joints: Vec::new(),
            mechanisms: Vec::new(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "state");
        assert_eq!(v["entity_path"], "/world/sat/iss");
        // attitude should be absent when None
        assert!(v.get("attitude").is_none());
    }

    #[test]
    fn textures_ready_serialization() {
        let msg = WsMessage::TexturesReady {
            body: "earth".to_string(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "textures_ready");
        assert_eq!(v["body"], "earth");
    }

    #[test]
    fn state_message_with_attitude() {
        use crate::sim::core::{AttitudePayload, AttitudeSource};
        let msg = WsMessage::State {
            entity_path: EntityPath::parse("/world/sat/sat1"),
            t: 50.0,
            position: [6778.0, 0.0, 0.0],
            velocity: [0.0, 7.669, 0.0],
            semi_major_axis: 6778.0,
            eccentricity: 0.0,
            inclination: 0.0,
            raan: 0.0,
            argument_of_periapsis: 0.0,
            true_anomaly: 0.0,
            altitude: 399.863,
            specific_energy: -0.1,
            angular_momentum: 51988.882,
            velocity_mag: 7.669,
            accelerations: HashMap::new(),
            model_loads: Vec::new(),
            attitude: Some(AttitudePayload {
                quaternion_wxyz: [0.707, 0.0, 0.707, 0.0],
                angular_velocity_body: [0.0, 0.01, 0.0],
                source: AttitudeSource::Propagated,
                rw_momentum: None,
            }),
            joints: Vec::new(),
            mechanisms: Vec::new(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "state");
        assert!(v.get("attitude").is_some());
        assert_eq!(v["attitude"]["source"], "propagated");
        let q = v["attitude"]["quaternion_wxyz"].as_array().unwrap();
        assert_eq!(q.len(), 4);
    }

    /// Both messages that carry a sample say where the joints are and how the
    /// mechanisms are, and a satellite without them sends neither key.
    #[test]
    fn a_sample_carries_the_joints_and_the_mechanisms() {
        use crate::sim::core::{JointState, MechanismState};
        let without = state_json(&make_state(0.0));
        assert!(!without.contains("joints") && !without.contains("mechanisms"));

        let sample = make_state(0.0).with_mechanisms(
            vec![JointState {
                name: "hinge".into(),
                rotation_rad: 0.5,
            }],
            vec![MechanismState {
                name: "latch".into(),
                faulted: true,
            }],
        );
        let live: serde_json::Value = serde_json::from_str(&state_json(&sample)).unwrap();
        assert_eq!(live["type"], "state");
        let history = WsMessage::History {
            states: vec![sample],
        };
        let past = serde_json::to_value(history).unwrap();
        for state in [&live, &past["states"][0]] {
            assert_eq!(
                state["joints"],
                serde_json::json!([{ "name": "hinge", "rotation_rad": 0.5 }])
            );
            assert_eq!(
                state["mechanisms"],
                serde_json::json!([{ "name": "latch", "faulted": true }])
            );
        }
    }
}
