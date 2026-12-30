import * as THREE from "three";
import { describe, expect, it } from "vitest";
import type { Vec3 } from "./displayFrame.js";
import {
  type ArrowLabel,
  placeArrowLabels,
  type ViewExtent,
  viewExtentOf,
} from "./labelPlacement.js";

const RADIUS = 1;
const WIDTH = 0.5;
const HEIGHT = 0.2;
const PERSPECTIVE = centredView(0.8, 0.6);
const ORTHOGRAPHIC: ViewExtent = { ...centredView(8, 6), orthographic: true };

function centredView(halfWidth: number, halfHeight: number): ViewExtent {
  return {
    orthographic: false,
    left: -halfWidth,
    right: halfWidth,
    bottom: -halfHeight,
    top: halfHeight,
  };
}

/** Where the only arrow at a body at `center` has its name. */
function placeOne(label: ArrowLabel, view: ViewExtent, center = AHEAD) {
  return placeArrowLabels([label], { center, radius: RADIUS }, view)[0];
}

/** Whether a line of sight through any point of the name meets the sphere. */
function coversBody(at: Vec3, center: Vec3, { orthographic }: ViewExtent): boolean {
  const STEPS = 40;
  for (let i = 0; i <= STEPS; i++) {
    for (let j = 0; j <= STEPS; j++) {
      const p = [at[0] + (i / STEPS - 0.5) * WIDTH, at[1] + (j / STEPS - 0.5) * HEIGHT, at[2]];
      let miss: number;
      if (orthographic) {
        miss = Math.hypot(p[0] - center[0], p[1] - center[1]);
      } else {
        const along = p.reduce((sum, c, k) => sum + c * center[k], 0) / Math.hypot(...p);
        miss = Math.sqrt(Math.max(0, Math.hypot(...center) ** 2 - along ** 2));
      }
      // A name just touching the outline is clear of it.
      if (miss < RADIUS * (1 - 1e-9)) return true;
    }
  }
  return false;
}

/** An arrow from `center`, leaning `lean` rad from straight away, towards `around`. */
function arrow(center: Vec3, lean: number, around: number): ArrowLabel {
  const point = (reach: number): Vec3 => [
    center[0] + Math.sin(lean) * Math.cos(around) * reach,
    center[1] + Math.sin(lean) * Math.sin(around) * reach,
    center[2] - Math.cos(lean) * reach,
  ];
  return {
    name: point(2.7),
    arrowTip: point(2.5),
    width: WIDTH,
    height: HEIGHT,
  };
}

const AHEAD: Vec3 = [0, 0, -10];

