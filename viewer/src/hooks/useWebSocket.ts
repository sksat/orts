import { useCallback, useEffect, useReducer, useRef } from "react";
import { TORQUE_AXES, TORQUE_CHART_MODELS } from "../chartMetrics.js";
import type { OrbitPoint } from "../orbit.js";
import type { AttitudePayload } from "../protocol/generated/AttitudePayload.js";
import type { ClientMessage } from "../protocol/generated/ClientMessage.js";
import type { HistoryState } from "../protocol/generated/HistoryState.js";
import type { ModelLoad } from "../protocol/generated/ModelLoad.js";
import type { Pacing } from "../protocol/generated/Pacing.js";
import type { SatelliteInfo as WireSatelliteInfo } from "../protocol/generated/SatelliteInfo.js";
import type { WsMessage } from "../protocol/generated/WsMessage.js";
import type { MarkerShape } from "../satelliteShapes.js";
import { describeCentralBodyError, resolveCentralBody } from "../sources/centralBody.js";
import { forcesFromLoads, type SurfacePanel, surfaceFromWire } from "../surfaceForces.js";
import { nextWsConnection, type WsConnection } from "./wsConnection.js";

/** Per-satellite info from the server, normalized for app use. */
export interface SatelliteInfo {
  id: string;
  name: string | null;
  altitude: number;
  period: number;
  /** Names of active perturbation force models (e.g. "drag", "srp"). */
  perturbations: string[];
  /** Sim-declared viewer marker shape, or null when unset (viewer decides). */
  shape: MarkerShape | null;
  /** The panels its drag and SRP are computed on; absent when it has none. */
  panels?: readonly SurfacePanel[];
}

/**
 * Simulation metadata sent by the server on initial connection,
 * normalized for app use (absent fields resolved to defaults).
 *
 * Corresponds to the `{"type":"info",...}` message from
 * `orts serve`.
 */
export interface SimInfo {
  mu: number;
  dt: number;
  output_interval: number;
  stream_interval: number;
  central_body: string;
  central_body_radius: number;
  /** Julian Date of the simulation epoch, or null if not set. */
  epoch_jd: number | null;
  /** List of satellites in the simulation. */
  satellites: SatelliteInfo[];
  /**
   * How fast the server runs the simulation against the wall clock. Absent
   * when nothing runs one (a recording) or the server predates the field.
   */
  pacing?: Pacing;
  /**
   * Models whose torque this source carries, per satellite id.
   *
   * A live run evaluates every model it reports in `perturbations`, so its
   * torques and its accelerations are both available. A recording, opened as a
   * file or replayed by a server, carries torques and no accelerations, and
   * saying "these models are active" would turn on acceleration charts whose
   * values do not exist.
   */
  torqueModels?: Record<string, string[]>;
}

/**
 * Raw server→client wire message.
 *
 * Generated from the Rust `WsMessage` enum
 * (`cli/src/commands/serve/protocol.rs`) by ts-rs; regenerate with
 * `cargo test -p orts-cli`. The dispatch below still applies runtime
 * fallbacks for fields that older servers omitted.
 */
export type ServerMessage = WsMessage;

/** Response data from a query_range request. */
export interface QueryRangeResponse {
  tMin: number;
  tMax: number;
  points: OrbitPoint[];
}

export interface UseWebSocketOptions {
  /** WebSocket server URL, e.g. "ws://localhost:9001". */
  url: string;
  /** Called for each orbit state update received from the server. */
  onState: (state: OrbitPoint) => void;
  /** Called when the server sends simulation metadata (on connect). */
  onInfo: (info: SimInfo) => void;
  onHistory: (points: OrbitPoint[]) => void;
  /** Called when the server responds to a query_range request. */
  onQueryRangeResponse?: (response: QueryRangeResponse) => void;
  /** Called when a satellite's simulation terminates (collision, atmospheric entry, etc.). */
  onSimulationTerminated?: (entityPath: string, t: number, reason: string) => void;
  /**
   * Called when the server sends its status (e.g. "idle"). An idle status
   * also says which pacing a `start_simulation` naming none would run at.
   */
  onStatus?: (state: string, defaultPacing?: Pacing) => void;
  /** Called when the server sends an error message. */
  onError?: (message: string) => void;
  /** Called when the server notifies that high-res textures are available for a body. */
  onTexturesReady?: (body: string) => void;
  /** Called when the server confirms a satellite was added to a running simulation. */
  onSatelliteAdded?: (satellite: SatelliteInfo, t: number) => void;
}

