import { useEffect, useMemo, useRef } from "react";
import { type AttitudeState, resolveAttitude } from "../attitude.js";
import { getBodyRadius, resolveBodyDefinitions } from "../bodies.js";
import { OrbitSceneContents } from "../components/OrbitSceneContents.js";
import { IS_DEV } from "../env.js";
import type { ModelClipProgress } from "../modelClips.js";
import { ModelCreditScope } from "../modelCredits.js";
import type { OrbitPoint } from "../orbit.js";
import { type ResolvedModelChoice, resolveModelChoice } from "../satelliteModels.js";
import type { MarkerShape } from "../satelliteShapes.js";
import { finiteOrNull } from "../utils/finite.js";
import { useArikaReady } from "../wasm/useArikaReady.js";
import { toOrbitPoint } from "./adapt.js";
import { resolveFrameContext } from "./frameContext.js";
import { DEFAULT_VIEWER_FRAME, type OrbitSceneProps } from "./types.js";
import { useTrailBuffers } from "./useTrailBuffers.js";

/** Sanitize a public trail-clip index to a finite, non-negative integer (else undefined). */
function clampTrailIndex(value: number | undefined): number | undefined {
  if (value == null || !Number.isFinite(value) || value < 0) return undefined;
  return Math.floor(value);
}

/**
 * The orbit scene graph, for mounting inside your own @react-three/fiber `<Canvas>`.
 *
 * This is the framework boundary: it adapts the public {@link OrbitSceneProps}
 * (a central body + a list of satellites) onto the internal renderer, handling
 * frame resolution, trail buffers and arika WASM init, and renders the central
 * body, satellites and trails plus (by default) the orbit camera rig + controls.
 *
 * Unlike {@link OrbitViewer}, it does NOT create a Canvas or a wrapping element,
 * so you can compose it with your own lights, meshes, post-processing or camera.
 * Initialise your Canvas camera with `up = SCENE_UP`; with the default camera
 * package (`controls` not `false`) the rig keeps `camera.up` correct each frame.
 *
 * @example
 * ```tsx
 * <Canvas camera={{ up: SCENE_UP }}>
 *   <OrbitScene
 *     centralBody={{ id: "earth", radiusKm: 6378.137 }}
 *     satellites={[{ id: "sat-1", position: [7000, 0, 1500] }]}
 *   />
 * </Canvas>
 * ```
 */
