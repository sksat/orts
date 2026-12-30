use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;

use orts::record::components::{JointRotation, MechanismFault};
use orts::record::entity_path::EntityPath;
use orts::record::recording::SatellitePanels;
use orts::record::rerun_export::{RrdRow, load_rrd_data};

use crate::commands::serve::protocol::{ClientMessage, WsMessage};
use crate::satellite::SatelliteInfo;
use crate::sim::core::{
    HistoryState, JointState, MechanismState, ModelLoad, ModelLoads, PanelLoad, downsample_states,
    make_history_state,
};

/// Pre-loaded replay data shared across connections.
struct ReplayData {
    info_json: String,
    /// States grouped by entity_path, each sorted by t. Ordered by path, so
    /// everything derived from it — the Info satellite list, the entity
    /// `estimate_dt` reads, the overview's order among equal timestamps — is
    /// the same on every run.
    states_by_entity: BTreeMap<String, Vec<HistoryState>>,
    /// All states merged and sorted by t.
    all_states: Vec<HistoryState>,
    /// Central body name (e.g. "earth") for texture downloads.
    central_body: String,
}

/// Shared state for the replay axum server.
#[derive(Clone)]
struct ReplayAppState {
    data: Arc<ReplayData>,
    ws_tx: tokio::sync::broadcast::Sender<String>,
}

pub fn run_replay(input: &str, port: u16) {
    let data = load_replay_data(input);
    let data = Arc::new(data);

    let rt = tokio::runtime::Runtime::new().expect("failed to create tokio runtime");
    rt.block_on(async_server(data, port));
}

/// The viewer applies the `SimpleEci` (ERA-only) Earth rotation to every
/// state it draws, and `WsMessage::Info` carries no frame, so a recording
/// propagated in another frame would get wrong Earth-fixed positions and
/// ground tracks without a word. Refuse it here instead. A recording written
/// before the frame was recorded has no `frame` and is `SimpleEci` by
/// construction.
// TODO: carry the frame in `WsMessage::Info` and let the viewer pick the
// Earth-fixed transform, then lift this.
pub(crate) fn ensure_viewer_frame(frame: Option<&str>) -> Result<(), String> {
    match frame {
        None | Some("simple-eci") => Ok(()),
        Some(other) => Err(format!(
            "this recording was propagated in frame `{other}`, but the viewer applies the \
             SimpleEci (ERA-only) Earth rotation, so its ground tracks would be wrong. \
             Replaying `{other}` recordings is not supported yet; run with \
             `--frame simple-eci` for a recording the viewer can show"
        )),
    }
}

fn load_replay_data(path: &str) -> ReplayData {
    let rrd = load_rrd_data(path).unwrap_or_else(|e| {
        eprintln!("Error reading {path}: {e}");
        std::process::exit(1);
    });

    let meta = &rrd.metadata;
    if let Err(e) = ensure_viewer_frame(meta.frame.as_deref()) {
        eprintln!("Error: {path}: {e}");
        std::process::exit(1);
    }
    let mu = meta.mu.unwrap_or(398600.4418);
    let body_radius = meta.body_radius.unwrap_or(6378.137);
    let central_body = meta.body_name.as_deref().unwrap_or("earth").to_lowercase();

    let mut states_by_entity: BTreeMap<String, Vec<HistoryState>> = BTreeMap::new();

    for row in &rrd.rows {
        let hs = history_state(row, mu, body_radius);

        states_by_entity
            .entry(hs.entity_path.to_string())
            .or_default()
            .push(hs);
    }

    for states in states_by_entity.values_mut() {
        states.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
    }

    let mut all_states: Vec<HistoryState> = states_by_entity
        .values()
        .flat_map(|v| v.iter().cloned())
        .collect();
    all_states.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());

    let entity_count = states_by_entity.len();
    let dt = estimate_dt(&states_by_entity);

    let satellites = satellite_infos(&states_by_entity, body_radius, &meta.panels);

    let info_msg = WsMessage::Info {
        mu,
        dt,
        output_interval: dt,
        stream_interval: dt,
        central_body: central_body.clone(),
        central_body_radius: body_radius,
        epoch_jd: meta.epoch_jd,
        satellites,
        // A recording plays back at the viewer's pace; no simulation runs.
        pacing: None,
    };
    let info_json = serde_json::to_string(&info_msg).expect("failed to serialize info");

    eprintln!(
        "Loaded {} entities, {} total states from {path}",
        entity_count,
        all_states.len()
    );

    ReplayData {
        info_json,
        states_by_entity,
        all_states,
        central_body,
    }
}

