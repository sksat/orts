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
 * The ISS entry's drawn size, in central-body radii. A model given without its
 * own exaggerated scale is drawn this large, so it reads like the registry's.
 */
export const DEFAULT_MODEL_DISPLAY_SPAN = 0.0003 * 111.99;

/**
 * A model supplied at run time (the viewer app takes one from its URL), which
 * keeps an asset that cannot live in this repository out of the registry.
 */
export interface SatelliteModelOverride {
  /** The satellite it draws; null draws it for every satellite. */
  satId: string | null;
  config: SatelliteModelConfig;
}

let modelOverride: SatelliteModelOverride | null = null;

/**
 * Install (or, with null, remove) the run-time model. It takes precedence over
 * the registry and the name patterns for the satellites it names. Set it before
 * the first render: the scene reads it while rendering and does not subscribe.
 */
export function setSatelliteModelOverride(override: SatelliteModelOverride | null): void {
  modelOverride = override;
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
 * Look up model config for a satellite.
 * Checks the run-time override first, then the id, then name patterns. Returns
 * null for sphere fallback, which is also the answer for a model that failed to
 * load.
 */
export function getSatelliteModelConfig(
  satId: string,
  satName?: string | null,
): SatelliteModelConfig | null {
  const config = lookUpModelConfig(satId, satName);
  return config != null && !failedModelUrls.has(config.modelUrl) ? config : null;
}

function lookUpModelConfig(satId: string, satName?: string | null): SatelliteModelConfig | null {
  if (modelOverride != null && (modelOverride.satId == null || modelOverride.satId === satId)) {
    return modelOverride.config;
  }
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
