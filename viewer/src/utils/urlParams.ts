import type { TimeRange } from "@sksat/uneri";
import { type CentralBodyChoice, DEFAULT_BODIES, DEFAULT_CENTRAL_BODY } from "../bodies.js";
import type { CameraFrom } from "../cameraFrom.js";
import type { ModelJointClip } from "../joints.js";
import type { ModelClipSchedule } from "../modelClips.js";
import { encodeCenterKey, type FrameCenter, type ReferenceFrame } from "../referenceFrame.js";
import {
  type BuiltInModelSpec,
  isBuiltInModelName,
  resolveModelChoice,
  type SatelliteModelSpec,
} from "../satelliteModels.js";

/**
 * Read the `timeRange` query parameter from the current URL.
 * Returns the numeric value in seconds, or `null` if absent/invalid.
 */
export function readTimeRangeParam(): TimeRange {
  const params = new URLSearchParams(window.location.search);
  const raw = params.get("timeRange");
  if (raw == null || raw === "" || raw === "all") return null;
  const n = Number(raw);
  if (!Number.isFinite(n) || n <= 0) return null;
  return n;
}

/** Read the `view` query parameter. Anything unrecognised means the orbit view. */
export function readViewParam(): "orbit" | "attitude" {
  const raw = new URLSearchParams(window.location.search).get("view");
  return raw === "attitude" ? "attitude" : "orbit";
}

/**
 * Write the `view` value into the URL query string, so a link or a reload keeps
 * the presentation. Uses `history.replaceState`, like the other view params, so
 * no browser history entry is created.
 */
export function writeViewParam(view: "orbit" | "attitude"): void {
  const params = new URLSearchParams(window.location.search);
  if (view === "orbit") params.delete("view");
  else params.set("view", view);
  const qs = params.toString();
  history.replaceState(
    null,
    "",
    qs ? `${window.location.pathname}?${qs}` : window.location.pathname,
  );
}

/**
 * Read the `body` query parameter: the central body shown until a source says
 * which one it has. A name the viewer has no body of means the Earth, with a
 * warning.
 */
export function readBodyParam(): CentralBodyChoice {
  const raw = new URLSearchParams(window.location.search).get("body");
  if (raw == null || raw === "") return DEFAULT_CENTRAL_BODY;
  const id = raw.toLowerCase();
  if (!Object.keys(DEFAULT_BODIES).includes(id)) {
    const known = Object.keys(DEFAULT_BODIES).join(", ");
    console.warn(`[body] unknown central body "${raw}" (expected one of: ${known})`);
    return DEFAULT_CENTRAL_BODY;
  }
  return { id, radiusKm: DEFAULT_BODIES[id].radiusKm };
}

/**
 * Write the central body into the URL query string, so a link or a reload keeps
 * it. The Earth is the default and is written as no parameter.
 */
export function writeBodyParam(id: string): void {
  const params = new URLSearchParams(window.location.search);
  if (id === DEFAULT_CENTRAL_BODY.id) params.delete("body");
  else params.set("body", id);
  const qs = params.toString();
  history.replaceState(
    null,
    "",
    qs ? `${window.location.pathname}?${qs}` : window.location.pathname,
  );
}

/**
 * Read the `center` query parameter: the orbit view's centre.
 *
 * Accepts the two centres the Center selector offers, `central_body` and
 * `satellite:<id>`. Anything else, including an empty id, means the central
 * body. Whether the satellite exists is not known here: satellites arrive from
 * the source after load, so the caller applies the centre once it appears.
 */
export function readCenterParam(): FrameCenter {
  const raw = new URLSearchParams(window.location.search).get("center");
  const prefix = "satellite:";
  if (raw?.startsWith(prefix) && raw.length > prefix.length) {
    return { type: "satellite", id: raw.slice(prefix.length) };
  }
  return { type: "central_body" };
}

/**
 * Write the orbit view's centre into the URL query string, so a link or a reload
 * keeps it. The central body is the default and is written as no parameter.
 * Uses `history.replaceState`, like the other view params.
 */
export function writeCenterParam(center: FrameCenter): void {
  const params = new URLSearchParams(window.location.search);
  if (center.type === "central_body") params.delete("center");
  else params.set("center", encodeCenterKey(center));
  const qs = params.toString();
  history.replaceState(
    null,
    "",
    qs ? `${window.location.pathname}?${qs}` : window.location.pathname,
  );
}

/**
 * Read the satellite-centred frame the URL asks for: the `center` satellite, in
 * the orientation `frame` names.
 *
 * - `frame=lvlh` (the default) — the orbit frame, as choosing the satellite in
 *   the Center selector gives
 * - `frame=eci` — the central body's inertial axes (the toggle's ECI, or
 *   Inertial around another body), in which the Sun stays put over hours
 *
 * Returns null when `center` names no satellite. Any other `frame` value, or a
 * `frame` without a satellite centre, is ignored with a warning: the central
 * body's own orientations are not offered here.
 */