/** Callbacks for message dispatch (subset of UseWebSocketOptions used by dispatchServerMessage). */
export interface DispatchCallbacks {
  onState: (state: OrbitPoint) => void;
  onInfo?: (info: SimInfo) => void;
  onHistory?: (points: OrbitPoint[]) => void;
  onQueryRangeResponse?: (response: QueryRangeResponse) => void;
  onSimulationTerminated?: (entityPath: string, t: number, reason: string) => void;
  onStatus?: (state: string, defaultPacing?: Pacing) => void;
  onError?: (message: string) => void;
  onTexturesReady?: (body: string) => void;
  onSatelliteAdded?: (satellite: SatelliteInfo, t: number) => void;
}

/** Normalize a wire SatelliteInfo (absent fields) into the app-level shape. */
function normalizeSatelliteInfo(s: WireSatelliteInfo): SatelliteInfo {
  return {
    id: s.id,
    name: s.name ?? null,
    altitude: s.altitude,
    period: s.period,
    perturbations: s.perturbations ?? [],
    shape: s.shape ?? null,
    ...(s.panels && { panels: surfaceFromWire(s.panels) }),
  };
}

function parseAccelerations(accels?: Record<string, number>) {
  return {
    accel_gravity: accels?.gravity ?? 0,
    accel_drag: accels?.drag ?? 0,
    accel_srp: accels?.srp ?? 0,
    accel_third_body_sun: accels?.third_body_sun ?? 0,
    accel_third_body_moon: accels?.third_body_moon ?? 0,
  };
}

/** Flatten the torques of the per-model loads into the columns the charts name.
 *
 * The wire carries a list because `Model::name` is not unique on the Rust
 * side. The viewer charts the models it knows, so a repeated name resolves to
 * the first entry and a model with no chart is passed over. A model that is
 * absent stays `undefined` rather than becoming 0, which is what tells "this
 * run has no such model" from "its torque is zero right now".
 */
function parseTorques(loads?: ModelLoad[]) {
  if (!loads || loads.length === 0) return {};
  const flat: Record<string, number> = {};
  for (const model of TORQUE_CHART_MODELS) {
    const entry = loads.find((t) => t.model === model);
    if (!entry) continue;
    TORQUE_AXES.forEach((axis, i) => {
      flat[`torque_${model}_${axis}`] = entry.torque_body_nm[i];
    });
  }
  return flat;
}

function parseAttitude(attitude?: AttitudePayload) {
  if (!attitude) return {};
  const [qw, qx, qy, qz] = attitude.quaternion_wxyz;
  const [wx, wy, wz] = attitude.angular_velocity_body;
  return { qw, qx, qy, qz, wx, wy, wz };
}

function parseHistoryPoints(states: HistoryState[]): OrbitPoint[] {
  return states.map((s) => ({
    entityPath: s.entity_path,
    t: s.t,
    x: s.position[0],
    y: s.position[1],
    z: s.position[2],
    vx: s.velocity[0],
    vy: s.velocity[1],
    vz: s.velocity[2],
    a: s.semi_major_axis,
    e: s.eccentricity,
    inc: s.inclination,
    raan: s.raan,
    omega: s.argument_of_periapsis,
    nu: s.true_anomaly,
    altitude: s.altitude,
    specific_energy: s.specific_energy,
    angular_momentum: s.angular_momentum,
    velocity_mag: s.velocity_mag,
    ...parseAccelerations(s.accelerations),
    ...parseTorques(s.model_loads),
    ...parseAttitude(s.attitude),
    ...(s.model_loads && { forces: forcesFromLoads(s.model_loads) }),
    ...(s.joints && { joints: s.joints }),
    ...(s.mechanisms && { mechanisms: s.mechanisms }),
  }));
}

/** Whether a source is still usable after the message just dispatched. */
export type DispatchOutcome = "continue" | "reject";

