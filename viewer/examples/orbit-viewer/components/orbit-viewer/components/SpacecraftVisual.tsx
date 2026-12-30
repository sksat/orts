import { Component, type ReactNode, Suspense, useEffect } from "react";
import { recordSpacecraftVisual } from "../debug/spacecraftVisual.js";
import type { Quat } from "../displayFrame.js";
import type { ModelClipProgress } from "../modelClips.js";
import {
  getSatelliteModelConfig,
  type ResolvedModelChoice,
  reportSatelliteModelFailure,
  useSatelliteModelFailures,
} from "../satelliteModels.js";
import { type MarkerShape, resolveMarkerShape } from "../satelliteShapes.js";
import { DEFAULT_SPHERE_RADIUS, defaultAxisLength } from "../spacecraftScale.js";
import { BodyAxes } from "./BodyAxes.js";
import { PrimitiveMarker } from "./PrimitiveMarker.js";
import { SatelliteModel } from "./SatelliteModel.js";

interface SphereMarkerProps {
  position: [number, number, number];
  color: number;
  radius?: number;
}

export function SphereMarker({
  position,
  color,
  radius = DEFAULT_SPHERE_RADIUS,
}: SphereMarkerProps) {
  return (
    <mesh position={position}>
      <sphereGeometry args={[radius, 16, 16]} />
      <meshBasicMaterial color={color} />
    </mesh>
  );
}

interface ModelLoadBoundaryProps {
  modelUrl: string;
  children: ReactNode;
}

/**
 * Catches a model that cannot be loaded and reports it, after which the lookup
 * answers "no model" and the marker stands in.
 */
class ModelLoadBoundary extends Component<ModelLoadBoundaryProps, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError(): { failed: boolean } {
    return { failed: true };
  }

  componentDidCatch(error: unknown): void {
    reportSatelliteModelFailure(this.props.modelUrl, error);
  }

  render(): ReactNode {
    return this.state.failed ? null : this.props.children;
  }
}

interface SpacecraftVisualProps {
  /** Position in scene units, already expressed in the display frame. */
  position: [number, number, number];
  /**
   * Body-to-display quaternion [w, x, y, z], already expressed in the display
   * frame. Absent means no attitude is known: the body axes are not drawn and the
   * automatic marker shape falls back to a sphere.
   */
  quaternion?: Quat;
  /** Satellite identifier for the 3D model lookup and the E2E attitude hook. */
  satId?: string;
  /** Satellite display name, used as the model-lookup fallback. */
  satName?: string | null;
  /** What the caller chose to draw it with; without it, a built-in model may match. */
  model?: ResolvedModelChoice | null;
  /** Where the model's animation clips are. */
  modelClipProgress?: ModelClipProgress;
  /** Marker colour (default: 0xff4444). */
  color?: number;
  /**
   * Resolved marker shape for spacecraft without a 3D model. When omitted, falls
   * back to automatic (orientation-revealing cube when an attitude is present,
   * else a sphere). A GLTF model, when available, stands in for the marker —
   * except for a refused attitude, which suppresses both.
   */
  markerShape?: MarkerShape;
  /** Drawn in place of the marker, and like it only without a 3D model. */
  marker?: ReactNode;
  /** Sphere radius / cube half-extent in scene units. */
  markerSize?: number;
  /** Body-axis length in scene units. */
  axisLength?: number;
  /** Model scale, overriding the registry's own (scene units per model unit). */
  modelScale?: number;
  /**
   * The spacecraft's apparent size in scene units. Passing it draws the body axes
   * as named arrows rather than one-pixel lines — see {@link BodyAxes}.
   */
  visualSpan?: number;
  /**
   * Whether this spacecraft claimed an orientation that could not be used
   * (default false) — a quaternion that named no rotation, or one carrying a
   * non-finite component.
   *
   * Nothing drawn for such a sample may imply an orientation, so this suppresses
   * both the registered 3D model, which would sit at its own default orientation,
   * and the cube marker, whose faces would read as measured axes. A spacecraft
   * that arrived with no attitude at all is a different case: there a model is a
   * position marker and reads as one, which is the orbit view's documented
   * behaviour.
   */
  attitudeRefused?: boolean;
}

/**
 * One spacecraft as it is drawn: a 3D model when the registry knows this
 * satellite and its attitude was not refused, else a marker, plus its body axes.
 *
 * Takes only display-frame values — a scene position and a body-to-display
 * quaternion — so it carries no frame semantics of its own and both the orbit
 * and the attitude view can draw a spacecraft the same way. Deciding *where* a
 * spacecraft is and *which* frame it is drawn in belongs to the caller.
 *
 * The size defaults are the orbit view's: sizes are relative to the model's
 * configured scale, which is itself relative to the central body's radius. A view
 * with a different spatial scale (the attitude view normalises the spacecraft's
 * apparent size) passes its own `markerSize` / `axisLength` / `modelScale`.
 */
export function SpacecraftVisual({
  position,
  quaternion,
  satId,
  satName,
  model,
  modelClipProgress,
  color = 0xff4444,
  markerShape,
  marker,
  markerSize,
  axisLength,
  modelScale,
  visualSpan,
  attitudeRefused = false,
}: SpacecraftVisualProps) {
  // Renders again when a model fails, so the marker takes its place.
  useSatelliteModelFailures();
  const modelConfig =
    !attitudeRefused && satId != null ? getSatelliteModelConfig(satId, satName, model) : null;
  // (dev/E2E only) Which of the two visuals this component selected.
  useEffect(() => {
    if (!satId) return;
    return recordSpacecraftVisual(satId, modelConfig ? "model" : "marker");
  }, [satId, modelConfig]);
  // The default axis length follows the scale the model is *drawn* at, not the
  // registry's: overriding one without the other would silently change the ratio
  // between a spacecraft and its axes.
  const resolvedAxisLength = axisLength ?? defaultAxisLength(modelConfig, modelScale);

  const bodyAxes = quaternion ? (
    <BodyAxes
      position={position}
      quaternion={quaternion}
      axisLength={resolvedAxisLength}
      debugId={satId}
      visualSpan={visualSpan}
    />
  ) : null;

  if (modelConfig) {
    return (
      <>
        <ModelLoadBoundary key={modelConfig.modelUrl} modelUrl={modelConfig.modelUrl}>
          <Suspense
            fallback={<SphereMarker position={position} color={color} radius={markerSize} />}
          >
            <SatelliteModel
              position={position}
              config={modelConfig}
              scale={modelScale}
              quaternion={quaternion}
              clipProgress={modelClipProgress}
            />
          </Suspense>
        </ModelLoadBoundary>
        {bodyAxes}
      </>
    );
  }

  // Pick the marker shape: caller-resolved override/default, else automatic
  // (orientation-revealing cube when attitude is present — a sphere looks identical
  // at every orientation — sphere otherwise).
  const shape = resolveMarkerShape({
    override: markerShape,
    hasAttitude: quaternion != null,
    attitudeRefused,
  });
  const fallbackMarker =
    marker != null ? (
      marker
    ) : shape === "sphere" ? (
      <SphereMarker position={position} color={color} radius={markerSize} />
    ) : (
      <PrimitiveMarker position={position} quaternion={quaternion} size={markerSize} />
    );
  return (
    <>
      {fallbackMarker}
      {bodyAxes}
    </>
  );
}