export function OrbitScene({
  centralBody,
  bodies,
  satellites,
  referenceFrame = DEFAULT_VIEWER_FRAME,
  epochJd,
  time = 0,
  textureBaseUrl,
  textureVersion,
  defaultMarkerShape,
  atmosphereScale,
  directionVectors,
  controls = true,
  cameraFrom,
  axes = true,
  onModelCreditsChange,
}: OrbitSceneProps) {
  // The epoch, brought to a number the WASM can be called with.
  //
  // `??` and `!= null` stop at null and undefined, so `NaN` counts as supplied:
  // `Number()` on a broken CSV header gives one, and so does a JSON field that
  // arrived as a string. It would load arika and then reach every call the scene
  // makes with it — the Sun's direction, the Earth rotation angle, a body's
  // orientation — where an invalid transform spreads through the scene matrices
  // instead of the documented epoch-less fallback being used. `AttitudeScene`
  // normalises at this same seam.
  const epoch = finiteOrNull(epochJd);
  // Only load the arika WASM when an epoch is supplied (Sun/rotation features).
  const arikaReady = useArikaReady(epoch != null);

  // Body definitions: consumer-supplied bodies merged over the built-in defaults.
  const bodyDefinitions = useMemo(() => resolveBodyDefinitions(bodies), [bodies]);
  // Central-body radius: explicit prop wins; otherwise from the body definition.
  // Fail loudly rather than guess a scale — a wrong radius silently breaks the
  // entire scene's sizing.
  const centralBodyRadius = centralBody.radiusKm ?? getBodyRadius(centralBody.id, bodyDefinitions);
  if (centralBodyRadius == null) {
    throw new Error(
      `OrbitScene: central body "${centralBody.id}" has no radius. Pass ` +
        "centralBody.radiusKm, or add the body to `bodies` with a radiusKm.",
    );
  }

  // Current position per satellite. Each point is stamped with the satellite's
  // own `time` when given (else the scene-level `time`); the scene reads it back
  // as the simulation time driving that marker's body-fixed/ECEF transform, so
  // satellites frozen at different times stay aligned with their own trails.
  const satellitePositions = useMemo(() => {
    const map = new Map<string, OrbitPoint>();
    for (const sat of satellites) map.set(sat.id, toOrbitPoint(sat, sat.time ?? time));
    return map;
  }, [satellites, time]);

  // What each satellite says about its orientation, resolved at the boundary.
  // A claim the viewer cannot use has no spelling inside an `OrbitPoint`, so
  // it travels beside the positions rather than being encoded into one.
  const satelliteAttitudes = useMemo(() => {
    const map = new Map<string, AttitudeState>();
    for (const sat of satellites) {
      map.set(
        sat.id,
        sat.attitudeRefused
          ? { kind: "refused" }
          : resolveAttitude({
              qw: sat.attitude?.[0],
              qx: sat.attitude?.[1],
              qy: sat.attitude?.[2],
              qz: sat.attitude?.[3],
            }),
      );
    }
    return map;
  }, [satellites]);

  const satelliteNames = useMemo(() => {
    const map = new Map<string, string | null>();
    for (const sat of satellites) map.set(sat.id, sat.name ?? null);
    return map;
  }, [satellites]);

  // What callers chose; the renderer looks up a built-in one for the rest.
  const satelliteModels = useMemo(() => {
    const map = new Map<string, ResolvedModelChoice>();
    for (const sat of satellites) {
      if (sat.model != null) map.set(sat.id, resolveModelChoice(sat.model));
    }
    return map;
  }, [satellites]);

  const satelliteClipProgress = useMemo(() => {
    const map = new Map<string, ModelClipProgress>();
    for (const sat of satellites) {
      if (sat.modelClipProgress != null) map.set(sat.id, sat.modelClipProgress);
    }
    return map;
  }, [satellites]);

  // Per-satellite colour overrides from the public SatelliteState.color.
  const satelliteColors = useMemo(() => {
    const map = new Map<string, number | undefined>();
    for (const sat of satellites) map.set(sat.id, sat.color);
    return map;
  }, [satellites]);

  // Per-satellite marker shape overrides (the renderer falls back to
  // defaultMarkerShape, then to an automatic shape). null/omitted = no override.
  const satelliteShapes = useMemo(() => {
    const map = new Map<string, MarkerShape>();
    for (const sat of satellites) {
      if (sat.markerShape != null) map.set(sat.id, sat.markerShape);
    }
    return map;
  }, [satellites]);

  // Per-satellite trail clipping (playback scrub / time window). Public inputs are
  // sanitized to finite non-negative integers so a bad value can't produce an
  // invalid GPU draw range; absent entries draw the whole trail.
  const trailVisibleCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const sat of satellites) {
      const vc = clampTrailIndex(sat.trailDisplay?.visibleCount);
      if (vc != null) map.set(sat.id, vc);
    }
    return map;
  }, [satellites]);

  const trailDrawStarts = useMemo(() => {
    const map = new Map<string, number>();
    for (const sat of satellites) {
      const ds = clampTrailIndex(sat.trailDisplay?.drawStart);
      if (ds != null) map.set(sat.id, ds);
    }
    return map;
  }, [satellites]);

  // "auto" (and undefined) defers to the renderer's per-view default.
  const physicalScale =
    atmosphereScale === "physical" ? true : atmosphereScale === "visual" ? false : undefined;

  // Persistent per-satellite trail buffers (stable identity → incremental upload).
  // Streaming-mode satellites pass their own buffer through unchanged.
  const trailBuffers = useTrailBuffers(satellites);

  // Map the public frame onto the renderer's internal ReferenceFrame (incl.
  // local_orbital); the scene resolves the geometry itself via the shared
  // resolveSceneFrame kernel from the satellite positions it receives.
  const internalFrame = useMemo(
    () => resolveFrameContext(referenceFrame, () => undefined).referenceFrame,
    [referenceFrame],
  );

  // Only hand the scene an epoch once arika is loaded; otherwise its Sun/rotation
  // calls would run before the WASM is ready. Default lighting is used until then.
  const effectiveEpochJd = arikaReady ? epoch : null;

  // Dev/E2E-only: expose per-satellite trail buffer state so E2E can prove that
  // advancing `time` (or appending points) does not rebuild the trail — a stable
  // `generation` means no full GPU re-upload. See tests/orbit-viewer-lib.spec.ts.
  // `satellite` is the point the scene is given for a satellite (what playback
  // chose, before the scene places it), read through a ref so the hook is not
  // re-installed every frame.
  const satellitePositionsRef = useRef(satellitePositions);
  satellitePositionsRef.current = satellitePositions;
  useEffect(() => {
    if (!IS_DEV) return;
    const w = window as unknown as Record<string, unknown>;
    w.__debug_orbit_viewer = {
      trail: (id: string) => {
        const b = trailBuffers.get(id);
        return b ? { length: b.length, generation: b.generation } : null;
      },
      satellite: (id: string) => {
        const p = satellitePositionsRef.current.get(id);
        return p ? { t: p.t, x: p.x, y: p.y, z: p.z } : null;
      },
    };
    return () => {
      delete w.__debug_orbit_viewer;
    };
  }, [trailBuffers]);

  return (
    <ModelCreditScope onChange={onModelCreditsChange}>
      <OrbitSceneContents
        time={time}
        trailBuffers={trailBuffers}
        satellitePositions={satellitePositions}
        satelliteAttitudes={satelliteAttitudes}
        satelliteNames={satelliteNames}
        satelliteModels={satelliteModels}
        satelliteClipProgress={satelliteClipProgress}
        satelliteColors={satelliteColors}
        satelliteShapes={satelliteShapes}
        defaultMarkerShape={defaultMarkerShape}
        trailVisibleCounts={trailVisibleCounts}
        trailDrawStarts={trailDrawStarts}
        centralBody={centralBody.id}
        centralBodyRadius={centralBodyRadius}
        bodyDefinitions={bodyDefinitions}
        epochJd={effectiveEpochJd}
        referenceFrame={internalFrame}
        physicalScale={physicalScale}
        textureBaseUrl={textureBaseUrl}
        textureRevision={textureVersion}
        directionVectors={directionVectors}
        controls={controls}
        cameraFrom={cameraFrom}
        axes={axes}
      />
    </ModelCreditScope>
  );
}
