import { useSyncExternalStore } from "react";

/** Rendering configuration for a satellite with a known 3D model. */
export interface SatelliteModelConfig {
  /** URL to the GLB model file. */
  modelUrl: string;
  /** Scale factor applied to the loaded model for body-centered (exaggerated) display. */
  scale: number;
  /**
   * Euler rotation [rx, ry, rz] in radians (three.js XYZ order) from the model's
   * own axes to the spacecraft body axes; the body attitude is applied on top.
   */
  rotation: [number, number, number];
  /** Physical span of the real satellite in km (e.g. ISS = 0.109 km). */
  physicalSpanKm?: number;
  /**
   * Native span of the 3D model in model-local units (before any scale).
   * Used to compute true-scale: trueScale = (physicalSpanKm / bodyRadius) / nativeSpanUnits.
   */
  nativeSpanUnits?: number;
}

const MODEL_REGISTRY: Record<string, SatelliteModelConfig> = {
  iss: {
    modelUrl:
      "https://assets.science.nasa.gov/content/dam/science/psd/solar/2023/09/i/ISS_stationary.glb",
    scale: 0.0003,
    rotation: [0, 0, 0],
    physicalSpanKm: 0.109, // ~109 m
    nativeSpanUnits: 111.99,
  },
};

/**
 * The ISS entry's drawn size, in central-body radii (about 0.034). A model given
 * without its own scale is drawn this large, so it reads like the built-in one.
 */
export const DEFAULT_MODEL_DISPLAY_SPAN = 0.0003 * 111.99;

/**
 * A 3D model to draw a spacecraft with. The spacecraft's attitude turns it; with
 * no attitude it stands unrotated, as a position marker. The model's origin goes
 * where the spacecraft is, so it should be near the model's centre: the arrows
 * start outside a sphere around it that `nativeSpan` sizes.
 */
export interface SatelliteModelSpec {
  /** URL of a glTF / GLB file. Another origin must send CORS headers. */
  url: string;
  /**
   * The model's largest extent in its own units (e.g. 1200 for a 1.2 m spacecraft
   * modelled in millimetres). Every view sizes the model from it, and before the
   * file has loaded.
   */
  nativeSpan: number;
  /**
   * The real spacecraft's largest extent in km, for the true proportions of the
   * local-orbital view centred on a satellite. Default 0.01 (10 m).
   */
  spanKm?: number | undefined;
  /**
   * Scene units (central-body radii) per model unit in the orbit view, where a
   * spacecraft is drawn enlarged. Default: whatever draws the model
   * {@link DEFAULT_MODEL_DISPLAY_SPAN} radii across. The attitude view sizes
   * every spacecraft alike and ignores this.
   */
  scale?: number | undefined;
  /**
   * Euler angles `[rx, ry, rz]` in radians (three.js XYZ order) from the model's
   * axes to the spacecraft body axes. Default: the axes coincide.
   */
  rotation?: [number, number, number] | undefined;
}

/**
 * The rendering configuration of a caller's model, with the defaults filled in.
 *
 * Throws on a size or a rotation nothing can be drawn with: standing in for it
 * would show the spacecraft at a size or an orientation nobody gave.
 */
export function resolveModelSpec(spec: SatelliteModelSpec): SatelliteModelConfig {
  const { url, nativeSpan, spanKm, scale, rotation = [0, 0, 0] } = spec;
  for (const [name, value] of Object.entries({ nativeSpan, spanKm, scale })) {
    if (value === undefined && name !== "nativeSpan") continue;
    if (!(Number.isFinite(value) && (value as number) > 0)) {
      throw new Error(`model "${url}": ${name} must be a positive number (got ${value})`);
    }
  }
  const drawnScale = scale ?? DEFAULT_MODEL_DISPLAY_SPAN / nativeSpan;
  // Usable sizes can still multiply to one that is not.
  const drawnSpan = drawnScale * nativeSpan;
  if (!(Number.isFinite(drawnSpan) && drawnSpan > 0)) {
    throw new Error(
      `model "${url}": a nativeSpan of ${nativeSpan} cannot be drawn at ${drawnScale}`,
    );
  }
  // By index, since `every` skips the holes of a sparse array.
  if (rotation.length !== 3 || ![0, 1, 2].every((i) => Number.isFinite(rotation[i]))) {
    throw new Error(`model "${url}": rotation must be three finite angles (got ${rotation})`);
  }
  return {
    modelUrl: url,
    scale: drawnScale,
    rotation,
    nativeSpanUnits: nativeSpan,
    ...(spanKm != null ? { physicalSpanKm: spanKm } : {}),
  };
}

