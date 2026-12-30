import { Canvas } from "@react-three/fiber";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { initArika } from "./wasm/arikaInit.js";

// Start loading arika WASM module immediately.
const arikaReady = initArika();

import type { TimeRange } from "@sksat/uneri";
import { unitAttitude } from "./attitude.js";
import { autoConnectDelay, isReconnecting } from "./autoConnect.js";
import { type CentralBodyChoice, resolveBodyDefinitions } from "./bodies.js";
import { AttitudeOverlay } from "./components/AttitudeOverlay.js";
import { CameraViewProbe } from "./components/CameraViewProbe.js";
import { NADIR_NEEDS_LENGTH } from "./components/DirectionVectorControls.js";
import { FarPlaneBeyondScene } from "./components/FarPlaneBeyondScene.js";
import { GraphPanel } from "./components/GraphPanel.js";
import { InitialCameraFit } from "./components/InitialCameraFit.js";
import { ModelCredits } from "./components/ModelCredits.js";
import type { ModelOverride, ModelSubject } from "./components/ModelSelector.js";
import { OrbitOverlay } from "./components/OrbitOverlay.js";
import type { OverlayPanel } from "./components/OverlayPanels.js";
import panelStyles from "./components/OverlayPanels.module.css";
import { PlaybackBar } from "./components/PlaybackBar.js";
import { SimConfigModal } from "./components/SimConfigModal.js";
import { SimInfoBar } from "./components/SimInfoBar.js";
import { StatusBar } from "./components/StatusBar.js";
import { type ViewMode, ViewSelector } from "./components/ViewSelector.js";
import {
  type DirectionVectorKind,
  drawableAtCentre,
  resolveDirectionVectors,
} from "./directionVectors.js";
import type { DisplayFrame, Vec3 as DisplayVec3 } from "./displayFrame.js";
import { celestialBodyId, isSatellite } from "./entityKind.js";
import { centrePositionIsUsable, resolveSceneFrame } from "./frameResolve.js";
import { toViewerReferenceFrame } from "./frameToViewer.js";
import { CSV_SOURCE_ID, RRD_SOURCE_ID, useFileSource } from "./hooks/useFileSource.js";
import { useMediaQuery } from "./hooks/useMediaQuery.js";
import { useRealtimePlayback } from "./hooks/useRealtimePlayback.js";
import { useSimInfoDerived } from "./hooks/useSimInfoDerived.js";
import { useSimulationData } from "./hooks/useSimulationData.js";
import { jointClipProgress } from "./joints.js";
import {
  type AttitudeBodyState,
  type AttitudeFrame,
  AttitudeScene,
  type DirectionVectorOptions,
  OrbitScene,
  type SatelliteState,
} from "./lib/index.js";
import { clipProgressAt } from "./modelClips.js";
import {
  NARROW_MAX_WIDTH,
  type OverlayPanelId,
  type PanelState,
  toggleCharts,
  toggleOverlay,
  visiblePanels,
} from "./panelState.js";
import type { ClientMessage } from "./protocol/generated/ClientMessage.js";
import { DEFAULT_FRAME, type FrameOrientation, type ReferenceFrame } from "./referenceFrame.js";
import {
  automaticModelName,
  BUILT_IN_MODEL_LABELS,
  getSatelliteModelConfig,
  type ModelCredit,
  resolveModelChoice,
  useSatelliteModelFailures,
} from "./satelliteModels.js";
import { type MarkerShape, readSatShapeParam, writeSatShapeParam } from "./satelliteShapes.js";
import { computeLvlhAxes, DEFAULT_CAMERA_POSITION, SCENE_UP } from "./sceneFrame.js";
import { useSourceRuntime } from "./sources/useSourceRuntime.js";
import { useWebSocketSource, WS_SOURCE_ID } from "./sources/useWebSocketSource.js";
import { NOMINAL_SPACECRAFT_SPAN } from "./spacecraftScale.js";
import hudStyles from "./styles/Hud.module.css";
import {
  type ForceKind,
  fullScaleForce,
  type LargestForces,
  largestForces,
  panelsAreDrawn,
  type SurfaceForceOptions,
  type SurfacePanel,
} from "./surfaceForces.js";
import { resolveTextureBaseUrl } from "./textureBaseUrl.js";
import { resolveDefaultWsUrl } from "./utils/defaultWsUrl.js";
import { finiteOrNull } from "./utils/finite.js";
import { planInitialRangeQuery } from "./utils/initialRangeQuery.js";
import {
  readBodyParam,
  readCameraFromParam,
  readSatelliteFrameParam,
  readSatModelParam,
  readTimeRangeParam,
  readViewParam,
  satModelFor,
  writeBodyParam,
  writeCenterParam,
  writeFrameParam,
  writeTimeRangeParam,
  writeViewParam,
} from "./utils/urlParams.js";
import { has_sun_ephemeris } from "./wasm/arikaInit.js";

const DEFAULT_WS_URL: string = resolveDefaultWsUrl({
  explicitWsUrl: import.meta.env.VITE_WS_URL,
  baseUrl: import.meta.env.BASE_URL,
  protocol: window.location.protocol,
  host: window.location.host,
});

// Build-time texture base URL — present when VITE_TEXTURE_BASE_URL is set at Vite startup.
const VITE_TEXTURE_BASE_URL = import.meta.env.VITE_TEXTURE_BASE_URL;

/**
 * Frame the legend asks the resolver with. Which arrows resolve depends on their
 * inputs, not on the frame, so any frame answers the question.
 */
const LEGEND_FRAME: DisplayFrame = { kind: "inertial", origin: null };

/**
 * Stands in for "the scene will have a Sun direction", which the scene computes
 * itself, from the lighting. Any direction answers the question.
 */
const SUN_PRESENT: DisplayVec3 = [1, 0, 0];

/** Both reference-direction arrows on, the starting state for either view. */
const NO_PANELS: readonly SurfacePanel[] = [];
const DEFAULT_DIRECTION_VECTORS: DirectionVectorOptions = { sun: true, nadir: true };

/**
 * Camera framing for the attitude view, whose scene unit is the spacecraft.
 * `InitialCameraFit` pulls it further back on a viewport narrower than square.
 */
const ATTITUDE_FOV = 50;
const ATTITUDE_CAMERA_POSITION: [number, number, number] = [4.3, 0, 2.15];

/** The bodies the scene draws: the app adds none of its own. */
const APP_BODIES = resolveBodyDefinitions();
const APP_BODY_OPTIONS = Object.entries(APP_BODIES).map(([id, { name }]) => ({
  id,
  name: name ?? id,
}));

/** The name of a centred satellite or recorded body, or its id when it has none. */
function centreDisplayName(
  id: string,
  ...lists: ({ id: string; name?: string | null }[] | undefined)[]
): string {
  return lists.flatMap((list) => list ?? []).find((entry) => entry.id === id)?.name ?? id;
}

/**
 * Why a local-orbital frame cannot be drawn, which both views state the same way:
 * the axes come from a position and a velocity, and the two have to span a plane.
 */
const ORBIT_PLANE_NEEDED = "Requires a position and velocity that define an orbit plane";