export function readSatelliteFrameParam(): ReferenceFrame | null {
  const raw = new URLSearchParams(window.location.search).get("frame");
  const center = readCenterParam();
  if (center.type !== "satellite") {
    if (raw != null) {
      console.warn(
        "[frame] ignoring `frame`: it applies to a satellite centre (center=satellite:<id>)",
      );
    }
    return null;
  }
  if (raw == null || raw === "lvlh") return { center, orientation: "local_orbital" };
  if (raw === "eci") return { center, orientation: "inertial" };
  console.warn(`[frame] ignoring frame=${raw}: expected eci or lvlh`);
  return { center, orientation: "local_orbital" };
}

/**
 * Write the satellite-centred frame's orientation into the URL: `frame=eci` for
 * a satellite centre in inertial axes, and no parameter for the orbit frame (the
 * default) or a central-body centre. Uses `history.replaceState`, like the other
 * view params.
 */
export function writeFrameParam(frame: ReferenceFrame): void {
  const params = new URLSearchParams(window.location.search);
  if (frame.center.type === "satellite" && frame.orientation === "inertial") {
    params.set("frame", "eci");
  } else {
    params.delete("frame");
  }
  const qs = params.toString();
  history.replaceState(
    null,
    "",
    qs ? `${window.location.pathname}?${qs}` : window.location.pathname,
  );
}

/**
 * Read the `cameraFrom` query parameter: where the orbit camera starts.
 *
 * - `cameraFrom=sun` — from the scene centre toward the Sun
 * - `cameraFrom=sun:<elev>,<az>` — the same, raised by `<elev>` degrees toward
 *   the display frame's +Z and turned by `<az>` degrees about it
 * - `cameraFrom=dir:<x>,<y>,<z>` — along that direction in the display frame
 *   (in the orbit frame +X in-track, +Y cross-track, +Z radial), of any
 *   non-zero length
 *
 * Returns null when absent. A value that cannot be used also returns null, with
 * a warning, and the camera starts where it would have.
 */
export function readCameraFromParam(): CameraFrom | null {
  const raw = new URLSearchParams(window.location.search).get("cameraFrom");
  if (raw == null) return null;
  if (raw === "sun") return { direction: "sun" };
  const numbers = (prefix: string): number[] | null => {
    if (!raw.startsWith(prefix)) return null;
    const parts = raw
      .slice(prefix.length)
      .split(",")
      .map((p) => (p.trim() === "" ? Number.NaN : Number(p)));
    return parts.every(Number.isFinite) ? parts : null;
  };
  const sun = numbers("sun:");
  if (sun?.length === 2 && Math.abs(sun[0]) <= 90) {
    return { direction: "sun", elevationDeg: sun[0], azimuthDeg: sun[1] };
  }
  const dir = numbers("dir:");
  if (dir?.length === 3 && Math.hypot(dir[0], dir[1], dir[2]) > 0) {
    return { direction: [dir[0], dir[1], dir[2]] };
  }
  console.warn(
    `[cameraFrom] ignoring cameraFrom=${raw}: expected sun, sun:<elev>,<az> (degrees, |elev| <= 90) or dir:<x>,<y>,<z> (not all zero)`,
  );
  return null;
}

/**
 * Write the `timeRange` value into the URL query string.
 * Uses `history.replaceState` so no browser history entry is created.
 * When `timeRange` is `null`, the parameter is removed.
 */
export function writeTimeRangeParam(timeRange: TimeRange): void {
  const params = new URLSearchParams(window.location.search);
  if (timeRange == null) {
    params.delete("timeRange");
  } else {
    params.set("timeRange", String(timeRange));
  }
  const qs = params.toString();
  const url = qs ? `${window.location.pathname}?${qs}` : window.location.pathname;
  history.replaceState(null, "", url);
}

/** A positive finite number, or null for anything else. */
function positiveNumber(raw: string): number | null {
  if (raw.trim() === "") return null;
  const n = Number(raw);
  return Number.isFinite(n) && n > 0 ? n : null;
}

/** The model given in the URL, and the satellite it is for. */
export interface SatModelParam {
  /** The satellite it draws; null draws it for every satellite. */
  satId: string | null;
  model: SatelliteModelSpec | BuiltInModelSpec;
  /** When the model's animation clips play. */
  clips: ModelClipSchedule[];
  /** The clips that show a joint of the simulation. */
  jointClips: ModelJointClip[];
}

/** The URL's model when it is for this satellite, else null. */
export function satModelFor(param: SatModelParam | null, satId: string): SatModelParam | null {
  return param != null && (param.satId == null || param.satId === satId) ? param : null;
}