/**
 * Model URLs that failed to load in this page. A satellite whose model is here is
 * looked up as having none, so every consumer — the visual, the scene's
 * amplification, the arrows' sizes — agrees that its marker is what is drawn.
 */
const failedModelUrls = new Set<string>();
let modelFailureCount = 0;
const modelFailureListeners = new Set<() => void>();

/**
 * Record that `modelUrl` could not be loaded. Reported once per URL: a model
 * given at run time (an asset on another host) can be unreachable, and every
 * remount would otherwise report it again.
 */
export function reportSatelliteModelFailure(modelUrl: string, error: unknown): void {
  if (failedModelUrls.has(modelUrl)) return;
  failedModelUrls.add(modelUrl);
  console.warn(`[SatelliteModel] could not load "${modelUrl}"; drawing the marker instead`, error);
  modelFailureCount++;
  for (const listener of modelFailureListeners) listener();
}

function subscribeModelFailures(listener: () => void): () => void {
  modelFailureListeners.add(listener);
  return () => {
    modelFailureListeners.delete(listener);
  };
}

/**
 * How many models have failed so far. A component that looks models up calls
 * this to render again when one fails, since the lookup's answer changes then.
 */
export function useSatelliteModelFailures(): number {
  return useSyncExternalStore(
    subscribeModelFailures,
    () => modelFailureCount,
    () => modelFailureCount,
  );
}

/** Name patterns that map to a registry key. */
const NAME_PATTERNS: ReadonlyArray<{ pattern: RegExp; key: string }> = [
  { pattern: /ISS/i, key: "iss" },
];

/**
 * Which model a satellite is drawn with: the one its caller supplied, else a
 * built-in one for its id or name. Null for none, which is also the answer for a
 * model that failed to load.
 */
export function getSatelliteModelConfig(
  satId: string,
  satName?: string | null,
  supplied?: SatelliteModelConfig | null,
): SatelliteModelConfig | null {
  const config = supplied ?? lookUpBuiltInModel(satId, satName);
  return config != null && !failedModelUrls.has(config.modelUrl) ? config : null;
}

function lookUpBuiltInModel(satId: string, satName?: string | null): SatelliteModelConfig | null {
  if (MODEL_REGISTRY[satId]) return MODEL_REGISTRY[satId];
  if (satName) {
    for (const { pattern, key } of NAME_PATTERNS) {
      if (pattern.test(satName)) return MODEL_REGISTRY[key] ?? null;
    }
  }
  return null;
}

/** Default physical span for satellites without a known size (10 m). */
const DEFAULT_PHYSICAL_SPAN_KM = 0.01;

/**
 * Compute the scene-unit scale for a satellite model at true 1:1 physical proportions.
 *
 * @param config - Model config (with optional physicalSpanKm / nativeSpanUnits)
 * @param centralBodyRadius - Central body radius in km
 * @returns Scale to apply to the model for true-size rendering, or null if
 *          nativeSpanUnits is unknown (fall back to exaggerated scale).
 */
export function computeTrueModelScale(
  config: SatelliteModelConfig,
  centralBodyRadius: number,
): number | null {
  const nativeSpan = config.nativeSpanUnits;
  if (nativeSpan == null || nativeSpan <= 0) return null;

  const physicalKm = config.physicalSpanKm ?? DEFAULT_PHYSICAL_SPAN_KM;
  // physicalKm / centralBodyRadius = desired span in scene units
  // Divide by nativeSpan to get per-unit scale
  return physicalKm / centralBodyRadius / nativeSpan;
}