export function App() {
  // WASM initialization (must complete before rendering ECEF transforms)
  const [wasmReady, setWasmReady] = useState(false);
  useEffect(() => {
    arikaReady.then(() => setWasmReady(true));
  }, []);

  // What the reader asked for; `referenceFrame` below is what is shown.
  const [requestedFrame, setRequestedFrame] = useState<ReferenceFrame>(DEFAULT_FRAME);

  // A frame centred on a satellite or a recorded body that the `center` and
  // `frame` URL parameters asked for, until the source has it. Both arrive after
  // load, so the frame stays on the central body meanwhile, and an id that never
  // appears leaves it there. The request is kept in the URL while it waits, so a
  // reload (a kiosk restarting with the server) still asks for it. Any frame the
  // reader picks replaces it.
  const [pendingUrlFrame, setPendingUrlFrame] = useState<ReferenceFrame | null>(
    readSatelliteFrameParam,
  );
  const handleReferenceFrameChange = useCallback((frame: ReferenceFrame) => {
    setPendingUrlFrame(null);
    setRequestedFrame(frame);
  }, []);
  const urlFrame = pendingUrlFrame ?? requestedFrame;
  useEffect(() => {
    writeCenterParam(urlFrame.center);
    writeFrameParam(urlFrame);
  }, [urlFrame]);

  // Where the orbit camera starts (`cameraFrom`), read once: it places the camera
  // when a frame is entered and leaves it to the reader from then on.
  const [cameraFrom] = useState(readCameraFromParam);
  const [satModel] = useState(readSatModelParam);

  // The central body to show while there is no data, from the URL or the reader.
  const [chosenBody, setChosenBody] = useState(readBodyParam);
  // The last source's, which its data keeps on screen after the source is gone.
  const [lastSourceBody, setLastSourceBody] = useState<CentralBodyChoice | null>(null);
  const handleChosenBodyChange = useCallback((id: string) => {
    setChosenBody({ id, radiusKm: APP_BODIES[id].radiusKm });
    writeBodyParam(id);
  }, []);

  // Which presentation is showing, persisted to the URL. Each view keeps its own
  // display state: the orbit view's frame pairs a centre with an orientation, the
  // attitude view has only an orientation, and mapping one onto the other on every
  // switch would quietly change what the reader is looking at.
  const [view, setView] = useState<ViewMode>(() => readViewParam());
  const [attitudeFrame, setAttitudeFrame] = useState<AttitudeFrame>("inertial");
  const [selectedSatelliteId, setSelectedSatelliteId] = useState<string | null>(null);
  const [directionVectors, setDirectionVectors] =
    useState<DirectionVectorOptions>(DEFAULT_DIRECTION_VECTORS);
  useEffect(() => {
    writeViewParam(view);
  }, [view]);

  // Chart time range
  const [timeRange, setTimeRange] = useState<TimeRange>(() => readTimeRangeParam());

  // Sync timeRange to URL query parameter
  useEffect(() => {
    writeTimeRangeParam(timeRange);
  }, [timeRange]);

  const [wsUrl, setWsUrl] = useState(DEFAULT_WS_URL);

  const [forceOptions, setForceOptions] = useState<SurfaceForceOptions>({});
  // Satellite marker shape: global default (persisted to URL) + per-satellite overrides.
  const [defaultMarkerShape, setDefaultMarkerShape] = useState<MarkerShape | null>(() =>
    readSatShapeParam(),
  );
  useEffect(() => {
    writeSatShapeParam(defaultMarkerShape);
  }, [defaultMarkerShape]);
  const [markerShapeOverrides, setMarkerShapeOverrides] = useState<Map<string, MarkerShape>>(
    () => new Map(),
  );
  const handleMarkerShapeOverride = useCallback((satId: string, shape: MarkerShape | null) => {
    setMarkerShapeOverrides((prev) => {
      const next = new Map(prev);
      if (shape == null) next.delete(satId);
      else next.set(satId, shape);
      return next;
    });
  }, []);

  // The 3D model picked for a satellite, over the URL's and the one its name selects.
  const [modelOverrides, setModelOverrides] = useState<ReadonlyMap<string, ModelOverride>>(
    () => new Map(),
  );
  const handleModelOverride = useCallback((satId: string, model: ModelOverride | null) => {
    setModelOverrides((prev) => {
      const next = new Map(prev);
      if (model == null) next.delete(satId);
      else next.set(satId, model);
      return next;
    });
  }, []);

  // By view: the canvas of the view just left is still torn down, and may still
  // report, after the other has mounted.
  const [modelCredits, setModelCredits] = useState<Record<ViewMode, readonly ModelCredit[]>>({
    orbit: [],
    attitude: [],
  });

  const handleOrbitCredits = useCallback(
    (orbit: readonly ModelCredit[]) => setModelCredits((prev) => ({ ...prev, orbit })),
    [],
  );
  const handleAttitudeCredits = useCallback(
    (attitude: readonly ModelCredit[]) => setModelCredits((prev) => ({ ...prev, attitude })),
    [],
  );

  const [simConfigOpen, setSimConfigOpen] = useState(false);

  // Source Runtime (manages buffers, state, event dispatch)
  const runtime = useSourceRuntime();
  const {
    trailBuffers: trailBuffersMap,
    ingestBuffers: ingestBuffersMap,
    chartBuffer: runtimeChartBuffer,
    simInfo,
    serverState,
    terminatedSatellites,
    connectionState,
    sourceKind,
    textureRevision,
    chartBufferVersion,
    handleEvent,
    setActiveSourceId,
    resetBuffers,
  } = runtime;

  // An emptied history keeps its trail, with no points in it.
  const hasSamples = [...trailBuffersMap.values()].some((trail) => trail.length > 0);
  const hasSource = simInfo != null || hasSamples;

  // A centre the source does not have leaves the central body, seen from outside:
  // a close-up of a satellite that is gone puts the camera inside the body. The
  // request stands, for when that satellite is back. A satellite the source has
  // declared counts before its first sample, so a reconnection keeps the camera.
  const requestedId = requestedFrame.center.type === "satellite" ? requestedFrame.center.id : null;
  const centreIsHere =
    requestedId == null ||
    simInfo?.satellites.some(({ id }) => id === requestedId) === true ||
    (trailBuffersMap.get(requestedId)?.length ?? 0) > 0;
  const referenceFrame = centreIsHere ? requestedFrame : DEFAULT_FRAME;

  // A loaded file is a finished recording: it rests at its end and is replayed,
  // never followed live (viewer/DESIGN.md, the file source policy).
  const fileLoaded = sourceKind === "file" && connectionState === "complete";

  // File source
  const fileSource = useFileSource({ handleEvent });

  // Realtime playback (history scrubbing)
  const realtimePlayback = useRealtimePlayback(trailBuffersMap, terminatedSatellites, timeRange, {
    canFollowLive: !fileLoaded,
  });

  // Use ref for goLive to avoid including it in handleConnect deps.
  const goLiveRef = useRef(realtimePlayback.goLive);
  goLiveRef.current = realtimePlayback.goLive;

  // Pause at the end once, when the file finishes loading. Through a ref: the
  // callback changes with the time range, and re-running on that would throw
  // away where the user had moved the view.
  const pauseAtEndRef = useRef(realtimePlayback.pauseAtEnd);
  pauseAtEndRef.current = realtimePlayback.pauseAtEnd;
  useEffect(() => {
    if (fileLoaded) pauseAtEndRef.current();
  }, [fileLoaded]);

  // queryRange callback for useSimulationData fallback
  const sendRef = useRef<(msg: ClientMessage) => void>(() => {});
  const queryRange = useCallback((satId: string, tMin: number, tMax: number, maxPoints: number) => {
    sendRef.current({
      type: "query_range",
      t_min: tMin,
      t_max: tMax,
      max_points: maxPoints,
      entity_path: satId,
    });
  }, []);

  // Simulation data (DuckDB + chart pipeline)
  const simData = useSimulationData({
    simInfo,
    ingestBuffers: ingestBuffersMap,
    trailBuffers: trailBuffersMap,
    chartBuffer: runtimeChartBuffer,
    chartBufferVersion,
    playback: {
      isLive: realtimePlayback.snapshot.isLive,
      isPlaying: realtimePlayback.snapshot.isPlaying,
      currentTime: realtimePlayback.snapshot.currentTime,
      speed: realtimePlayback.snapshot.speed,
    },
    timeRange,
    sourceKind,
    queryRange,
  });

  // Start the view over for what the server is about to send.
  const switchToServer = useCallback(() => {
    resetBuffers();
    setActiveSourceId(WS_SOURCE_ID, "websocket");
    simData.resetZoomState();
    goLiveRef.current();
  }, [resetBuffers, setActiveSourceId, simData.resetZoomState]);

  const wsSource = useWebSocketSource({
    wsUrl,
    // Not when the dial goes out: until the server answers, the data received
    // before the connection was lost stays on screen.
    onReplace: switchToServer,
    handleEvent,
    trailBuffers: trailBuffersMap,
    simInfo,
    latestRequestedRangeRef: simData.latestRequestedRangeRef,
  });

  // Keep sendRef in sync with wsSource.send
  sendRef.current = wsSource.send;

  // Proactive initial range query
  //
  // The server's connect-time history is a bounded, sparse overview of the
  // entire simulation. For a client with a finite `timeRange` selected
  // (e.g. "last hour"), that overview is too sparse to render a smooth
  // chart. We compensate by pulling a higher-resolution slice of the
  // current display window via the existing `query_range` path, once per
  // WebSocket connection.
  //
  // Keyed off of `simInfo` identity: each new Info message from a fresh
  // connection is a distinct object, so this fires exactly once per
  // connect without needing manual reset logic.
  const firedInitialQueryForSimInfoRef = useRef<typeof simInfo>(null);
  // `trailBuffersMap` is mutated in place (it is a ref-held `Map`) so it
  // cannot be a real dep; `chartBufferVersion` is the observational
  // trigger bumped by the event dispatcher when new data arrives, and is
  // what actually makes this effect re-run after history lands.
  // biome-ignore lint/correctness/useExhaustiveDependencies: chartBufferVersion is the observational trigger; trailBuffersMap is read via a stable ref.
  useEffect(() => {
    if (!simInfo) {
      firedInitialQueryForSimInfoRef.current = null;
      return;
    }
    if (firedInitialQueryForSimInfoRef.current === simInfo) return;

    // Anchor the window on the most recent point we currently hold.
    let latestT = 0;
    for (const buf of trailBuffersMap.values()) {
      if (buf.length > 0) {
        const last = buf.getAll()[buf.length - 1];
        if (last && last.t > latestT) latestT = last.t;
      }
    }

    const plans = planInitialRangeQuery({
      simInfo,
      timeRange,
      latestT,
      alreadyQueried: false,
    });
    if (plans.length > 0) {
      // Tell the query_range staleness check that this window is what we
      // are currently asking for. Every plan in a multi-sat batch shares
      // the same (tMin, tMax) window, so a single update is enough. If
      // the user zooms before all responses arrive, `handleChartZoom`
      // will overwrite this with the zoom range and the in-flight
      // proactive responses are correctly dropped as stale.
      simData.latestRequestedRangeRef.current = {
        tMin: plans[0].tMin,
        tMax: plans[0].tMax,
      };
      for (const plan of plans) {
        queryRange(plan.satId, plan.tMin, plan.tMax, plan.maxPoints);
      }
      firedInitialQueryForSimInfoRef.current = simInfo;
    }
  }, [simInfo, timeRange, chartBufferVersion, queryRange, simData.latestRequestedRangeRef]);

  // Coordinator: connect
  const manualDisconnectRef = useRef(false);

  const handleConnect = useCallback(() => {
    manualDisconnectRef.current = false;
    fileSource.stopFileAdapter();
    fileSource.clearFileSourceActive();
    switchToServer();
    wsSource.connect();
  }, [
    wsSource.connect,
    switchToServer,
    fileSource.stopFileAdapter,
    fileSource.clearFileSourceActive,
  ]);

  const handleDisconnect = useCallback(() => {
    manualDisconnectRef.current = true;
    setSimConfigOpen(false);
    wsSource.disconnect();
  }, [wsSource.disconnect]);

  // The URL is editable whenever no socket is open. An edit gives up the old
  // server: a dial to it that is under way, and any later one.
  const handleWsUrlChange = useCallback(
    (url: string) => {
      setWsUrl(url);
      handleDisconnect();
    },
    [handleDisconnect],
  );

  // Coordinator: file load
  // Source switching is deferred until the file is validated (CSV parsed / RRD ready)
  // via the onBeforeEmit callback to avoid destroying the session on invalid files
  // and to prevent the auto-connect race condition.
  const handleFileLoad = useCallback(
    (file: File) => {
      // Any previous in-flight file adapter is stopped inside loadFile,
      // before the new load starts.
      fileSource.loadFile(file, () => {
        // Called after validation succeeds — safe to switch sources.
        // Set manualDisconnectRef to suppress auto-connect until fileSourceActive
        // becomes true (set by useFileSource right after this callback returns).
        manualDisconnectRef.current = true;
        // Also closes a socket that is still connecting.
        wsSource.disconnect();
        resetBuffers();
        simData.resetZoomState();
        setActiveSourceId(file.name.endsWith(".rrd") ? RRD_SOURCE_ID : CSV_SOURCE_ID, "file");
        goLiveRef.current();
        // NOTE: manualDisconnectRef stays true here. It is cleared by handleConnect
        // when the user explicitly clicks Connect. Auto-connect is gated by
        // fileSourceActive (set true by useFileSource after this callback), so
        // it won't fire while a file source is active.
      });
    },
    [
      wsSource.disconnect,
      fileSource.loadFile,
      resetBuffers,
      setActiveSourceId,
      simData.resetZoomState,
    ],
  );

  // Drag & Drop
  const [isDragOver, setIsDragOver] = useState(false);

  const handleDragOver = useCallback((e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragOver(true);
  }, []);

  const handleDragLeave = useCallback((e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragOver(false);
  }, []);

  const handleDrop = useCallback(
    (e: React.DragEvent) => {
      e.preventDefault();
      e.stopPropagation();
      setIsDragOver(false);
      const file = e.dataTransfer.files[0];
      if (file) handleFileLoad(file);
    },
    [handleFileLoad],
  );

  // Wire file input change through the coordinator
  const handleFileChange = useCallback(
    (e: React.ChangeEvent<HTMLInputElement>) => {
      const file = e.target.files?.[0];
      if (!file) return;
      handleFileLoad(file);
      e.target.value = "";
    },
    [handleFileLoad],
  );

  // Auto-connect
  const noAutoConnect = new URLSearchParams(window.location.search).has("noAutoConnect");

  const dialDelay = autoConnectDelay({
    connection: wsSource.connection,
    fileSourceActive: fileSource.fileSourceActive,
    manuallyDisconnected: manualDisconnectRef.current,
    autoConnectDisabled: noAutoConnect,
  });

  // biome-ignore lint/correctness/useExhaustiveDependencies: each closed connection is dialled again, also after the same delay as the one before.
  useEffect(() => {
    if (dialDelay === null) return;
    if (dialDelay === 0) {
      wsSource.connect();
      return;
    }
    const timer = setTimeout(wsSource.connect, dialDelay);
    return () => clearTimeout(timer);
  }, [dialDelay, wsSource.connection, wsSource.connect]);
  const reconnecting = isReconnecting(wsSource.connection, dialDelay);

  // Derived values
  const textureBaseUrl = useMemo(
    () => resolveTextureBaseUrl(wsSource.isConnected, wsUrl, VITE_TEXTURE_BASE_URL),
    [wsSource.isConnected, wsUrl, VITE_TEXTURE_BASE_URL],
  );

  useEffect(() => {
    if (!import.meta.env.DEV) return;
    const w = window as unknown as Record<string, unknown>;
    w.__debug_texture_base_url = textureBaseUrl;
    return () => {
      delete w.__debug_texture_base_url;
    };
  }, [textureBaseUrl]);

  // Values derived from the simulation metadata (with absent-simInfo defaults).
  const {
    centralBody,
    centralBodyRadius,
    epochJd,
    satelliteNames,
    activePerturbations,
    activeTorqueModels,
  } = useSimInfoDerived(simInfo, lastSourceBody && hasSamples ? lastSourceBody : chosenBody);

  useEffect(() => {
    if (simInfo == null) return;
    setLastSourceBody({ id: simInfo.central_body, radiusKm: simInfo.central_body_radius });
  }, [simInfo]);

  // A source can hand over an epoch that is not a number: the CSV header parser
  // runs `Number()` over `# epoch_jd` and forwards whatever comes out, so a
  // malformed header arrives as NaN — non-null, and useless. The scenes reject it
  // and fall back; the controls below must agree, or they offer a frame and a Sun
  // arrow that nothing draws.
  const epoch = finiteOrNull(epochJd);

  // The scenes draw the Sun only when arika can place this central body: for one
  // it cannot, `sun_direction_from_body` answers +X — the vernal equinox — and
  // that guess must not be drawn. Deciding here from the same predicate keeps the
  // control and the legend agreeing with the picture.
  const sunIsComputable = epoch != null && has_sun_ephemeris(centralBody);
  const sunUnavailableReason = sunIsComputable
    ? undefined
    : epoch == null
      ? "Requires epoch"
      : "No Sun ephemeris for this central body";

  // Sim-declared marker shapes (from SatelliteInfo); the viewer can override these.
  const satelliteSimShapes = useMemo(() => {
    if (!simInfo) return undefined;
    const m = new Map<string, MarkerShape>();
    for (const sat of simInfo.satellites) {
      if (sat.shape) m.set(sat.id, sat.shape);
    }
    return m;
  }, [simInfo]);

  /** Why the central body's rotating frame cannot be drawn, in either view. */
  const bodyFixedUnavailable =
    centralBody !== "earth"
      ? "The viewer models only Earth's rotation"
      : epoch == null
        ? "Requires epoch"
        : undefined;

  // Public display frame for <OrbitScene> (the app's UI state is the internal frame).
  // The scene turns any central body at the Earth's rate, so it is not asked to.
  const viewerFrame = useMemo(
    () =>
      toViewerReferenceFrame(
        referenceFrame.orientation === "body_fixed" && bodyFixedUnavailable != null
          ? { ...referenceFrame, orientation: "inertial" }
          : referenceFrame,
      ),
    [referenceFrame, bodyFixedUnavailable],
  );

  // Build the public SatelliteState[] for <OrbitScene>. Each satellite passes its
  // persistent TrailBuffer straight through (streaming mode), so trail growth stays
  // decoupled from React re-renders — no per-render point materialization.
  const snapshot = realtimePlayback.snapshot;
  // biome-ignore lint/correctness/useExhaustiveDependencies: trailBuffersMap is a stable ref-held Map mutated in place; `snapshot` triggers rebuilds on position/playback changes, and `chartBufferVersion` (bumped on ingest AND on resetBuffers) triggers rebuilds when the map is cleared — without it a reset would leave stale satellites referencing detached buffers, since an empty-buffer reset publishes no new snapshot.
  const satellites = useMemo<SatelliteState[]>(() => {
    const list: SatelliteState[] = [];
    for (const [id, buf] of trailBuffersMap) {
      const pos = snapshot.satellitePositions.get(id);
      // No current position means an empty buffer (positions are interpolated from
      // the buffers) — nothing to render, so skip it.
      if (!pos) continue;
      const visibleCount = snapshot.isLive ? undefined : snapshot.trailVisibleCounts.get(id);
      const drawStart = timeRange != null ? snapshot.trailDrawStarts.get(id) : undefined;
      const picked = modelOverrides.get(id);
      const given = picked == null ? satModelFor(satModel, id) : null;
      const trailDisplay =
        visibleCount != null || drawStart != null ? { visibleCount, drawStart } : undefined;
      list.push({
        id,
        position: [pos.x, pos.y, pos.z],
        velocity: [pos.vx, pos.vy, pos.vz],
        // The interpolated point's own time — clamped for terminated/out-of-span
        // satellites — so its body-fixed marker transform uses the right epoch.
        time: pos.t,
        // All four components or none, matching `hasQuaternion` in `orbit.ts`.
        //
        // A complete tuple passes through whatever it holds, zero and non-finite
        // included, and the scene reads the refusal back off it — so an unusable
        // attitude does reach the scene as one. What cannot arrive is a *partly*
        // decoded tuple, and no source produces one: the rrd decoder yields four
        // components or none, and the WS payload carries the tuple as one value.
        attitude:
          pos.qw != null && pos.qx != null && pos.qy != null && pos.qz != null
            ? [pos.qw, pos.qx, pos.qy, pos.qz]
            : undefined,
        name: satelliteNames?.get(id) ?? undefined,
        model: picked ?? given?.model,
        // At the satellite's own time, so that one frozen at its last sample stops
        // moving with it.
        // What the simulation reports of a joint goes before what the URL schedules.
        modelClipProgress: given
          ? {
              ...clipProgressAt(given.clips, pos.t),
              ...jointClipProgress(given.jointClips, pos.joints ?? []),
            }
          : undefined,
        markerShape: markerShapeOverrides.get(id) ?? satelliteSimShapes?.get(id),
        trailBuffer: buf,
        trailDisplay,
      });
    }
    return list;
  }, [
    snapshot,
    chartBufferVersion,
    satelliteNames,
    markerShapeOverrides,
    satelliteSimShapes,
    satModel,
    modelOverrides,
    timeRange,
  ]);

  /** The orbit view's centred satellite, when it is one the viewer still has. */
  const centredSatellite = useMemo(() => {
    if (referenceFrame.center.type !== "satellite") return null;
    const id = referenceFrame.center.id;
    return satellites.find((s) => s.id === id) ?? null;
  }, [referenceFrame, satellites]);
  const centredSatelliteId = centredSatellite?.id ?? null;

  // The attitude view's subject: a spacecraft the viewer still has. Derived
  // rather than kept in sync, so there is no render where the list holds
  // spacecraft and the subject is still null — the `<select>` would be showing a
  // value none of its options carry.
  //
  // A satellite-centred orbit view hands over its centre; otherwise the reader's
  // own choice stands while it is still in the list, and the first spacecraft
  // takes over when it is not — which happens when the source changes, not when
  // a satellite terminates: a terminated one keeps its buffers and its last
  // state, and its final attitude is worth looking at. The centre is only a
  // candidate while it is in the list too, since a frame can name a satellite the
  // current source never had.
  //
  // The chosen id is left alone when its spacecraft goes missing, so a source
  // that brings it back returns to it rather than stranding the reader on a
  // fallback they never picked.
  /**
   * The spacecraft among the entities, which is what the attitude view is about.
   *
   * A recording carries a trail for every entity it logged, the Moon and a
   * reference orbit included. They reach this list the same way a satellite does,
   * so without this the attitude selector offers the Moon as a subject — and picks
   * it when it sorts first.
   */
  const spacecraft = useMemo(() => satellites.filter((s) => isSatellite(s.id)), [satellites]);

  /** The recorded celestial bodies, which the orbit view can be centred on. */
  const centreBodies = useMemo(
    () =>
      satellites.flatMap(({ id }) => {
        const bodyId = celestialBodyId(id);
        if (bodyId == null) return [];
        const name = APP_BODIES[bodyId]?.name ?? bodyId;
        // A body recorded in pieces has one entity per piece below its own path.
        const piece = id.split("/").slice(4).join("/");
        return [{ id, name: piece ? `${name} (${piece})` : name }];
      }),
    [satellites],
  );

  // Apply the URL's frame once its centre is one the Center selector offers: a
  // satellite of the source's list, or a recorded body.
  useEffect(() => {
    if (pendingUrlFrame?.center.type !== "satellite") return;
    const id = pendingUrlFrame.center.id;
    if (![...(simInfo?.satellites ?? []), ...centreBodies].some((s) => s.id === id)) return;
    setRequestedFrame(pendingUrlFrame);
    setPendingUrlFrame(null);
  }, [pendingUrlFrame, simInfo, centreBodies]);

  const attitudeSubjectId = useMemo(() => {
    if (selectedSatelliteId != null && spacecraft.some((s) => s.id === selectedSatelliteId)) {
      return selectedSatelliteId;
    }
    // A centred body is no subject either, so it is taken only when it is one of
    // the spacecraft.
    const centred = spacecraft.some((s) => s.id === centredSatelliteId) ? centredSatelliteId : null;
    return centred ?? spacecraft[0]?.id ?? null;
  }, [spacecraft, centredSatelliteId, selectedSatelliteId]);

  const handleViewChange = useCallback(
    (next: ViewMode) => {
      // Switching from a satellite-centred orbit view carries that satellite over:
      // it is the one the reader was already looking at. A centred celestial body
      // is no attitude subject, and writing it here would replace the spacecraft
      // the reader had chosen in the attitude view with one the subject filter
      // then discards — so only a spacecraft is carried.
      if (
        next === "attitude" &&
        centredSatelliteId != null &&
        spacecraft.some((s) => s.id === centredSatelliteId)
      ) {
        setSelectedSatelliteId(centredSatelliteId);
      }
      setView(next);
    },
    [centredSatelliteId, spacecraft],
  );

  /**
   * The spacecraft the attitude view can offer: the ones being rendered, which is
   * the same list the selection is validated against. The simulation's declared
   * list arrives with the `info` message, before any state does, and offering a
   * spacecraft from it would leave the select with no matching option until the
   * first sample landed.
   */
  const attitudeSubjects = useMemo(
    () => spacecraft.map((s) => ({ id: s.id, name: s.name })),
    [spacecraft],
  );

  const modelFailures = useSatelliteModelFailures();
  /** The spacecraft drawn, and what each is drawn with when nothing is picked. */
  // biome-ignore lint/correctness/useExhaustiveDependencies: `modelFailures` is not read, but a failure changes what `getSatelliteModelConfig` answers.
  const modelSubjects = useMemo<ModelSubject[]>(
    () =>
      spacecraft.map(({ id, name, model: chosen }) => {
        const model = satModelFor(satModel, id)?.model;
        const builtIn =
          model == null ? automaticModelName(id, name) : "builtIn" in model ? model.builtIn : null;
        const wanted = chosen ?? automaticModelName(id, name) ?? "marker";
        return {
          id,
          name,
          failed:
            wanted !== "marker" &&
            getSatelliteModelConfig(id, name, resolveModelChoice(wanted)) == null,
          automatic:
            builtIn != null
              ? BUILT_IN_MODEL_LABELS[builtIn]
              : model != null
                ? "from URL"
                : "marker",
        };
      }),
    [spacecraft, satModel, modelFailures],
  );

  /** The sample of a satellite at the time shown. */
  const sampleOf = (id: string | null) =>
    id == null ? undefined : snapshot.satellitePositions.get(id);

  const attitudeForces = sampleOf(attitudeSubjectId)?.forces;
  const attitudeSurface = useMemo(
    () => simInfo?.satellites.find((s) => s.id === attitudeSubjectId)?.panels ?? NO_PANELS,
    [simInfo, attitudeSubjectId],
  );
  /**
   * What a full arrow stands for: a round number above the largest force received
   * so far.
   */
  // biome-ignore lint/correctness/useExhaustiveDependencies: trailBuffersMap is a stable ref-held Map mutated in place; chartBufferVersion says when.
  const forceScale = useMemo<LargestForces>(() => {
    const buffer = attitudeSubjectId == null ? null : trailBuffersMap.get(attitudeSubjectId);
    const scale: LargestForces = {};
    for (const [kind, newtons] of Object.entries(buffer ? largestForces(buffer) : {})) {
      scale[kind as ForceKind] = fullScaleForce(newtons) ?? undefined;
    }
    return scale;
  }, [chartBufferVersion, attitudeSubjectId]);

  /**
   * The attitude view's subject. Null when the chosen spacecraft has no attitude:
   * this view has nothing to show then, and inventing an identity quaternion would
   * present "no data" as "pointing at the reference frame".
   */
  const attitudeBody = useMemo<AttitudeBodyState | null>(() => {
    const sat = spacecraft.find((s) => s.id === attitudeSubjectId);
    if (sat?.attitude == null) return null;
    return {
      id: sat.id,
      attitude: sat.attitude,
      position: sat.position,
      velocity: sat.velocity,
      time: sat.time,
      name: sat.name,
      model: sat.model,
      modelClipProgress: sat.modelClipProgress,
      color: sat.color,
      markerShape: sat.markerShape,
      surface: attitudeSurface,
      forces: attitudeForces,
      forceScale,
    };
  }, [spacecraft, attitudeSubjectId, attitudeSurface, attitudeForces, forceScale]);

  /**
   * Which arrows a scene would draw for a spacecraft at this position — asked of
   * the resolver the scenes use, not re-derived from "is the input present". A
   * position can be there and still not yield a direction (zero, or non-finite
   * from a file source), and a control that offers an arrow the scene then drops
   * is lying.
   *
   * The kinds a resolver returns do not depend on the display frame, so the
   * inertial one stands in; the Sun's own direction is computed inside the scene,
   * so an epoch is all the app can know about it.
   */
  const resolvedVectorKinds = useCallback(
    (
      position: DisplayVec3 | null | undefined,
      options: DirectionVectorOptions,
    ): readonly DirectionVectorKind[] =>
      resolveDirectionVectors({
        frame: LEGEND_FRAME,
        sunDisplay: sunIsComputable ? SUN_PRESENT : null,
        positionEci: position ?? null,
        options,
      }).map((v) => v.kind),
    [sunIsComputable],
  );

  /**
   * What each view *could* draw, which is the separate question a disabled
   * control answers: a direction switched off is not an unavailable one.
   */
  const attitudeDrawableKinds = useMemo<readonly DirectionVectorKind[]>(
    () =>
      attitudeBody == null
        ? []
        : resolvedVectorKinds(attitudeBody.position, DEFAULT_DIRECTION_VECTORS),
    [resolvedVectorKinds, attitudeBody],
  );

  /**
   * The arrows the orbit view would draw at its centre.
   *
   * A centred celestial body draws none: `OrbitSceneContents` takes the
   * `CelestialBody` branch for those ids and returns before the arrows, so
   * computing them from the body's position would offer the Sun and give nadir a
   * reason about position length — over a scene with no arrows in it at all.
   * Replayed recordings put those ids in the entity list, so a reader can centre
   * on one.
   */
  const orbitDrawableKinds = useMemo<readonly DirectionVectorKind[]>(() => {
    if (centredSatellite == null) return [];
    if (celestialBodyId(centredSatellite.id) != null) return [];
    return drawableAtCentre({ positionEci: centredSatellite.position, sunIsComputable });
  }, [centredSatellite, sunIsComputable]);

  /**
   * The display orientation the attitude view actually renders in.
   *
   * A request whose inputs are absent falls back to inertial in the scene, so the
   * selection is normalised here rather than left showing "LVLH" over inertial
   * axes — the data behind a choice can disappear after it was made (a satellite
   * terminates, a source without velocities takes over).
   *
   * Local-orbital asks `computeLvlhAxes`, the same function the scene resolves
   * with: a position and a velocity can both be present and still not span an
   * orbit frame (parallel, zero, non-finite).
   */
  const attitudeFrameAvailable = useCallback(
    (frame: AttitudeFrame) => {
      if (frame === "localOrbital") {
        return (
          computeLvlhAxes(attitudeBody?.position ?? null, attitudeBody?.velocity ?? null) != null
        );
      }
      if (frame === "bodyFixed") return bodyFixedUnavailable == null;
      return true;
    },
    [attitudeBody, bodyFixedUnavailable],
  );
  /**
   * The frame the attitude view is actually drawn in: the request, gated on what
   * the data supports.
   *
   * Derived rather than written back into the state. An effect that corrected the
   * selection would run after the render it corrects, leaving one frame where the
   * selector named `localOrbital` while the scene had already fallen back to
   * inertial — and it would also forget the request, so a momentary gap in the
   * velocity would drop the reader out of the frame they chose for good.
   */
  const drawnAttitudeFrame: AttitudeFrame = attitudeFrameAvailable(attitudeFrame)
    ? attitudeFrame
    : "inertial";

  /**
   * The orientation the orbit view is drawn in, which the selector reports.
   *
   * Asked of `resolveSceneFrame`, the kernel the scene resolves with, rather than
   * re-tested here: the request falls back to inertial in more ways than one, and
   * a second description of them drifts. Local-orbital needs a position and a
   * velocity that span an orbit plane, and a centred *body* keeps its IAU
   * orientation whatever is requested — both answered by `lvlhActive`.
   *
   * Body-fixed is what `viewerFrame` hands the scene, on the same condition.
   *
   * The request stays in `referenceFrame`, which a centre change is computed
   * from, so a momentary gap in the velocity does not discard it.
   */
  const drawnOrbitFrame = useMemo(
    () =>
      resolveSceneFrame(
        referenceFrame,
        (id) => {
          const sat = satellites.find((s) => s.id === id);
          return sat ? { position: sat.position, velocity: sat.velocity ?? null } : null;
        },
        (id) => celestialBodyId(id) != null,
      ),
    [referenceFrame, satellites],
  );
  /**
   * Why the orbit view cannot draw its LVLH frame for the current centre.
   *
   * Asked hypothetically, so it cannot come from `drawnOrbitFrame`: that resolves
   * the *current* request, and while the reader sits in inertial it says nothing
   * about whether the orbit frame would work. `computeLvlhAxes` is the function
   * the scene resolves with, and a centred body keeps its IAU orientation
   * whatever is asked.
   */
  const orbitLvlhUnavailable: string | undefined = (() => {
    if (referenceFrame.center.type !== "satellite") return undefined;
    // The frame names a satellite the viewer holds no sample for — before the
    // first arrives, or after a source change took it away. The scene draws
    // inertial until one lands, so the option would sit enabled over a frame it
    // cannot produce.
    if (centredSatellite == null) return "Waiting for this spacecraft's data";
    if (celestialBodyId(centredSatellite.id) != null) {
      return "A body keeps its own orientation";
    }
    return computeLvlhAxes(centredSatellite.position, centredSatellite.velocity ?? null) != null
      ? undefined
      : ORBIT_PLANE_NEEDED;
  })();

  const drawnOrbitOrientation: FrameOrientation =
    referenceFrame.orientation === "local_orbital"
      ? drawnOrbitFrame.lvlhActive
        ? "local_orbital"
        : "inertial"
      : referenceFrame.orientation === "body_fixed" && bodyFixedUnavailable != null
        ? "inertial"
        : referenceFrame.orientation;

  /**
   * Whether the attitude view draws the body axes.
   *
   * The subject can be on screen without them: this app forwards a zero or
   * non-finite quaternion, and `AttitudeScene` brings it to unit norm or refuses
   * it, drawing the marker that shows no orientation. The legend reads this so it
   * cannot name a triad the reader has no way to see.
   */
  const attitudeBodyAxesDrawn = unitAttitude(attitudeBody?.attitude) != null;

  // Renders again when a model fails: the marker is then what is drawn.
  useSatelliteModelFailures();
  const attitudePanelsDrawn =
    attitudeSurface.length > 0 &&
    attitudeBodyAxesDrawn &&
    panelsAreDrawn(
      forceOptions,
      attitudeBody != null &&
        getSatelliteModelConfig(
          attitudeBody.id,
          attitudeBody.name,
          attitudeBody.model && resolveModelChoice(attitudeBody.model),
        ) != null,
      attitudeForces,
    );

  // Total points across all satellite buffers.
  // chartBufferVersion bumps on data ingest AND on resetBuffers (clear),
  // so this recalculates when data arrives or buffers are cleared.
  // Note: trailBuffersMap is mutated in place, so we can't use it as a dep.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const totalPoints = useMemo(() => {
    let count = 0;
    for (const buf of trailBuffersMap.values()) count += buf.length;
    return count;
  }, [chartBufferVersion]);

  const showPlaybackBar = totalPoints > 0;

  // Auto-close SimConfig modal when leaving idle state or disconnecting
  useEffect(() => {
    if (serverState !== "idle" || !wsSource.isAnswered) {
      setSimConfigOpen(false);
    }
  }, [serverState, wsSource.isAnswered]);

  const handleOpenSimConfig = useCallback(() => {
    setSimConfigOpen(true);
  }, []);

  const handleCloseSimConfig = useCallback(() => {
    setSimConfigOpen(false);
  }, []);

  // Any of the range buttons, the selected one included, leaves a zoom.
  const handleTimeRangeChange = useCallback(
    (range: TimeRange) => {
      simData.clearZoom();
      setTimeRange(range);
    },
    [simData.clearZoom],
  );

  const narrow = useMediaQuery(`(max-width: ${NARROW_MAX_WIDTH}px)`);
  const [panelState, setPanelState] = useState<PanelState>(() => ({
    overlay: null,
    charts: !narrow,
  }));
  const hasRun = simInfo != null;
  const panels = visiblePanels(panelState, { narrow, hasRun });
  const handleTogglePanel = useCallback(
    (id: OverlayPanelId) => setPanelState((prev) => toggleOverlay(prev, id, { narrow, hasRun })),
    [narrow, hasRun],
  );
  const handleToggleCharts = useCallback(
    () => setPanelState((prev) => toggleCharts(prev, { narrow, hasRun })),
    [narrow, hasRun],
  );

  // A window short enough to scroll its panels can hold the file's result out of
  // sight, so each new one is brought into view.
  const fileNoticeRef = useRef<HTMLDivElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs for each new message
  useEffect(() => {
    fileNoticeRef.current?.scrollIntoView({ block: "nearest" });
  }, [fileSource.orbitInfo]);
  // After the effect above: when a load brings both and only one fits, the warning
  // is the one to show.
  const fileSizeWarningRef = useRef<HTMLDivElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs for each new warning
  useEffect(() => {
    fileSizeWarningRef.current?.scrollIntoView({ block: "nearest" });
  }, [fileSource.sizeWarning]);

  if (!wasmReady) return null;

  const centreName =
    referenceFrame.center.type === "satellite"
      ? centreDisplayName(referenceFrame.center.id, simInfo?.satellites, centreBodies)
      : (APP_BODIES[centralBody]?.name ?? centralBody);

  const runPanel: OverlayPanel | null = simInfo && {
    id: "run",
    name: "Run",
    textOnly: true,
    content: (
      <SimInfoBar
        simInfo={simInfo}
        totalPoints={totalPoints}
        epochJd={epoch ?? undefined}
        activePerturbations={activePerturbations}
      />
    ),
  };

  // Outside the panels' scrolling column: a file that fails to load says so here,
  // in sight and clear of the controls whichever panel is open.
  const fileNotice = fileSource.orbitInfo && (
    <div
      ref={fileNoticeRef}
      className={panelStyles.notice}
      role="status"
      // biome-ignore lint/a11y/noNoninteractiveTabindex: a long message scrolls, and a keyboard needs a tab stop to do it
      tabIndex={0}
      title={fileSource.fileName}
      data-testid="orbit-info-file"
    >
      {fileSource.orbitInfo}
    </div>
  );

  const fileSizeWarning = fileSource.sizeWarning && (
    <div
      ref={fileSizeWarningRef}
      className={panelStyles.notice}
      role="status"
      data-testid="file-size-warning"
    >
      {fileSource.sizeWarning}
    </div>
  );

  // The charts are orbital, so the attitude view hides them.
  const showGraph = simData.dbReady && view === "orbit";

  return (
    <div
      className="app-root"
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      {isDragOver && (
        <div className="drop-overlay">
          <div className="drop-overlay-text">Drop a CSV or .rrd file to open it</div>
        </div>
      )}

      <div className="scene-container">
        {/* The orts app dogfoods the public scene APIs: it owns the Canvas
            (camera up = SCENE_UP, no global THREE.Object3D.DEFAULT_UP mutation)
            and feeds the scene the public state types. Keyed on the view so the
            camera props — read only at mount — apply to the view being shown;
            keyed on nothing else, or a frame change would rebuild the WebGL
            context and re-fetch every GLTF. */}
        <Canvas
          key={view}
          camera={{
            position: view === "attitude" ? ATTITUDE_CAMERA_POSITION : DEFAULT_CAMERA_POSITION,
            up: SCENE_UP,
            fov: view === "attitude" ? ATTITUDE_FOV : 60,
            near: 0.01,
            far: view === "attitude" ? 100 : 1000,
          }}
          gl={{ logarithmicDepthBuffer: view !== "attitude" }}
          style={{ position: "absolute", top: 0, left: 0, width: "100%", height: "100%" }}
        >
          {/* The app asks for the viewer's framing: the constants above are the
              viewing direction and a starting distance, and the fit settles the
              distance once the canvas has a size. The far plane above is the
              app's own, so keeping it beyond the spacecraft as the reader dollies
              out is the app's job — `AttitudeViewer` does the same for the plane
              it chooses, and neither touches a plane an embedder chose. */}
          {view === "attitude" && (
            <>
              <InitialCameraFit fov={ATTITUDE_FOV} reframe />
              <FarPlaneBeyondScene span={NOMINAL_SPACECRAFT_SPAN} />
            </>
          )}
          <CameraViewProbe />
          {view === "orbit" ? (
            <OrbitScene
              centralBody={{ id: centralBody, radiusKm: centralBodyRadius }}
              satellites={satellites}
              referenceFrame={viewerFrame}
              epochJd={epoch ?? undefined}
              time={snapshot.currentTime}
              defaultMarkerShape={defaultMarkerShape}
              directionVectors={directionVectors}
              atmosphereScale="visual"
              textureVersion={textureRevision}
              textureBaseUrl={textureBaseUrl}
              cameraFrom={cameraFrom ?? undefined}
              onModelCreditsChange={handleOrbitCredits}
            />
          ) : (
            attitudeBody != null && (
              <AttitudeScene
                centralBody={{ id: centralBody }}
                body={attitudeBody}
                orientation={drawnAttitudeFrame}
                epochJd={epoch ?? undefined}
                time={snapshot.currentTime}
                defaultMarkerShape={defaultMarkerShape}
                directionVectors={directionVectors}
                onModelCreditsChange={handleAttitudeCredits}
                // Decided here once, so that the control cannot say otherwise.
                forces={{ ...forceOptions, panels: attitudePanelsDrawn }}
              />
            )
          )}
        </Canvas>

        {/* Two states reach an empty attitude view, and they call for different
            words: no spacecraft has arrived to look at, or the one being looked
            at carries no attitude. Naming the second for the first would tell a
            reader watching a stream connect that their spacecraft has no
            attitude. */}
        {view === "attitude" &&
          attitudeBody == null &&
          (attitudeSubjectId == null ? (
            <div className="scene-placeholder" data-testid="attitude-no-spacecraft">
              Waiting for spacecraft data.
            </div>
          ) : (
            <div className="scene-placeholder" data-testid="attitude-no-data">
              No attitude data for this spacecraft.
            </div>
          ))}
      </div>

      {/* The panels, over the scene and beside it in the tree: what a panel
          receives must not reach the camera controls, which listen on the
          element around the canvas. */}
      <div className={hudStyles.hud}>
        <div className={hudStyles.top}>
          <StatusBar
            viewSelector={<ViewSelector view={view} onChange={handleViewChange} />}
            isConnected={wsSource.isConnected}
            isReconnecting={reconnecting}
            // Until this server answers, the state is the one the last server left.
            serverState={wsSource.isAnswered ? serverState : "unknown"}
            wsUrl={wsUrl}
            onWsUrlChange={handleWsUrlChange}
            onConnect={reconnecting ? wsSource.connect : handleConnect}
            onDisconnect={handleDisconnect}
            onPause={wsSource.handlePause}
            onResume={wsSource.handleResume}
            onTerminate={wsSource.handleTerminate}
            onLoadFileClick={fileSource.handleLoadClick}
            onOpenSimConfig={handleOpenSimConfig}
          />
        </div>
        <div className={hudStyles.left}>
          {view === "orbit" ? (
            <OrbitOverlay
              referenceFrame={referenceFrame}
              onReferenceFrameChange={handleReferenceFrameChange}
              satellites={simInfo?.satellites}
              bodies={centreBodies}
              centralBody={centralBody}
              centralBodyOptions={hasSource ? undefined : APP_BODY_OPTIONS}
              onCentralBodyChange={handleChosenBodyChange}
              epochJd={epoch ?? undefined}
              centreName={centreName}
              openPanel={panels.overlay}
              onTogglePanel={handleTogglePanel}
              runPanel={runPanel}
              defaultMarkerShape={defaultMarkerShape}
              onDefaultMarkerShapeChange={setDefaultMarkerShape}
              markerShapeOverrides={markerShapeOverrides}
              onMarkerShapeOverride={handleMarkerShapeOverride}
              modelSubjects={modelSubjects}
              modelOverrides={modelOverrides}
              onModelOverride={handleModelOverride}
              directionVectors={directionVectors}
              onDirectionVectorsChange={setDirectionVectors}
              centredSatelliteId={centredSatelliteId}
              drawnOrientation={drawnOrbitOrientation}
              lvlhUnavailable={orbitLvlhUnavailable}
              bodyFixedUnavailable={bodyFixedUnavailable}
              centreIsSpacecraft={
                centredSatellite == null || celestialBodyId(centredSatellite.id) == null
              }
              drawableVectorKinds={orbitDrawableKinds}
              sunUnavailable={sunUnavailableReason}
              centreIsPlaceable={
                centredSatellite != null && centrePositionIsUsable(centredSatellite.position)
              }
              joints={sampleOf(centredSatelliteId)?.joints}
              mechanisms={sampleOf(centredSatelliteId)?.mechanisms}
            />
          ) : (
            <AttitudeOverlay
              satellites={attitudeSubjects}
              selectedSatelliteId={attitudeSubjectId}
              onSelectedSatelliteChange={setSelectedSatelliteId}
              orientation={drawnAttitudeFrame}
              onOrientationChange={setAttitudeFrame}
              localOrbitalUnavailable={
                attitudeFrameAvailable("localOrbital") ? undefined : ORBIT_PLANE_NEEDED
              }
              bodyFixedUnavailable={bodyFixedUnavailable}
              sunUnavailable={sunUnavailableReason}
              nadirUnavailable={
                attitudeDrawableKinds.includes("nadir") ? undefined : NADIR_NEEDS_LENGTH
              }
              directionVectors={directionVectors}
              onDirectionVectorsChange={setDirectionVectors}
              modelSubjects={modelSubjects.filter((s) => s.id === attitudeSubjectId)}
              modelOverrides={modelOverrides}
              onModelOverride={handleModelOverride}
              hasBody={attitudeBody != null}
              bodyAxesDrawn={attitudeBodyAxesDrawn}
              forceOptions={forceOptions}
              onForceOptionsChange={setForceOptions}
              forces={attitudeForces}
              joints={sampleOf(attitudeSubjectId)?.joints}
              mechanisms={sampleOf(attitudeSubjectId)?.mechanisms}
              forceScale={forceScale}
              hasPanels={attitudeSurface.length > 0}
              panelsDrawn={attitudePanelsDrawn}
              openPanel={panels.overlay}
              onTogglePanel={handleTogglePanel}
              runPanel={runPanel}
            />
          )}
          {fileNotice}
          {fileSizeWarning}
        </div>
        <div className={hudStyles.right}>
          {showGraph && (
            <GraphPanel
              open={panels.charts}
              onToggle={handleToggleCharts}
              chartData={simData.isMultiSatellite ? undefined : simData.visibleChartData}
              multiChartData={simData.isMultiSatellite ? simData.multiChartData : undefined}
              isLoading={simData.chartsLoading}
              timeRange={timeRange}
              onTimeRangeChange={handleTimeRangeChange}
              zoomRange={simData.zoomRange}
              onZoom={simData.handleChartZoom}
              onZoomReset={simData.clearZoom}
              activePerturbations={activePerturbations}
              activeTorqueModels={activeTorqueModels}
            />
          )}
        </div>
        <div className={hudStyles.bottom}>
          {(view === "orbit" || attitudeBody != null) && (
            <ModelCredits
              credits={modelCredits[view]}
              style={{ width: "fit-content", margin: "0 0 6px auto" }}
            />
          )}
          {showPlaybackBar && (
            <PlaybackBar
              isPlaying={realtimePlayback.snapshot.isPlaying}
              fraction={realtimePlayback.snapshot.fraction}
              currentTime={realtimePlayback.snapshot.currentTime}
              timelineEnd={realtimePlayback.snapshot.timelineEnd}
              onTogglePlayPause={realtimePlayback.togglePlayPause}
              onSeekFraction={realtimePlayback.seekToFraction}
              speed={realtimePlayback.snapshot.speed}
              onSpeedChange={realtimePlayback.setSpeed}
              isLive={fileLoaded ? undefined : realtimePlayback.snapshot.isLive}
              onGoLive={fileLoaded ? undefined : realtimePlayback.goLive}
              epochJd={epoch}
              serverPacing={simInfo?.pacing}
              isOffline={!wsSource.isAnswered && !fileSource.fileSourceActive}
            />
          )}
        </div>
      </div>

      {/* SimConfig modal (centered overlay) */}
      <SimConfigModal
        isOpen={simConfigOpen && wsSource.isAnswered && serverState === "idle"}
        onStart={wsSource.handleStartSimulation}
        initialBody={centralBody}
        serverDefaultPacing={wsSource.serverDefaultPacing}
        onClose={handleCloseSimConfig}
      />

      <input
        ref={fileSource.fileInputRef}
        type="file"
        accept=".csv,.txt,.rrd"
        style={{ display: "none" }}
        onChange={handleFileChange}
      />
    </div>
  );
}
