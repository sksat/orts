import type { Vec3 } from "./displayFrame.js";

/**
 * An arrow, its name and the spacecraft it is drawn at, all in camera axes: +X
 * right, +Y up, and the camera looking along -Z.
 */
export interface ArrowLabel {
  /** Centre of the name when it is by its arrow. */
  name: Vec3;
  /** Size of the name, which faces the camera. */
  width: number;
  height: number;
  /** The end of the arrow. */
  arrowTip: Vec3;
  /** The sphere around the spacecraft as it is drawn. */
  body: { center: Vec3; radius: number };
}

/** What the camera shows, measured one unit ahead of it if it has perspective. */
export interface ViewExtent {
  orthographic: boolean;
  halfWidth: number;
  halfHeight: number;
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

/** Sides to try, as turns from the one the arrow leans to. */
const TURNS = [0, 1, -1, 2, -2, 3, -3, 4].map((eighth) => (eighth * Math.PI) / 4);

/**
 * Where to draw an arrow's name so that it does not cover the spacecraft.
 *
 * A name belongs at its arrow's tip, but the names are drawn over everything: with
 * the arrow pointing away from the reader, the name would sit on the middle of a
 * spacecraft that hides its arrow. There it is moved across the screen, to the side
 * the arrow leans to, until it is just clear of the spacecraft. It stays at the
 * same depth, so its size on the screen does not change.
 *
 * Where that side has no room on the screen, the nearest one that has is taken. A
 * spacecraft that leaves room on none keeps the name at the tip.
 */
export function labelClearOfBody(label: ArrowLabel, view: ViewExtent): PlacedLabel {
  const { name, width, height, arrowTip, body } = label;
  const stay: PlacedLabel = { at: name, leaderEnd: null };
  const depth = -name[2];
  // Not wholly ahead of the camera, the spacecraft has no outline to clear.
  if (!(depth > 0 && -body.center[2] > body.radius)) return stay;

  const shrink = view.orthographic ? 1 : 1 / depth;
  const [x, y] = [name[0] * shrink, name[1] * shrink];
  const [halfWidth, halfHeight] = [(width * shrink) / 2, (height * shrink) / 2];
  const [cx, cy] = project(body.center, view);

  // How much further along (ux, uy) the name has to go: a line across that
  // direction then parts it from the outline.
  const missing = (ux: number, uy: number) =>
    outlineReach(body, ux, uy, view) +
    Math.abs(ux) * halfWidth +
    Math.abs(uy) * halfHeight -
    (ux * x + uy * y);

  const [dx, dy] = [x - cx, y - cy];
  const away = Math.hypot(dx, dy);
  // Along the line of sight it leans to no side; up is as good as any.
  const lean = away > 1e-9 ? Math.atan2(dy, dx) : Math.PI / 2;
  if (missing(Math.cos(lean), Math.sin(lean)) <= 0) return stay;

  for (const turn of TURNS) {
    const [ux, uy] = [Math.cos(lean + turn), Math.sin(lean + turn)];
    // From the spacecraft's centre rather than from the name, which leans away
    // from every side but the first.
    const reach = ux * (x - cx) + uy * (y - cy) + missing(ux, uy);
    const [px, py] = [cx + ux * reach, cy + uy * reach];
    if (Math.abs(px) + halfWidth > view.halfWidth) continue;
    if (Math.abs(py) + halfHeight > view.halfHeight) continue;

    const place = (qx: number, qy: number): Vec3 => [qx / shrink, qy / shrink, name[2]];
    const at = place(px, py);
    if (!(-arrowTip[2] > 0)) return { at, leaderEnd: null };
    const [tx, ty] = project(arrowTip, view);
    const [ex, ey] = [tx - px, ty - py];
    const toEdge = Math.min(halfWidth / Math.abs(ex), halfHeight / Math.abs(ey));
    return { at, leaderEnd: toEdge < 1 ? place(px + ex * toEdge, py + ey * toEdge) : null };
  }
  return stay;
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
  { center, radius }: ArrowLabel["body"],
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
