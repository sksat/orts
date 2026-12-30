/**
 * The forces drawn on a spacecraft: how hard the air and the sunlight push it,
 * and on which panels.
 *
 * Everything is in the spacecraft's body axes, from its centre of mass: metres
 * for where, newtons for how hard.
 */

import type { OrbitPoint } from "./orbit.js";
import type { ModelLoad } from "./protocol/generated/ModelLoad.js";
import type { PanelGeometry } from "./protocol/generated/PanelGeometry.js";
import type { TrailBufferLike } from "./utils/TrailBuffer.js";

type Vec3 = [number, number, number];

/** A force the viewer draws, by the name the simulation reports it under. */
export type ForceKind = "drag" | "srp";

/** In the order the controls and the readout list them. */
export const FORCE_KINDS: readonly ForceKind[] = ["drag", "srp"];

export const FORCE_LABELS: Record<ForceKind, string> = { drag: "Drag", srp: "SRP" };

/**
 * Arrow colours. Drag has its chart's; SRP has not, since that is yellow and so is
 * the arrow to the Sun, which is on screen beside it.
 */
export const FORCE_COLORS: Record<ForceKind, number> = { drag: 0xff8800, srp: 0xc58bff };

/** The force on one panel. */
export interface PanelForce {
  /** Index into the spacecraft's panels. */
  panel: number;
  /**
   * Which of the simulation's models it is from, where several can push one panel:
   * the forces of one model are interpolated with each other.
   */
  model?: string | undefined;
  /** Where it acts [m]. */
  point: Vec3;
  /** [N] */
  force: Vec3;
}

/** One force on a spacecraft, and how it is spread over its panels. */
export interface SurfaceForce {
  kind: ForceKind;
  /** The whole of it [N]. */
  force: Vec3;
  /**
   * The panels it acts on. Empty where the simulation has no panels, and where the
   * source does not say how the force is spread ({@link panelForcesAreMissing}).
   */
  panels: readonly PanelForce[];
}

/** One flat panel of a spacecraft, as the simulation has it. */
export interface SurfacePanel {
  /** [m] */
  center: Vec3;
  /** Outward unit normal. */
  normal: Vec3;
  /** [m²] */
  area: number;
  /** Corners in order around the edge [m]; absent where only the area is known. */
  corners?: readonly Vec3[] | undefined;
}

/** Which forces to draw, and whether to draw the panels they act on. */
export interface SurfaceForceOptions {
  drag?: boolean | undefined;
  srp?: boolean | undefined;
  /**
   * Draw the simulation's panels. Default: when a force the spacecraft has is drawn
   * and it has no 3D model, in place of its marker.
   */
  panels?: boolean | undefined;
}

/**
 * Whether the panels of a spacecraft are drawn, with or without a 3D model and with
 * the forces its source reports.
 */
export function panelsAreDrawn(
  options: SurfaceForceOptions | undefined,
  hasModel: boolean,
  forces: readonly SurfaceForce[] | undefined,
): boolean {
  return options?.panels ?? (!hasModel && (forces ?? []).some(({ kind }) => options?.[kind]));
}

/**
 * Whether a force acts on the panels of a spacecraft without its source saying how
 * much of it on which: a recording has that only when the run was told to keep it.
 */
export function panelForcesAreMissing(
  hasPanels: boolean,
  forces: readonly SurfaceForce[],
): boolean {
  return (
    hasPanels && forces.some(({ force, panels }) => panels.length === 0 && magnitude(force) > 0)
  );
}

/**
 * One force of each kind from those the models of a spacecraft report: two models
 * can compute the same kind, and both push. How it is spread over the panels is only
 * known when it is for each of them.
 */
export function sumByKind(forces: readonly SurfaceForce[]): SurfaceForce[] {
  return FORCE_KINDS.flatMap((kind) => {
    const same = forces.filter((f) => f.kind === kind);
    if (same.length < 2) return same;
    return [
      {
        kind,
        force: same.reduce<Vec3>((sum, { force }) => add(sum, force), NO_FORCE),
        panels: panelForcesAreMissing(true, same) ? [] : same.flatMap(({ panels }) => panels),
      },
    ];
  });
}

/** The forces among the loads a simulation reports, zero ones included. */
export function forcesFromLoads(loads: readonly ModelLoad[] | undefined): SurfaceForce[] {
  // Two models can answer one name. Every sample lists all of them in one order, so
  // counting the repeats names each the same way at every time.
  const seen = new Map<string, number>();
  return sumByKind(
    (loads ?? []).flatMap((load) => {
      const nth = (seen.get(load.model) ?? 0) + 1;
      seen.set(load.model, nth);
      const model = nth === 1 ? load.model : `${load.model}.${nth}`;
      const kind = FORCE_KINDS.find((k) => k === load.force);
      if (kind == null) return [];
      const panels = (load.panels ?? []).map((p) => ({
        panel: p.panel,
        model,
        point: p.point_body_m,
        force: p.force_body_n,
      }));
      return [{ kind, force: load.force_body_n, panels }];
    }),
  );
}