/**
 * Dispatch a parsed server message to the appropriate callback.
 * Extracted as a pure function for testability.
 *
 * `"reject"` where the message says the source cannot be read at all. The
 * caller owns the socket, so closing it is its part: leaving it open would let
 * the states that follow reach the charts with no `SimInfo` to measure them
 * against, which is what refusing the info exists to prevent.
 */
export function dispatchServerMessage(
  msg: ServerMessage,
  callbacks: DispatchCallbacks,
): DispatchOutcome {
  if (msg.type === "state") {
    callbacks.onState({
      entityPath: msg.entity_path,
      t: msg.t,
      x: msg.position[0],
      y: msg.position[1],
      z: msg.position[2],
      vx: msg.velocity[0],
      vy: msg.velocity[1],
      vz: msg.velocity[2],
      a: msg.semi_major_axis,
      e: msg.eccentricity,
      inc: msg.inclination,
      raan: msg.raan,
      omega: msg.argument_of_periapsis,
      nu: msg.true_anomaly,
      altitude: msg.altitude,
      specific_energy: msg.specific_energy,
      angular_momentum: msg.angular_momentum,
      velocity_mag: msg.velocity_mag,
      ...parseAccelerations(msg.accelerations),
      ...parseTorques(msg.model_loads),
      ...parseAttitude(msg.attitude),
      ...(msg.model_loads && { forces: forcesFromLoads(msg.model_loads) }),
      ...(msg.joints && { joints: msg.joints }),
      ...(msg.mechanisms && { mechanisms: msg.mechanisms }),
    });
  } else if (msg.type === "info") {
    // A server that predates `central_body_radius` leaves it out, and the body
    // it names says which radius that is. Resolved the way a file's is, so a
    // live source cannot be read against a body a file would be refused for.
    const resolved = resolveCentralBody({
      bodyId: msg.central_body,
      mu: msg.mu,
      bodyRadius: msg.central_body_radius,
    });
    if (!resolved.ok) {
      callbacks.onError?.(
        `the server's simulation info: ${describeCentralBodyError(resolved.error)}`,
      );
      return "reject";
    }
    // The `??` below cover `satellites`, `stream_interval` and `epoch_jd` for a
    // server that predates them; the central body came from the resolve above.
    const satellites: SatelliteInfo[] = (msg.satellites ?? []).map(normalizeSatelliteInfo);
    const torqueModels = (msg.satellites ?? []).flatMap((s) =>
      s.torque_models ? [[s.id, s.torque_models]] : [],
    );
    callbacks.onInfo?.({
      mu: resolved.body.mu,
      dt: msg.dt,
      output_interval: msg.output_interval,
      stream_interval: msg.stream_interval ?? msg.output_interval,
      central_body: resolved.body.bodyId,
      central_body_radius: resolved.body.bodyRadius,
      epoch_jd: msg.epoch_jd ?? null,
      satellites,
      ...(torqueModels.length > 0 && { torqueModels: Object.fromEntries(torqueModels) }),
      ...(msg.pacing !== undefined && { pacing: msg.pacing }),
    });
  } else if (msg.type === "history") {
    callbacks.onHistory?.(parseHistoryPoints(msg.states));
  } else if (msg.type === "query_range_response") {
    callbacks.onQueryRangeResponse?.({
      tMin: msg.t_min,
      tMax: msg.t_max,
      points: parseHistoryPoints(msg.states),
    });
  } else if (msg.type === "simulation_terminated") {
    callbacks.onSimulationTerminated?.(msg.entity_path, msg.t, msg.reason);
  } else if (msg.type === "status") {
    callbacks.onStatus?.(msg.state, msg.default_pacing);
  } else if (msg.type === "error") {
    callbacks.onError?.(msg.message);
  } else if (msg.type === "textures_ready") {
    callbacks.onTexturesReady?.(msg.body);
  } else if (msg.type === "satellite_added") {
    callbacks.onSatelliteAdded?.(normalizeSatelliteInfo(msg.satellite), msg.t);
  }
  return "continue";
}

export interface UseWebSocketReturn {
  /** Open a WebSocket connection to the configured URL. */
  connect: () => void;
  /** Close the active WebSocket connection. */
  disconnect: () => void;
  /** Whether a WebSocket connection is currently open. */
  isConnected: boolean;
  /** The connection's state, including why a closed socket closed. */
  connection: WsConnection;
  /** Send a client→server message (typed against the generated wire contract). */
  send: (msg: ClientMessage) => void;
}

