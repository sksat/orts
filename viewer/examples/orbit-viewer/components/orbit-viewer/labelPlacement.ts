import type * as THREE from "three";
import type { Vec3 } from "./displayFrame.js";

/**
 * An arrow and its name, in camera axes: +X right, +Y up, and the camera looking
 * along -Z.
 */
export interface ArrowLabel {
  /** Centre of the name when it is by its arrow. */
  name: Vec3;
  /** Size of the name, which faces the camera. */
  width: number;
  height: number;
  /** The end of the arrow. */
  arrowTip: Vec3;
}

/** The sphere around the spacecraft as it is drawn, in camera axes. */
export interface LabelledBody {
  center: Vec3;
  radius: number;
}

/** What the camera shows, measured one unit ahead of it if it has perspective. */
export interface ViewExtent {
  orthographic: boolean;
  left: number;
  right: number;
  bottom: number;
  top: number;
}

/** Where a name is drawn, in camera axes. */
export interface PlacedLabel {
  at: Vec3;
  /**
   * Where a line from the arrow's tip to a name that was moved meets the edge of
   * the name. Null when the name is by its arrow.
   */
  leaderEnd: Vec3 | null;
}

/** A name's rectangle on the screen, in the units of {@link ViewExtent}. */
interface Rect {
  x: number;
  y: number;
  halfWidth: number;
  halfHeight: number;
}

const UP = Math.PI / 2;

/** Turns from the side an arrow leans to, nearest first. */
const TURNS = [0, 1, -1, 2, -2, 3, -3, 4].map((eighth) => (eighth * Math.PI) / 4);

/** Straight up, down, right and left: where a name fits if it fits at all. */
const STRAIGHT = [UP, -UP, 0, Math.PI];

/**
 * Where to draw the names of the arrows at one spacecraft so that none covers it.
 *
 * A name belongs at its arrow's tip, but the names are drawn over everything: with
 * the arrow pointing away from the reader, the name would sit on the middle of a
 * spacecraft that hides its arrow. There it is moved across the screen, to the side
 * the arrow leans to, until it is just clear of the spacecraft. It stays at the
 * same depth, so its size on the screen does not change.
 *
 * Where that side has no room on the screen, or another name is there, the nearest
 * one that is free is taken, and then a corner of the view. With none free the name
 * stays at the tip: over the spacecraft it can be read, over another name it cannot.
 */
export function placeArrowLabels(
  labels: readonly ArrowLabel[],
  body: LabelledBody,
  view: ViewExtent,
): PlacedLabel[] {
  const placed = labels.map((label): PlacedLabel => ({ at: label.name, leaderEnd: null }));
  // Not wholly ahead of the camera, the spacecraft has no outline to clear.
  if (!(-body.center[2] > body.radius)) return placed;

  const [cx, cy] = project(body.center, view);
  const rects = labels.map((label) => rectOf(label, view));
  const covering = rects.map((rect) => {
    if (rect == null) return false;
    return !isClear(rect, body, cx, cy, view);
  });
  // The names that stay are in the way of the ones that move.
  const taken = rects.filter((rect, i): rect is Rect => rect != null && !covering[i]);

  for (const [i, rect] of rects.entries()) {
    if (rect == null || !covering[i]) continue;
    const lean = leanOf(rect, cx, cy);
    const inView = [...TURNS.map((turn) => lean + turn), ...STRAIGHT]
      .map((angle): Rect => {
        const [ux, uy] = unit(angle);
        const reach = clearReach(rect, body, ux, uy, view) - (ux * cx + uy * cy);
        return { ...rect, x: cx + ux * reach, y: cy + uy * reach };
      })
      .concat(cornersOf(rect, view).filter((corner) => isClear(corner, body, cx, cy, view)))
      .filter((candidate) => isInView(candidate, view));
    const to = inView.find((candidate) => !taken.some((r) => overlap(r, candidate)));
    taken.push(to ?? rect);
    if (to != null) placed[i] = moved(labels[i], to, view);
  }
  return placed;
}

/** What a camera shows, from the projection it is drawn with. */
export function viewExtentOf(camera: THREE.Camera): ViewExtent {
  const p = camera.projectionMatrix.elements;
  const orthographic = (camera as THREE.OrthographicCamera).isOrthographicCamera === true;
  // Where the edges are when they are not the same distance from the axis.
  const [shiftX, shiftY] = orthographic ? [-p[12], -p[13]] : [p[8], p[9]];
  return {
    orthographic,
    left: (shiftX - 1) / p[0],
    right: (shiftX + 1) / p[0],
    bottom: (shiftY - 1) / p[5],
    top: (shiftY + 1) / p[5],
  };
}

