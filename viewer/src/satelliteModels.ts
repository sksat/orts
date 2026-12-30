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
  /** Where the model comes from, to show while it is drawn. */
  credit?: ModelCredit;
}

/** Who made a model that is being drawn. */
export interface ModelCredit {
  /** The model's name, e.g. `"ISS"`. */
  name: string;
  /** Whom to credit, e.g. `"NASA VTAD"`. */
  credit: string;
  /** The page that distributes the model. */
  url: string;
}

/**
 * How large an enlarged spacecraft is drawn, in central-body radii, when its model
 * comes without its own scale.
 */
export const DEFAULT_MODEL_DISPLAY_SPAN = 0.0336;

interface BuiltInModel {
  /** Shown in the model selector and in the credit. */
  label: string;
  url: string;
  /** Largest extent of the glTF scene's bounding box, in its own units. */
  nativeSpan: number;
  /**
   * The real spacecraft's extent along the same axis, in km. Where no published
   * size is of the parts the model shows, this is the model's own: a file whose
   * other parts have their published sizes in metres is in metres.
   */
  spanKm: number;
  credit: string;
  /** The page that distributes the model. */
  page: string;
  /** Satellite names that select this model on their own, in upper case (see {@link automaticModelName}). */
  names: readonly string[];
}

const VTAD = "https://assets.science.nasa.gov/content/dam/science/psd/solar/2023/09";
const CDS = "https://assets.science.nasa.gov/content/dam/science/cds/3d/resources/model";
const PAGES = "https://science.nasa.gov";