/// A recorded row as the sample `orts serve` would have sent.
fn history_state(row: &RrdRow, mu: f64, body_radius: f64) -> HistoryState {
    let entity_path = row
        .entity_path
        .as_deref()
        .map(EntityPath::parse)
        .unwrap_or_else(|| EntityPath::parse("/world/sat/default"));

    let pos = nalgebra::Vector3::new(row.x, row.y, row.z);
    let vel = nalgebra::Vector3::new(row.vx, row.vy, row.vz);

    let attitude = row.quaternion.map(|q| crate::sim::core::AttitudePayload {
        quaternion_wxyz: q,
        angular_velocity_body: row.angular_velocity.unwrap_or([0.0; 3]),
        source: crate::sim::core::AttitudeSource::Propagated,
        rw_momentum: None,
    });
    let joints = row
        .joints
        .iter()
        // JSON has no number for any other.
        .filter(|(_, JointRotation(rotation_rad))| rotation_rad.is_finite())
        .map(|(name, JointRotation(rotation_rad))| JointState {
            name: name.clone(),
            rotation_rad: *rotation_rad,
        })
        .collect();
    let mechanisms = row
        .mechanisms
        .iter()
        .map(|(name, MechanismFault(faulted))| MechanismState {
            name: name.clone(),
            faulted: *faulted,
        })
        .collect();
    make_history_state(
        entity_path,
        row.t,
        &pos,
        &vel,
        mu,
        body_radius,
        ModelLoads {
            // A recording has no accelerations of its own.
            accelerations: HashMap::new(),
            per_model: row
                .model_loads
                .iter()
                .map(|load| {
                    let panels = load.panels.iter().map(|p| PanelLoad {
                        panel: p.panel,
                        point_body_m: p.point,
                        force_body_n: p.force,
                    });
                    ModelLoad::new(
                        load.model.clone(),
                        load.force,
                        load.torque,
                        panels.collect(),
                    )
                })
                .collect(),
        },
        attitude,
    )
    .with_mechanisms(joints, mechanisms)
}