function unit(angle: number): [number, number] {
  return [Math.cos(angle), Math.sin(angle)];
}

/** The side of the spacecraft a name is on; up for one in line with its centre. */
function leanOf({ x, y }: Rect, cx: number, cy: number): number {
  return Math.hypot(x - cx, y - cy) > 1e-9 ? Math.atan2(y - cy, x - cx) : UP;
}

/** A name's rectangle at its arrow's tip, or null behind the camera. */
function rectOf({ name, width, height }: ArrowLabel, view: ViewExtent): Rect | null {
  if (!(-name[2] > 0)) return null;
  const [x, y] = project(name, view);
  const shrink = view.orthographic ? 1 : 1 / -name[2];
  return { x, y, halfWidth: (width * shrink) / 2, halfHeight: (height * shrink) / 2 };
}

/**
 * How far along (ux, uy) the centre of a name has to be for a line across that
 * direction to part it from the spacecraft's outline.
 */
function clearReach(rect: Rect, body: LabelledBody, ux: number, uy: number, view: ViewExtent) {
  return (
    outlineReach(body, ux, uy, view) +
    Math.abs(ux) * rect.halfWidth +
    Math.abs(uy) * rect.halfHeight
  );
}

/** Whether a line across the way from the spacecraft to a name parts the two. */
function isClear(rect: Rect, body: LabelledBody, cx: number, cy: number, view: ViewExtent) {
  const [ux, uy] = unit(leanOf(rect, cx, cy));
  return ux * rect.x + uy * rect.y >= clearReach(rect, body, ux, uy, view);
}

/** The name in each corner of the view. */
function cornersOf(rect: Rect, view: ViewExtent): Rect[] {
  return [view.right - rect.halfWidth, view.left + rect.halfWidth].flatMap((x) =>
    [view.top - rect.halfHeight, view.bottom + rect.halfHeight].map((y) => ({ ...rect, x, y })),
  );
}

function isInView({ x, y, halfWidth, halfHeight }: Rect, view: ViewExtent): boolean {
  // A name in a corner touches two edges, to within rounding.
  const slack = 1e-9 * (view.right - view.left);
  return (
    x - halfWidth >= view.left - slack &&
    x + halfWidth <= view.right + slack &&
    y - halfHeight >= view.bottom - slack &&
    y + halfHeight <= view.top + slack
  );
}

function overlap(a: Rect, b: Rect): boolean {
  return (
    Math.abs(a.x - b.x) < a.halfWidth + b.halfWidth &&
    Math.abs(a.y - b.y) < a.halfHeight + b.halfHeight
  );
}

/** A name moved to `to`, with the end of its line from the arrow. */
function moved({ name, arrowTip }: ArrowLabel, to: Rect, view: ViewExtent): PlacedLabel {
  const spread = view.orthographic ? 1 : -name[2];
  const place = (x: number, y: number): Vec3 => [x * spread, y * spread, name[2]];
  const at = place(to.x, to.y);
  if (!(-arrowTip[2] > 0)) return { at, leaderEnd: null };
  const [tx, ty] = project(arrowTip, view);
  const [dx, dy] = [tx - to.x, ty - to.y];
  const toEdge = Math.min(to.halfWidth / Math.abs(dx), to.halfHeight / Math.abs(dy));
  return { at, leaderEnd: toEdge < 1 ? place(to.x + dx * toEdge, to.y + dy * toEdge) : null };
}

function project(p: Vec3, view: ViewExtent): [number, number] {
  return view.orthographic ? [p[0], p[1]] : [p[0] / -p[2], p[1] / -p[2]];
}

/**
 * How far the sphere's outline reaches along the unit vector (ux, uy).
 *
 * With perspective the outline of a sphere off the axis is an ellipse, not centred
 * on the projected centre. The reach is the `s` whose line `u·p = s` is touched by
 * it, i.e. for which the plane through the camera and that line is one radius from
 * the centre: `s·depth - u·c = r·√(1 + s²)`.
 */
function outlineReach(
  { center, radius }: LabelledBody,
  ux: number,
  uy: number,
  view: ViewExtent,
): number {
  const across = ux * center[0] + uy * center[1];
  if (view.orthographic) return across + radius;
  const depth = -center[2];
  return (
    (across * depth + radius * Math.sqrt(across * across + depth * depth - radius * radius)) /
    (depth * depth - radius * radius)
  );
}