const BUILT_IN_MODELS = {
  iss: {
    label: "ISS",
    url: `${VTAD}/i/ISS_stationary.glb`,
    nativeSpan: 111.99,
    spanKm: 0.109,
    credit: "NASA VTAD",
    page: `${PAGES}/resource/international-space-station-3d-model/`,
    names: ["ISS"],
  },
  hubble: {
    label: "Hubble",
    url: `${VTAD}/h/Hubble.glb`,
    nativeSpan: 16.727,
    spanKm: 0.0167, // the model, in metres: its 13.2 m tube with the aperture door open
    credit: "NASA VTAD",
    page: `${PAGES}/resource/hubble-space-telescope-3d-model/`,
    names: ["HST", "HUBBLE", "HUBBLE SPACE TELESCOPE"],
  },
  aqua: {
    label: "Aqua",
    url: `${CDS}/aqua-(b)/Aqua%20(B).glb`,
    nativeSpan: 17.778,
    spanKm: 0.0167, // bus and solar array, deployed
    credit: "NASA/Brian E. Kumanchik, NASA/Christian A. Lopez",
    page: `${PAGES}/3d-resources/aqua-b/`,
    names: ["AQUA"],
  },
  gpm: {
    label: "GPM",
    url: `${CDS}/global-precipitation-measurement/Global%20Precipitation%20Measurement.glb`,
    nativeSpan: 431.896,
    spanKm: 0.013, // across the solar arrays
    credit: "NASA/Christopher R. Meaney",
    page: `${PAGES}/3d-resources/global-precipitation-measurement/`,
    names: ["GPM-CORE", "GPM CORE", "GPM"],
  },
  "icesat-2": {
    label: "ICESat-2",
    url: `${CDS}/ice,-clouds,-and-land-elevation-satellite-2-(icesat-2)-(b)/Ice,%20Clouds,%20and%20Land%20Elevation%20Satellite-2%20(ICESat-2)%20(B).glb`,
    nativeSpan: 7.342,
    spanKm: 0.01, // bus and solar array, deployed
    credit: "NASA/Brian E. Kumanchik",
    page: `${PAGES}/3d-resources/ice-clouds-and-land-elevation-satellite-2-icesat-2-b/`,
    names: ["ICESAT-2", "ICESAT 2"],
  },
  chandra: {
    label: "Chandra",
    url: `${CDS}/chandra-x-ray-observatory/Chandra%20X-ray%20Observatory.glb`,
    nativeSpan: 19.507,
    spanKm: 0.0195, // across the solar arrays
    credit: "NASA/Brian E. Kumanchik",
    page: `${PAGES}/3d-resources/chandra-x-ray-observatory/`,
    names: ["CXO", "CHANDRA", "CHANDRA X-RAY OBSERVATORY"],
  },
  jwst: {
    label: "James Webb",
    url: `${CDS}/james-webb-space-telescope-(b)/James%20Webb%20Space%20Telescope%20(B).glb`,
    nativeSpan: 20.996,
    spanKm: 0.0212, // length of the sunshield
    credit: "NASA/Christopher R. Meaney",
    page: `${PAGES}/3d-resources/james-webb-space-telescope-b/`,
    names: ["JWST", "JAMES WEBB SPACE TELESCOPE"],
  },
  dawn: {
    label: "Dawn",
    url: `${CDS}/dawn/Dawn.glb`,
    nativeSpan: 19.698,
    spanKm: 0.0197, // across the solar arrays
    credit: "NASA/Brian E. Kumanchik",
    page: `${PAGES}/3d-resources/dawn/`,
    names: ["DAWN"],
  },
  juno: {
    label: "Juno",
    url: `${VTAD}/j/Juno.glb`,
    nativeSpan: 18.543,
    spanKm: 0.0185, // the model, in metres: a box around three arrays more than 20 m in diameter
    credit: "NASA VTAD",
    page: `${PAGES}/resource/juno-3d-model/`,
    names: ["JUNO"],
  },
  "new-horizons": {
    label: "New Horizons",
    url: `${VTAD}/n/New_Horizons.glb`,
    nativeSpan: 2.976,
    spanKm: 0.003, // the model, in metres: its body with the power source
    credit: "NASA VTAD",
    page: `${PAGES}/resource/new-horizons-3d-model/`,
    names: ["NEW HORIZONS"],
  },
  "osiris-rex": {
    label: "OSIRIS-REx",
    url: `${VTAD}/o/Osiris_Rex.glb`,
    nativeSpan: 10.575,
    spanKm: 0.0062, // across the solar arrays
    credit: "NASA VTAD",
    page: `${PAGES}/resource/osiris-rex-3d-model/`,
    names: ["OSIRIS-REX", "OSIRIS-APEX"],
  },
  "europa-clipper": {
    label: "Europa Clipper",
    url: `${VTAD}/c/clipper_spacecraft.glb`,
    nativeSpan: 30.5,
    spanKm: 0.0305, // across the solar arrays
    credit: "NASA VTAD",
    page: `${PAGES}/resource/europa-clipper-3d-model/`,
    names: ["EUROPA CLIPPER"],
  },
  mro: {
    label: "MRO",
    url: `${CDS}/mars-reconnaissance-orbiter-(mro)-(c)/Mars%20Reconnaissance%20Orbiter%20(MRO)%20(C).glb`,
    nativeSpan: 13.18,
    spanKm: 0.0136, // across the solar arrays
    credit: "NASA/Brian E. Kumanchik, NASA/Christian A. Lopez",
    page: `${PAGES}/3d-resources/mars-reconnaissance-orbiter-mro-c/`,
    names: ["MRO", "MARS RECONNAISSANCE ORBITER"],
  },
  maven: {
    label: "MAVEN",
    url: `${CDS}/mars-atmosphere-and-volatile-evolution-(maven)-(b)/Mars%20Atmosphere%20and%20Volatile%20EvolutioN%20(MAVEN)%20(B).glb`,
    nativeSpan: 13.126,
    spanKm: 0.0131, // the model, in metres: its antennas reach past the 11.4 m of the arrays
    credit: "NASA/Brian E. Kumanchik",
    page: `${PAGES}/3d-resources/mars-atmosphere-and-volatile-evolution-maven-b/`,
    names: ["MAVEN"],
  },
} as const satisfies Record<string, BuiltInModel>;

/** A model the viewer knows where to load, by name. */
export type BuiltInModelName = keyof typeof BUILT_IN_MODELS;

/** The built-in models' names, and what to call each in a list. */
export const BUILT_IN_MODEL_LABELS = Object.fromEntries(
  Object.entries(BUILT_IN_MODELS).map(([name, { label }]) => [name, label]),
) as Record<BuiltInModelName, string>;