describe("placeArrowLabels", () => {
  it("leaves a name at its arrow's tip when it is beside the body", () => {
    const label = arrow(AHEAD, Math.PI / 2, 0);
    expect(placeOne(label, PERSPECTIVE)).toEqual({ at: label.name, leaderEnd: null });
  });

  it.each<[string, Vec3, ViewExtent]>([
    ["in the middle of the view", AHEAD, PERSPECTIVE],
    ["after panning", [4, -1.5, -10], PERSPECTIVE],
    ["close by", [0.5, 0, -4], PERSPECTIVE],
    ["with an orthographic camera", [3, -1, -10], ORTHOGRAPHIC],
  ])("keeps the name off the body wherever the arrow points, %s", (_, center, view) => {
    let moved = 0;
    for (let i = 0; i <= 18; i++) {
      for (let j = 0; j < 24; j++) {
        const label = arrow(center, (i / 18) * Math.PI, (j / 24) * 2 * Math.PI);
        const { at } = placeOne(label, view, center);
        expect(coversBody(at, center, view), `lean ${i}, around ${j}`).toBe(false);
        expect(at[2]).toBe(label.name[2]);
        if (at !== label.name) moved++;
      }
    }
    expect(moved).toBeGreaterThan(0);
  });

  it("moves the name to the side its arrow leans to", () => {
    const label = arrow(AHEAD, 0.1, Math.PI / 2 + 0.3);
    const { at } = placeOne(label, PERSPECTIVE);
    expect(coversBody(label.name, AHEAD, PERSPECTIVE)).toBe(true);
    expect(Math.atan2(at[1], at[0])).toBeCloseTo(Math.PI / 2 + 0.3, 9);
  });

  it("puts the name above the body when the arrow leans to no side", () => {
    const { at } = placeOne(arrow(AHEAD, 0, 0), PERSPECTIVE);
    expect(at[0]).toBeCloseTo(0, 12);
    expect(at[1]).toBeGreaterThan(RADIUS);
  });

  it("takes a side with room when the arrow leans to one without", () => {
    // Wide enough for the body, but not for the name to its right.
    const narrow = centredView(0.12, 0.6);
    const { at } = placeOne(arrow(AHEAD, 0.1, 0), narrow);
    expect(coversBody(at, AHEAD, narrow)).toBe(false);
    expect((Math.abs(at[0]) + WIDTH / 2) / -at[2]).toBeLessThanOrEqual(narrow.right);
  });

  it("finds the room straight above when no turn from the arrow's side has any", () => {
    // Each eighth of a turn from 22.5 deg puts the name partly past an edge.
    const slim = centredView(0.05, 0.6);
    const { at } = placeOne(arrow(AHEAD, 0.05, Math.PI / 8), slim);
    expect(at[0]).toBeCloseTo(0, 12);
    expect(coversBody(at, AHEAD, slim)).toBe(false);
  });

  it("takes a corner of the view when the body fills it from edge to edge", () => {
    const close = centredView(0.13, 0.12);
    const { at } = placeOne(arrow(AHEAD, 0, 0), close);
    expect(coversBody(at, AHEAD, close)).toBe(false);
    expect((Math.abs(at[0]) + WIDTH / 2) / -at[2]).toBeLessThanOrEqual(close.right + 1e-9);
    expect((Math.abs(at[1]) + HEIGHT / 2) / -at[2]).toBeLessThanOrEqual(close.top + 1e-9);
  });

  it("uses the side the view reaches further on", () => {
    const low: ViewExtent = { ...PERSPECTIVE, left: -0.05, right: 0.05, top: 0.1 };
    const { at } = placeOne(arrow(AHEAD, 0, 0), low);
    expect(at[1]).toBeLessThan(-RADIUS);
  });

  it("keeps the names apart, moved or not", () => {
    const apart = (a: Vec3, b: Vec3) => {
      const seen = (p: Vec3) => [p[0] / -p[2], p[1] / -p[2]];
      const [[ax, ay], [bx, by]] = [seen(a), seen(b)];
      const size = (1 / -a[2] + 1 / -b[2]) / 2;
      return Math.abs(ax - bx) >= WIDTH * size - 1e-9 || Math.abs(ay - by) >= HEIGHT * size - 1e-9;
    };
    const body = { center: AHEAD, radius: RADIUS };
    // Both behind the body; then one behind, and one that ends right above the body.
    const above = arrow(AHEAD, 0, 0);
    const beside = { ...above, name: placeOne(above, PERSPECTIVE).at };
    for (const pair of [
      [arrow(AHEAD, 0.1, 1.5), arrow(AHEAD, 0.1, 1.6)],
      [above, beside],
      [beside, above],
    ]) {
      const [a, b] = placeArrowLabels(pair, body, PERSPECTIVE);
      expect(apart(a.at, b.at)).toBe(true);
      expect(coversBody(a.at, AHEAD, PERSPECTIVE)).toBe(false);
      expect(coversBody(b.at, AHEAD, PERSPECTIVE)).toBe(false);
    }
  });

  it("keeps a name at the tip when other names have all the places", () => {
    // Free are the middle and the two corners below the body.
    const low: ViewExtent = { ...PERSPECTIVE, left: -0.05, right: 0.05, top: 0.1 };
    const labels = Array.from({ length: 4 }, () => arrow(AHEAD, 0, 0));
    const placed = placeArrowLabels(labels, { center: AHEAD, radius: RADIUS }, low);
    expect(placed.map(({ at }) => coversBody(at, AHEAD, low))).toEqual([false, false, false, true]);
    expect(placed[3]).toEqual({ at: labels[3].name, leaderEnd: null });
  });

  it("keeps the name at the tip when the body leaves room on no side", () => {
    const label = arrow(AHEAD, 0.1, 0);
    const filled = centredView(0.08, 0.08);
    expect(placeOne(label, filled)).toEqual({ at: label.name, leaderEnd: null });
  });

  it("ends the leader on the edge of a moved name, towards the arrow", () => {
    // The last arrow's tip is hidden by the body's edge, and its name only half over it.
    for (const lean of [0.05, 0.2, 0.4]) {
      const label = arrow(AHEAD, lean, 0.3);
      const { at, leaderEnd } = placeOne(label, PERSPECTIVE);
      if (leaderEnd == null) throw new Error(`no leader at lean ${lean}`);
      const [dx, dy] = [Math.abs(leaderEnd[0] - at[0]), Math.abs(leaderEnd[1] - at[1])];
      expect(Math.max(dx / (WIDTH / 2), dy / (HEIGHT / 2))).toBeCloseTo(1, 9);
      // On the line from the tip to the name, as they are seen.
      const seen = (p: Vec3) => [p[0] / -p[2], p[1] / -p[2]];
      const [t, e, a] = [seen(label.arrowTip), seen(leaderEnd), seen(at)];
      expect((e[0] - t[0]) * (a[1] - t[1])).toBeCloseTo((e[1] - t[1]) * (a[0] - t[0]), 12);
    }
  });

  it("does nothing with the camera inside the sphere, or past the name", () => {
    const around: Vec3 = [0, 0, -0.5];
    const inside = arrow(around, 0, 0);
    expect(placeOne(inside, PERSPECTIVE, around).at).toBe(inside.name);
    const behind = { ...arrow(AHEAD, 0, 0), name: [0, 0, 2] as Vec3 };
    expect(placeOne(behind, PERSPECTIVE).at).toBe(behind.name);
  });
});

describe("viewExtentOf", () => {
  const expectEdges = (camera: THREE.Camera, edges: number[]) => {
    const { left, right, bottom, top } = viewExtentOf(camera);
    for (const [i, edge] of [left, right, bottom, top].entries()) {
      expect(edge).toBeCloseTo(edges[i], 9);
    }
  };

  it("reads an orthographic camera whose edges are not centred", () => {
    const camera = new THREE.OrthographicCamera(0, 10, 1, -3);
    expect(viewExtentOf(camera).orthographic).toBe(true);
    expectEdges(camera, [0, 10, -3, 1]);
  });

  it("reads a perspective camera one unit ahead, whole or in part", () => {
    const camera = new THREE.PerspectiveCamera(90, 2);
    expect(viewExtentOf(camera).orthographic).toBe(false);
    expectEdges(camera, [-2, 2, -1, 1]);
    // The upper right quarter of the picture.
    camera.setViewOffset(200, 100, 100, 0, 100, 50);
    expectEdges(camera, [0, 2, 0, 1]);
  });
});