/** The panels a server lists for a satellite. */
export function surfaceFromWire(panels: readonly PanelGeometry[] | undefined): SurfacePanel[] {
  return (panels ?? []).map((p) => ({
    center: p.center_m,
    normal: p.normal,
    area: p.area_m2,
    corners: p.corners_m,
  }));
}

const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];

const mix = (a: Vec3, b: Vec3, f: number): Vec3 => [
  a[0] + (b[0] - a[0]) * f,
  a[1] + (b[1] - a[1]) * f,
  a[2] + (b[2] - a[2]) * f,
];

const NO_FORCE: Vec3 = [0, 0, 0];

/** The force in `others` on the same panel as `p`, of the same model. */
const counterpart = (p: PanelForce, others: readonly PanelForce[]): PanelForce | undefined =>
  others.find((o) => o.panel === p.panel && o.model === p.model);

/** Turns a vector in the body axes of one time into those of another. */
export type Turn = (v: Vec3) => Vec3;

const NO_TURN: readonly [Turn, Turn] = [(v) => v, (v) => v];

/**
 * The forces between two samples, `frac` (0..1) of the way from `a` to `b`. A
 * panel with a force at one end only has it fade in or out where it acts.
 *
 * `turns` bring the forces of `a` and of `b` into the body axes in between. Mixed
 * without them, a force that keeps its direction in space while the spacecraft
 * turns, as radiation pressure does, would shrink between the samples: by 30%
 * halfway through a quarter turn.
 */
export function lerpForces(
  a: readonly SurfaceForce[] | undefined,
  b: readonly SurfaceForce[] | undefined,
  frac: number,
  turns: readonly [Turn, Turn] = NO_TURN,
): readonly SurfaceForce[] | undefined {
  if (frac <= 0 || a == null || b == null) return frac < 1 ? a : b;
  if (frac >= 1) return b;
  const [turnA, turnB] = turns;
  return a.map((from) => {
    const to = b.find((f) => f.kind === from.kind);
    if (to == null) return from;
    const force = mix(turnA(from.force), turnB(to.force), frac);
    // How it is spread is not known between two samples when one of them does not say.
    if (panelForcesAreMissing(true, [from, to])) return { kind: from.kind, force, panels: [] };
    const kept = from.panels.map((p) => {
      const q = counterpart(p, to.panels);
      return {
        ...p,
        point: q ? mix(p.point, q.point, frac) : p.point,
        force: mix(turnA(p.force), q ? turnB(q.force) : NO_FORCE, frac),
      };
    });
    const added = to.panels
      .filter((q) => !counterpart(q, from.panels))
      .map((q) => ({ ...q, force: mix(NO_FORCE, turnB(q.force), frac) }));
    return { kind: from.kind, force, panels: [...kept, ...added] };
  });
}

export const magnitude = (v: Vec3): number => Math.hypot(...v);

/**
 * The largest arrow a force is drawn with [N]: usually the whole force, but panels
 * facing opposite ways can be pushed harder than what is left of it.
 */
export const largestArrow = ({ force, panels }: SurfaceForce): number =>
  Math.max(magnitude(force), ...panels.map((p) => magnitude(p.force)));

/**
 * The force an arrow of full length stands for: `largest` rounded up to 1, 2 or
 * 5 times a power of ten. Null when there is no force to scale by.
 *
 * Rounded so that a stream whose forces are still growing changes the scale a few
 * times rather than at every sample, and so that the readout can state it.
 */
export function fullScaleForce(largest: number): number | null {
  if (!(Number.isFinite(largest) && largest > 0)) return null;
  const decade = 10 ** Math.floor(Math.log10(largest));
  // A hair of slack: 5e-6 / 1e-6 is 5.000000000000001.
  const step = [1, 2, 5, 10].find((s) => largest <= s * decade * (1 + 1e-9)) ?? 10;
  return step * decade;
}

/** Largest force of each kind, in newtons. */
export type LargestForces = Partial<Record<ForceKind, number | undefined>>;

const largest = new WeakMap<TrailBufferLike, LargestForces>();

/**
 * Take a sample's forces into account, as it goes into its trail buffer.
 *
 * On arrival rather than when drawing: a buffer drops its oldest samples, and in a
 * background tab many arrive between two renders.
 */