/**
 * Read the satellite model given in the URL, for one satellite or all:
 *
 * - `satModel=<name>` — a built-in model, e.g. `hubble`
 * - `satModel=<url>` — glTF / GLB to load; another origin works if it sends CORS
 *   headers. A file with a built-in model's name is `./<name>`
 * - `satModelFor=<satId>` — the satellite it draws (default: every satellite)
 * - `satModelNativeSpan=<n>` — required with a URL: the model's largest extent in its own
 *   units (e.g. millimetres), which every view sizes the model from
 * - `satModelSpanKm=<km>` — the real spacecraft's largest extent, for the true
 *   proportions of a satellite-centred view (default 10 m, or the built-in
 *   model's own)
 * - `satModelScale=<s>` — scene units (central-body radii) per model unit for
 *   the enlarged display (default: drawn about 0.034 radii across)
 * - `satModelRotation=rx,ry,rz` — degrees, XYZ Euler order, from the model's
 *   axes to the body axes (default 0,0,0)
 * - `satModelClip=<clip>,<startSec>,<durationSec>` — play an animation clip of the
 *   model (e.g. a paddle deploying) from `startSec` after the simulation epoch,
 *   over `durationSec`. Repeated for several clips
 * - `satModelJoint=<clip>,<joint>,<fromDeg>,<toDeg>` — turn the clip with a joint of
 *   the simulation, which is at `fromDeg` at the clip's first frame and at `toDeg` at
 *   its last. Repeated for several joints
 *
 * Returns null when `satModel` is absent. A value that cannot be used — a
 * malformed number or rotation, or no native span — also returns null, with a
 * warning: the satellite then keeps the
 * visual it would have had, rather than a model drawn at a size or orientation
 * nobody asked for.
 */
export function readSatModelParam(): SatModelParam | null {
  const params = new URLSearchParams(window.location.search);
  const url = params.get("satModel");
  if (url == null || url === "") return null;
  const reject = (why: string): null => {
    console.warn(`[satModel] ignoring the model URL parameters: ${why}`);
    return null;
  };

  const optional = (name: string): number | null | "invalid" => {
    const raw = params.get(name);
    if (raw == null) return null;
    return positiveNumber(raw) ?? "invalid";
  };
  const nativeSpan = optional("satModelNativeSpan");
  if (nativeSpan === "invalid") return reject("satModelNativeSpan must be a positive number");
  const spanKm = optional("satModelSpanKm");
  if (spanKm === "invalid") return reject("satModelSpanKm must be a positive number");
  const scale = optional("satModelScale");
  if (scale === "invalid") return reject("satModelScale must be a positive number");
  const builtIn = isBuiltInModelName(url) ? url : null;
  if (builtIn != null && nativeSpan != null) {
    return reject(`satModelNativeSpan goes with a model URL, and "${builtIn}" is built in`);
  }
  // Required rather than measured from the loaded model: the scene's
  // amplification and the attitude view's scale are needed before it loads.
  if (builtIn == null && nativeSpan == null) {
    return reject("satModelNativeSpan is required to size the model");
  }

  let rotation: [number, number, number] = [0, 0, 0];
  const rawRotation = params.get("satModelRotation");
  if (rawRotation != null) {
    const parts = rawRotation.split(",").map((p) => (p.trim() === "" ? Number.NaN : Number(p)));
    if (parts.length !== 3 || !parts.every(Number.isFinite)) {
      return reject("satModelRotation must be three numbers in degrees, rx,ry,rz");
    }
    const rad = parts.map((d) => d * (Math.PI / 180));
    rotation = [rad[0], rad[1], rad[2]];
  }

  const clips: ModelClipSchedule[] = [];
  for (const raw of params.getAll("satModelClip")) {
    // The numbers are the last two fields, since a clip's name can have commas.
    const [, clip, start, duration] = /^(.+),([^,]+),([^,]+)$/.exec(raw) ?? [];
    const startSec = start == null || start.trim() === "" ? Number.NaN : Number(start);
    const durationSec = positiveNumber(duration ?? "");
    if (clip == null || !Number.isFinite(startSec) || durationSec == null) {
      return reject(
        "satModelClip must be <clip>,<startSec>,<durationSec>, with a positive duration",
      );
    }
    if (clips.some((c) => c.clip === clip)) {
      return reject(`satModelClip gives the clip "${clip}" twice`);
    }
    clips.push({ clip, startSec, durationSec });
  }

  const jointClips: ModelJointClip[] = [];
  for (const raw of params.getAll("satModelJoint")) {
    const [, clip, joint, from, to] = /^(.+),([^,]+),([^,]+),([^,]+)$/.exec(raw) ?? [];
    const [fromRad, toRad] = [from, to].map((deg) =>
      deg == null || deg.trim() === "" ? Number.NaN : Number(deg) * (Math.PI / 180),
    );
    if (clip == null || !Number.isFinite(toRad - fromRad) || fromRad === toRad) {
      return reject("satModelJoint must be <clip>,<joint>,<fromDeg>,<toDeg>, with two angles");
    }
    if (jointClips.some((c) => c.clip === clip)) {
      return reject(`satModelJoint gives the clip "${clip}" twice`);
    }
    jointClips.push({ clip, joint, fromRad, toRad });
  }

  const model: SatelliteModelSpec | BuiltInModelSpec = {
    ...(builtIn != null ? { builtIn } : { url, nativeSpan: nativeSpan as number }),
    rotation,
    ...(spanKm != null ? { spanKm } : {}),
    ...(scale != null ? { scale } : {}),
  };
  try {
    resolveModelChoice(model);
  } catch (error) {
    return reject((error as Error).message);
  }

  const satId = params.get("satModelFor");
  return { satId: satId == null || satId === "" ? null : satId, model, clips, jointClips };
}