/**
 * React hook for connecting to the orts simulation WebSocket server.
 *
 * Manages the WebSocket lifecycle (connect/disconnect), parses incoming
 * JSON messages, and dispatches them to the appropriate callbacks.
 *
 * The connection is automatically cleaned up when the component unmounts.
 */
export function useWebSocket(options: UseWebSocketOptions): UseWebSocketReturn {
  const [connection, dispatchConnection] = useReducer(nextWsConnection, { status: "idle" });
  const wsRef = useRef<WebSocket | null>(null);

  // Keep callbacks in refs so we don't need to reconnect when they change.
  const callbacksRef = useRef<DispatchCallbacks>({
    onState: options.onState,
    onInfo: options.onInfo,
    onHistory: options.onHistory,
    onQueryRangeResponse: options.onQueryRangeResponse,
    onSimulationTerminated: options.onSimulationTerminated,
    onStatus: options.onStatus,
    onError: options.onError,
    onTexturesReady: options.onTexturesReady,
    onSatelliteAdded: options.onSatelliteAdded,
  });
  callbacksRef.current = {
    onState: options.onState,
    onInfo: options.onInfo,
    onHistory: options.onHistory,
    onQueryRangeResponse: options.onQueryRangeResponse,
    onSimulationTerminated: options.onSimulationTerminated,
    onStatus: options.onStatus,
    onError: options.onError,
    onTexturesReady: options.onTexturesReady,
    onSatelliteAdded: options.onSatelliteAdded,
  };

  const urlRef = useRef(options.url);
  urlRef.current = options.url;

  const disconnect = useCallback(() => {
    if (wsRef.current) {
      wsRef.current.close();
      wsRef.current = null;
    }
    dispatchConnection({ type: "disconnect" });
  }, []);

  const connect = useCallback(() => {
    // Close any existing connection first
    if (wsRef.current) {
      wsRef.current.close();
      wsRef.current = null;
    }

    const url = urlRef.current;
    dispatchConnection({ type: "connect", url });
    let ws: WebSocket;
    try {
      ws = new WebSocket(url);
    } catch (e) {
      // A malformed URL throws here instead of closing a socket.
      dispatchConnection({ type: "close", at: performance.now() });
      callbacksRef.current.onError?.(`cannot connect to "${url}": ${(e as Error).message}`);
      return;
    }
    wsRef.current = ws;

    ws.addEventListener("open", () => {
      // Only set connected if this is still the active WebSocket.
      // If connect() was called again, wsRef.current points to the new one.
      if (wsRef.current === ws) {
        dispatchConnection({ type: "open", at: performance.now() });
      }
    });

    ws.addEventListener("close", () => {
      // Only reset state if this is still the active WebSocket.
      // A stale close handler from a previous connection must not
      // corrupt the new connection's state.
      if (wsRef.current === ws) {
        dispatchConnection({ type: "close", at: performance.now() });
        wsRef.current = null;
      }
    });

    ws.addEventListener("error", () => {
      // The close event will fire after error, which resets state.
      // Nothing extra to do here.
    });

    ws.addEventListener("message", (event: MessageEvent) => {
      try {
        const msg = JSON.parse(event.data as string) as ServerMessage;
        if (dispatchServerMessage(msg, callbacksRef.current) === "reject") {
          // The error is already reported. Closing stops the states that would
          // otherwise follow it. The socket stops being the active one first,
          // so its close is not taken for a lost connection.
          if (wsRef.current === ws) {
            dispatchConnection({ type: "reject" });
            wsRef.current = null;
          }
          ws.close();
        }
      } catch {
        // Silently ignore malformed messages
      }
    });
  }, []);

  const send = useCallback((msg: ClientMessage) => {
    if (wsRef.current?.readyState === WebSocket.OPEN) {
      wsRef.current.send(JSON.stringify(msg));
    }
  }, []);

  // Clean up on unmount
  useEffect(() => {
    return () => {
      if (wsRef.current) {
        wsRef.current.close();
        wsRef.current = null;
      }
    };
  }, []);

  const isConnected = connection.status === "open";
  return { connect, disconnect, isConnected, connection, send };
}