/// One `SatelliteInfo` per satellite, in entity-path order.
///
/// The other entities reach the viewer through their states alone: it draws a
/// celestial body or a bare trajectory by the entity path.
///
/// `period` is 0: the RRD's metadata carries the period of the first satellite
/// only, and replay does not read it yet (see #441).
fn satellite_infos(
    states_by_entity: &BTreeMap<String, Vec<HistoryState>>,
    body_radius: f64,
    panels: &[SatellitePanels],
) -> Vec<SatelliteInfo> {
    states_by_entity
        .iter()
        .map(|(path, states)| (EntityPath::parse(path), states))
        .filter(|(ep, _)| ep.is_satellite())
        .map(|(ep, states)| {
            let first = &states[0];
            let r_mag =
                (first.position[0].powi(2) + first.position[1].powi(2) + first.position[2].powi(2))
                    .sqrt();
            SatelliteInfo {
                id: ep.to_string(),
                name: Some(ep.name().to_string()),
                altitude: r_mag - body_radius,
                period: 0.0,
                perturbations: vec![],
                torque_models: states
                    .iter()
                    .flat_map(|state| &state.model_loads)
                    .map(|load| load.model.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                shape: None,
                panels: panels
                    .iter()
                    .find(|sat| sat.entity == ep.to_string())
                    .map(|sat| sat.panels.iter().cloned().map(Into::into).collect())
                    .unwrap_or_default(),
            }
        })
        .collect()
}

/// The bodies to fetch textures for: the central one and every other celestial
/// body the recording holds, once each.
fn texture_bodies(
    central_body: &str,
    states_by_entity: &BTreeMap<String, Vec<HistoryState>>,
) -> Vec<String> {
    let mut bodies = vec![central_body.to_string()];
    for path in states_by_entity.keys() {
        if let Some(name) = EntityPath::parse(path).celestial_body_name()
            && !bodies.iter().any(|body| body == name)
        {
            bodies.push(name.to_string());
        }
    }
    bodies
}

/// Estimate dt from the median time step of the first entity by path.
fn estimate_dt(states_by_entity: &BTreeMap<String, Vec<HistoryState>>) -> f64 {
    for states in states_by_entity.values() {
        if states.len() >= 2 {
            let mut dts: Vec<f64> = states
                .windows(2)
                .map(|w| w[1].t - w[0].t)
                .filter(|dt| *dt > 0.0)
                .collect();
            if !dts.is_empty() {
                dts.sort_by(|a, b| a.partial_cmp(b).unwrap());
                return dts[dts.len() / 2];
            }
        }
    }
    10.0 // fallback
}

/// Build per-entity downsampled overview, then merge.
fn build_overview(data: &ReplayData, max_points: usize) -> Vec<HistoryState> {
    downsample_per_entity(&data.states_by_entity, max_points)
}

/// Downsample each entity independently, then merge. Guarantees total <= max_points.
fn downsample_per_entity(
    by_entity: &BTreeMap<String, Vec<HistoryState>>,
    max_points: usize,
) -> Vec<HistoryState> {
    let entity_count = by_entity.len().max(1);
    let per_entity = (max_points / entity_count).max(2);

    let mut result: Vec<HistoryState> = Vec::new();
    for states in by_entity.values() {
        result.extend(downsample_states(states, per_entity));
    }
    result.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());

    // Clamp if per_entity minimum (2) caused overshoot
    if result.len() > max_points {
        result = downsample_states(&result, max_points);
    }
    result
}

async fn async_server(data: Arc<ReplayData>, port: u16) {
    let addr = format!("0.0.0.0:{port}");
    let listener = TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind to {addr}: {e}"));

    let actual_port = listener.local_addr().unwrap().port();
    eprintln!("Replay server listening on http://localhost:{actual_port}");
    eprintln!("WebSocket endpoint: ws://localhost:{actual_port}/ws");

    let texture_cache = Arc::new(crate::commands::serve::textures::TextureCache::new());

    // Broadcast channel for forwarding texture_ready messages to WebSocket clients
    let (ws_tx, _) = tokio::sync::broadcast::channel::<String>(64);

    // Spawn high-res texture downloader (same as orts serve)
    let texture_request_tx = crate::commands::serve::textures::spawn_texture_downloader(
        Arc::clone(&texture_cache),
        ws_tx.clone(),
    );
    let bodies = texture_bodies(&data.central_body, &data.states_by_entity);
    let _ = texture_request_tx.send(bodies).await;

    let state = ReplayAppState { data, ws_tx };

    let app = Router::new()
        .route("/ws", get(ws_handler))
        .route(
            "/textures/{filename}",
            get(crate::commands::serve::textures::texture_handler)
                .with_state(Arc::clone(&texture_cache)),
        )
        .with_state(state);

    #[cfg(feature = "viewer")]
    let app = app.fallback(crate::commands::serve::spa::spa_handler);

    axum::serve(listener, app).await.expect("server error");
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<ReplayAppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| async move {
        handle_connection(socket, state.data, state.ws_tx).await;
        eprintln!("Client disconnected");
    })
}

