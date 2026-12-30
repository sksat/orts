/**
 * The forces and the panels of a recording, as `orts run` writes them to a CSV or
 * an `.rrd`: the force of each model in columns named `<model>.force_body_<axis>_N`,
 * the force on each panel in `<model>.panel.<i>.*` where the run was told to record
 * it, and the panels of every satellite as one JSON text in the metadata.
 */

import type { PanelGeometry } from "../protocol/generated/PanelGeometry.js";
import {
  type ForceKind,
  type PanelForce,
  type SurfaceForce,
  type SurfacePanel,
  sumByKind,
  surfaceFromWire,
} from "../surfaceForces.js";

type Vec3 = [number, number, number];

/** What each model computes, as `force_channel` in `cli/src/sim/core.rs` has it. */
const MODEL_FORCES = new Map<string, ForceKind>([
  ["drag", "drag"],
  ["panel_drag", "drag"],
  ["srp", "srp"],
  ["panel_srp", "srp"],
]);

/**
 * The forces drawn on a spacecraft, from the force of each of its models. Undefined
 * without any model: the recording then does not say, where an empty list says that
 * the spacecraft is simulated without them.
 */
export function recordedForces(
  models: readonly { model: string; force: Vec3; panels: readonly PanelForce[] }[],
): SurfaceForce[] | undefined {
  if (models.length === 0) return undefined;
  return sumByKind(
    models.flatMap(({ model, force, panels }) => {
      // The second model of one name is recorded as `<name>.2`.
      const kind = MODEL_FORCES.get(model.replace(/\.\d+$/, ""));
      return kind ? [{ kind, force, panels: panels.map((p) => ({ ...p, model })) }] : [];
    }),
  );
}

const isVec3 = (v: unknown): v is Vec3 =>
  Array.isArray(v) && v.length === 3 && v.every((c) => Number.isFinite(c));

const isPanel = (p: Partial<PanelGeometry> | null): p is PanelGeometry =>
  isVec3(p?.center_m) &&
  isVec3(p.normal) &&
  Number.isFinite(p.area_m2) &&
  (p.corners_m === undefined ||
    (Array.isArray(p.corners_m) && p.corners_m.length >= 3 && p.corners_m.every(isVec3)));

/**
 * The panels of each satellite, by its entity path. A satellite with a panel that
 * cannot be read has none: the ones after it would be counted wrong.
 */
export function recordedPanels(json: string | null | undefined): Map<string, SurfacePanel[]> {
  const panels = new Map<string, SurfacePanel[]>();
  if (json == null) return panels;
  let satellites: unknown;
  try {
    satellites = JSON.parse(json);
  } catch {
    console.warn("The panels of this recording cannot be read, so they are not drawn.");
    return panels;
  }
  for (const satellite of Array.isArray(satellites) ? satellites : []) {
    if (typeof satellite?.entity !== "string" || !Array.isArray(satellite.panels)) continue;
    if (satellite.panels.every(isPanel)) {
      panels.set(satellite.entity, surfaceFromWire(satellite.panels));
    }
  }
  return panels;
}