export function isBuiltInModelName(name: string): name is BuiltInModelName {
  // Own keys only: `in` would also find `constructor`.
  return Object.keys(BUILT_IN_MODELS).includes(name);
}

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
 * A built-in model with some of its values replaced. The built-in models' axes
 * have not been matched to the spacecraft's body axes; `rotation` does that.
 */
export interface BuiltInModelSpec {
  builtIn: BuiltInModelName;
  /** As {@link SatelliteModelSpec.spanKm}. Default: the real spacecraft's. */
  spanKm?: number | undefined;
  /** As {@link SatelliteModelSpec.scale}. */
  scale?: number | undefined;
  /** As {@link SatelliteModelSpec.rotation}. */
  rotation?: [number, number, number] | undefined;
}

/**
 * What to draw a spacecraft with: your own glTF, a built-in model by name, or
 * `"marker"` for the marker even where a built-in model fits the name.
 */
export type SatelliteModelChoice =
  | SatelliteModelSpec
  | BuiltInModelSpec
  | BuiltInModelName
  | "marker";

/** A {@link SatelliteModelChoice} the renderer can draw. */
export type ResolvedModelChoice = SatelliteModelConfig | "marker";

/** Throws on a name that is not built in, and on what {@link resolveModelSpec} throws on. */
export function resolveModelChoice(choice: SatelliteModelChoice): ResolvedModelChoice {
  if (choice === "marker") return choice;
  if (typeof choice === "object" && "url" in choice) return resolveModelSpec(choice);
  const { builtIn, spanKm, scale, rotation } =
    typeof choice === "string" ? ({ builtIn: choice } as BuiltInModelSpec) : choice;
  if (!isBuiltInModelName(builtIn)) {
    throw new Error(
      `no built-in model "${builtIn}" (there are: ${Object.keys(BUILT_IN_MODELS).join(", ")})`,
    );
  }
  const model = BUILT_IN_MODELS[builtIn];
  return {
    ...resolveModelSpec({
      url: model.url,
      nativeSpan: model.nativeSpan,
      spanKm: spanKm ?? model.spanKm,
      scale,
      rotation,
    }),
    credit: { name: model.label, credit: model.credit, url: model.page },
  };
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

/**
 * Which model a satellite is drawn with: the one its caller chose, else a
 * built-in one for its id or name. Null for the marker, which is also the answer
 * for a model that failed to load.
 */
export function getSatelliteModelConfig(
  satId: string,
  satName?: string | null,
  chosen?: ResolvedModelChoice | null,
): SatelliteModelConfig | null {
  if (chosen === "marker") return null;
  const config = chosen ?? automaticModelConfig(satId, satName);
  return config != null && !failedModelUrls.has(config.modelUrl) ? config : null;
}

/** Resolved once, so that a satellite keeps the same object from render to render. */
const builtInConfigs = new Map<string, SatelliteModelConfig>();

function automaticModelConfig(
  satId: string,
  satName: string | null | undefined,
): SatelliteModelConfig | null {
  const name = automaticModelName(satId, satName);
  if (name == null) return null;
  let config = builtInConfigs.get(name);
  if (config == null) {
    config = resolveModelChoice(name) as SatelliteModelConfig;
    builtInConfigs.set(name, config);
  }
  return config;
}

/**
 * The built-in model for a satellite whose id is the model's name, or whose own
 * name is one the model is registered under. The whole name has to match, less a
 * final parenthesis as in `ISS (ZARYA)`: a part of it would also find
 * `ISS DEB` and `MISSION`.
 */
export function automaticModelName(
  satId: string,
  satName?: string | null,
): BuiltInModelName | null {
  if (isBuiltInModelName(satId)) return satId;
  const name = satName
    ?.replace(/\s*\([^()]*\)\s*$/, "")
    .trim()
    .toUpperCase();
  if (!name) return null;
  for (const [key, { names }] of Object.entries(BUILT_IN_MODELS)) {
    if ((names as readonly string[]).includes(name)) return key as BuiltInModelName;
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