async fn handle_connection(
    socket: WebSocket,
    data: Arc<ReplayData>,
    ws_tx: tokio::sync::broadcast::Sender<String>,
) {
    let (mut sender, mut receiver) = socket.split();
    let mut texture_rx = ws_tx.subscribe();

    // 1. Send info
    if sender
        .send(Message::Text(data.info_json.clone().into()))
        .await
        .is_err()
    {
        return;
    }

    // 2. Send bounded overview history (per-entity downsampled). We no
    //    longer stream a full-resolution detail dump on connect — if a client
    //    needs higher resolution for a specific range, it issues a targeted
    //    `query_range` request (same contract as `orts serve`).
    let overview = build_overview(&data, 1000);
    let history_msg =
        serde_json::to_string(&WsMessage::History { states: overview }).expect("serialize");
    if sender
        .send(Message::Text(history_msg.into()))
        .await
        .is_err()
    {
        return;
    }

    // 3. Main loop: forward texture_ready + handle client messages
    loop {
        tokio::select! {
            texture_msg = texture_rx.recv() => {
                if let Ok(json) = texture_msg
                    && sender.send(Message::Text(json.into())).await.is_err()
                {
                    break;
                }
            }
            ws_msg = receiver.next() => {
                match ws_msg {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(client_msg) = serde_json::from_str::<ClientMessage>(&text) {
                            match client_msg {
                                ClientMessage::QueryRange { t_min, t_max, max_points, entity_path } => {
                                    let states = handle_query_range(&data, t_min, t_max, max_points, entity_path.as_ref());
                                    let resp = WsMessage::QueryRangeResponse { t_min, t_max, states };
                                    let json = serde_json::to_string(&resp).expect("serialize");
                                    if sender.send(Message::Text(json.into())).await.is_err() {
                                        break;
                                    }
                                }
                                _ => {
                                    // Replay mode: start/pause/resume/terminate/add_satellite not supported
                                    let err = WsMessage::Error {
                                        message: "not supported in replay mode".to_string(),
                                    };
                                    let json = serde_json::to_string(&err).expect("serialize");
                                    if sender.send(Message::Text(json.into())).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => break,
                }
            }
        }
    }
}

fn handle_query_range(
    data: &ReplayData,
    t_min: f64,
    t_max: f64,
    max_points: Option<usize>,
    entity_path: Option<&EntityPath>,
) -> Vec<HistoryState> {
    let filtered: Vec<&HistoryState> = data
        .all_states
        .iter()
        .filter(|s| s.t >= t_min && s.t <= t_max)
        .filter(|s| entity_path.is_none_or(|ep| s.entity_path == *ep))
        .collect();

    match max_points {
        Some(mp) => {
            let owned: Vec<HistoryState> = filtered.into_iter().cloned().collect();
            let mut by_entity: BTreeMap<String, Vec<HistoryState>> = BTreeMap::new();
            for s in owned {
                by_entity
                    .entry(s.entity_path.to_string())
                    .or_default()
                    .push(s);
            }
            downsample_per_entity(&by_entity, mp)
        }
        None => filtered.into_iter().cloned().collect(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn satellite_infos_and_textures_go_by_the_kind_in_the_path() {
        let mut by_entity = BTreeMap::new();
        for path in [
            "/world/analysis/error_km/outbound",
            "/world/celestial_body/moon/outbound",
            "/world/celestial_body/moon/return",
            "/world/ref/artemis1/outbound",
            "/world/sat/artemis1/outbound",
        ] {
            by_entity.insert(path.to_string(), vec![make_test_state(path, 0.0)]);
        }

        let ids: Vec<String> = satellite_infos(&by_entity, 6378.137, &[])
            .into_iter()
            .map(|info| info.id)
            .collect();
        assert_eq!(ids, ["/world/sat/artemis1/outbound"]);
        assert_eq!(texture_bodies("earth", &by_entity), ["earth", "moon"]);
    }

    /// The viewer charts the torque of the models the info names, so the ones a
    /// recording holds are named. They are not called perturbations: that would
    /// open acceleration charts, and a recording has no accelerations.
    #[test]
    fn satellite_infos_name_the_models_whose_torque_was_recorded() {
        let with_loads = |path: &str, models: &[&str]| {
            let mut state = make_test_state(path, 0.0);
            state.model_loads = models
                .iter()
                .map(|model| ModelLoad::new(model.to_string(), [0.0; 3], [0.0; 3], vec![]))
                .collect();
            state
        };
        let by_entity = BTreeMap::from([
            (
                "/world/sat/a".to_string(),
                vec![
                    with_loads("/world/sat/a", &["panel_srp"]),
                    with_loads("/world/sat/a", &["panel_srp", "gravity_gradient"]),
                ],
            ),
            (
                "/world/sat/b".to_string(),
                vec![make_test_state("/world/sat/b", 0.0)],
            ),
        ]);

        let infos = satellite_infos(&by_entity, 6378.137, &[]);
        assert_eq!(infos[0].torque_models, ["gravity_gradient", "panel_srp"]);
        assert!(infos[1].torque_models.is_empty());
        assert!(infos.iter().all(|info| info.perturbations.is_empty()));
    }

    /// `orts replay` sends the joints and the mechanisms as `orts serve` does.
    #[test]
    fn a_recorded_row_keeps_its_joints_and_mechanisms() {
        let row = RrdRow {
            t: 0.0,
            x: 6778.0,
            y: 0.0,
            z: 0.0,
            vx: 0.0,
            vy: 7.669,
            vz: 0.0,
            entity_path: Some("/world/sat/a".to_string()),
            quaternion: None,
            angular_velocity: None,
            model_loads: vec![],
            joints: vec![
                ("+Y hinge".to_string(), JointRotation(0.6)),
                ("boom".to_string(), JointRotation(f64::NAN)),
            ],
            mechanisms: vec![
                ("sap_py".to_string(), MechanismFault(false)),
                ("sap_my".to_string(), MechanismFault(true)),
            ],
        };
        let sent = serde_json::to_value(history_state(&row, 398600.4418, 6378.137)).unwrap();
        assert_eq!(
            [&sent["joints"], &sent["mechanisms"]],
            [
                &serde_json::json!([{ "name": "+Y hinge", "rotation_rad": 0.6 }]),
                &serde_json::json!([
                    { "name": "sap_py", "faulted": false },
                    { "name": "sap_my", "faulted": true },
                ]),
            ]
        );
    }

    /// Only what the viewer can draw correctly gets past `orts replay`.
    #[test]
    fn replay_refuses_recordings_propagated_outside_simple_eci() {
        assert!(super::ensure_viewer_frame(None).is_ok());
        assert!(super::ensure_viewer_frame(Some("simple-eci")).is_ok());
        let err = super::ensure_viewer_frame(Some("gcrs")).unwrap_err();
        assert!(err.contains("frame `gcrs`"), "{err}");
        assert!(err.contains("not supported yet"), "{err}");
    }

    use super::*;

    fn make_test_state(entity_path: &str, t: f64) -> HistoryState {
        make_history_state(
            EntityPath::parse(entity_path),
            t,
            &nalgebra::Vector3::new(6778.0 + t, t * 0.1, 0.0),
            &nalgebra::Vector3::new(0.0, 7.669, 0.0),
            398600.4418,
            6378.137,
            ModelLoads::default(),
            None,
        )
    }

    /// Eight paths, so an arbitrary order is essentially never the sorted one.
    fn eight_entities(interval_of_first: f64) -> BTreeMap<String, Vec<HistoryState>> {
        let mut by_entity = BTreeMap::new();
        for i in (0..8).rev() {
            let path = format!("/world/sat/s{i}");
            // the first path by order gets its own sample interval, the rest another
            let step = if i == 0 { interval_of_first } else { 7.0 };
            let states = (0..3)
                .map(|k| make_test_state(&path, k as f64 * step))
                .collect();
            by_entity.insert(path, states);
        }
        by_entity
    }

    #[test]
    fn the_info_message_lists_satellites_in_entity_path_order() {
        let by_entity = eight_entities(60.0);
        let ids: Vec<String> = satellite_infos(&by_entity, 6378.137, &[])
            .into_iter()
            .map(|s| s.id)
            .collect();
        let expected: Vec<String> = (0..8).map(|i| format!("/world/sat/s{i}")).collect();
        assert_eq!(
            ids, expected,
            "the order a client sees must not vary per run"
        );
    }

    #[test]
    fn estimate_dt_reads_the_first_entity_by_path() {
        let dt = estimate_dt(&eight_entities(60.0));
        assert!(
            (dt - 60.0).abs() < 1e-9,
            "expected the interval of /world/sat/s0, got {dt}"
        );
    }

    /// Eight entities sampled at the same instants, inserted in reverse.
    fn eight_entities_same_instants() -> BTreeMap<String, Vec<HistoryState>> {
        let mut by_entity = BTreeMap::new();
        for i in (0..8).rev() {
            let path = format!("/world/sat/s{i}");
            let states = (0..3)
                .map(|k| make_test_state(&path, k as f64 * 60.0))
                .collect();
            by_entity.insert(path, states);
        }
        by_entity
    }

    fn paths_at(states: &[HistoryState], t: f64) -> Vec<String> {
        states
            .iter()
            .filter(|s| s.t == t)
            .map(|s| s.entity_path.to_string())
            .collect()
    }

    #[test]
    fn the_overview_breaks_ties_in_entity_path_order() {
        // The merge is a stable sort by t, so the order among equal t is the
        // order the entities were iterated in.
        let overview = downsample_per_entity(&eight_entities_same_instants(), 64);
        let expected: Vec<String> = (0..8).map(|i| format!("/world/sat/s{i}")).collect();
        assert_eq!(
            paths_at(&overview, 0.0),
            expected,
            "samples sharing a timestamp must come out in a fixed order"
        );
    }

    #[test]
    fn a_downsampled_query_range_breaks_ties_in_entity_path_order() {
        let by_entity = eight_entities_same_instants();
        let mut all_states: Vec<HistoryState> =
            by_entity.values().flat_map(|v| v.iter().cloned()).collect();
        all_states.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
        let data = ReplayData {
            info_json: String::new(),
            states_by_entity: by_entity,
            all_states,
            central_body: "earth".to_string(),
        };
        let range = handle_query_range(&data, 0.0, 120.0, Some(64), None);
        let expected: Vec<String> = (0..8).map(|i| format!("/world/sat/s{i}")).collect();
        assert_eq!(paths_at(&range, 60.0), expected);
    }

    #[test]
    fn estimate_dt_from_states() {
        let mut by_entity = BTreeMap::new();
        by_entity.insert(
            "/world/sat/test".to_string(),
            vec![
                make_test_state("/world/sat/test", 0.0),
                make_test_state("/world/sat/test", 60.0),
                make_test_state("/world/sat/test", 120.0),
            ],
        );
        let dt = estimate_dt(&by_entity);
        assert!((dt - 60.0).abs() < 1e-9);
    }

    #[test]
    fn overview_downsamples_per_entity() {
        let mut by_entity = BTreeMap::new();
        let sat_states: Vec<HistoryState> = (0..100)
            .map(|i| make_test_state("/world/sat/apollo11", i as f64 * 60.0))
            .collect();
        let moon_states: Vec<HistoryState> = (0..100)
            .map(|i| make_test_state("/world/celestial_body/moon", i as f64 * 60.0))
            .collect();

        let mut all_states = sat_states.clone();
        all_states.extend(moon_states.clone());
        all_states.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());

        by_entity.insert("/world/sat/apollo11".to_string(), sat_states);
        by_entity.insert("/world/celestial_body/moon".to_string(), moon_states);

        let data = ReplayData {
            info_json: String::new(),
            states_by_entity: by_entity,
            all_states,
            central_body: "earth".to_string(),
        };

        let overview = build_overview(&data, 20);
        // Should have points from both entities
        let sat_count = overview
            .iter()
            .filter(|s| s.entity_path == EntityPath::parse("/world/sat/apollo11"))
            .count();
        let moon_count = overview
            .iter()
            .filter(|s| s.entity_path == EntityPath::parse("/world/celestial_body/moon"))
            .count();
        assert!(sat_count > 0, "overview should include satellite data");
        assert!(moon_count > 0, "overview should include moon data");
        assert!(overview.len() <= 20, "overview should respect max_points");
    }

    #[test]
    fn query_range_filters_and_downsamples() {
        let mut by_entity = BTreeMap::new();
        let states: Vec<HistoryState> = (0..100)
            .map(|i| make_test_state("/world/sat/test", i as f64 * 10.0))
            .collect();
        by_entity.insert("/world/sat/test".to_string(), states.clone());

        let data = ReplayData {
            info_json: String::new(),
            states_by_entity: by_entity,
            all_states: states,
            central_body: "earth".to_string(),
        };

        let result = handle_query_range(&data, 200.0, 500.0, Some(10), None);
        assert!(result.len() <= 10);
        for s in &result {
            assert!(s.t >= 200.0 && s.t <= 500.0);
        }
    }
}