export function noteForces(buffer: TrailBufferLike, point: OrbitPoint): void {
  if (!point.forces) return;
  let noted = largest.get(buffer);
  if (!noted) {
    noted = {};
    largest.set(buffer, noted);
  }
  for (const force of point.forces) {
    const n = largestArrow(force);
    if (Number.isFinite(n) && n > (noted[force.kind] ?? 0)) noted[force.kind] = n;
  }
}

/**
 * The largest force of each kind among the samples a trail buffer was given.
 *
 * Those it has dropped since count too: an arrow's length then means the same
 * wherever the reader seeks to.
 */
export function largestForces(buffer: TrailBufferLike): LargestForces {
  return largest.get(buffer) ?? {};
}

/** Start over with this buffer: what it is about to hold is of another run. */
export function forgetLargestForces(buffer: TrailBufferLike): void {
  largest.delete(buffer);
}

/**
 * How far to move each of two arrows that start `radius` from the centre along the
 * unit vectors `a` and `b`, so that they start at least `gap` apart.
 *
 * Zero for two that already do. The others move apart sideways, by the same amount
 * each: neither its direction nor its length says anything else for it.
 */
export function partArrows(a: Vec3, b: Vec3, radius: number, gap: number): [Vec3, Vec3] {
  const between: Vec3 = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const apart = magnitude(between);
  const move = (gap - apart * radius) / 2;
  if (move <= 0) {
    return [
      [0, 0, 0],
      [0, 0, 0],
    ];
  }
  const [x, y, z] = apart > 1e-6 ? between : perpendicular(a);
  const n = move / Math.hypot(x, y, z);
  return [
    [x * n, y * n, z * n],
    [-x * n, -y * n, -z * n],
  ];
}

/** A vector at right angles to `v`, away from the axis `v` is closest to. */
function perpendicular([x, y, z]: Vec3): Vec3 {
  return Math.abs(x) < Math.abs(y) ? [0, z, -y] : [-z, 0, x];
}

const PREFIXES: readonly [number, string][] = [
  [1, "N"],
  [1e-3, "mN"],
  [1e-6, "µN"],
  [1e-9, "nN"],
  [1e-12, "pN"],
];

/** A force with a unit it reads well in: `12.3 µN`. */
export function formatForce(newtons: number, digits = 3): string {
  if (newtons === 0) return "0 N";
  if (!Number.isFinite(newtons)) return "—";
  // Of the rounded number, so that 999.96 µN is 1.00 mN.
  const rounded = Number(newtons.toPrecision(digits));
  const [unit, name] =
    PREFIXES.find(([u]) => rounded >= u * (1 - 1e-12)) ?? PREFIXES[PREFIXES.length - 1];
  const scaled = rounded / unit;
  if (scaled >= 1e4 || scaled < 0.01) return `${rounded.toExponential(digits - 1)} N`;
  // Not toPrecision, which writes 50 to one digit as 5e+1.
  const decimals = Math.max(0, digits - 1 - Math.floor(Math.log10(scaled)));
  return `${scaled.toFixed(decimals)} ${name}`;
}

/** Radius of the disc drawn for a panel whose outline is not known [m]. */
export const discRadius = (panel: SurfacePanel): number => Math.sqrt(panel.area / Math.PI);

/**
 * Edge of the cube around the centre of mass that holds every panel [m], or null
 * without a panel to measure.
 */
export function surfaceSpan(panels: readonly SurfacePanel[]): number | null {
  let reach = 0;
  for (const panel of panels) {
    const spare = panel.corners ? 0 : discRadius(panel);
    for (const corner of panel.corners ?? [panel.center]) {
      for (const c of corner) reach = Math.max(reach, Math.abs(c) + spare);
    }
  }
  return Number.isFinite(reach) && reach > 0 ? 2 * reach : null;
}

/**
 * The panels without the far side of each plate that is there twice: a two-sided
 * plate is two panels in one place, and drawing both makes them flicker.
 */
export function distinctPlates(panels: readonly SurfacePanel[]): SurfacePanel[] {
  const same = (a: Vec3, b: Vec3) => a.every((x, i) => x === b[i]);
  // The far side lists the corners the other way round.
  const sameOutline = ({ corners: a }: SurfacePanel, { corners: b }: SurfacePanel) =>
    a?.length === b?.length && (a ?? []).every((p) => b?.some((q) => same(p, q)));
  return panels.filter(
    (panel, i) =>
      !panels
        .slice(0, i)
        .some(
          (other) =>
            other.area === panel.area &&
            same(other.center, panel.center) &&
            sameOutline(other, panel) &&
            other.normal.every((x, axis) => x === -panel.normal[axis]),
        ),
  );
}
