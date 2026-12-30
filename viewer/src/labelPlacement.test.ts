import { describe, expect, it } from "vitest";
import type { Vec3 } from "./displayFrame.js";
import { type ArrowLabel, labelClearOfBody, type ViewExtent } from "./labelPlacement.js";

const RADIUS = 1;
const WIDTH = 0.5;
const HEIGHT = 0.2;
const PERSPECTIVE: ViewExtent = { orthographic: false, halfWidth: 0.8, halfHeight: 0.6 };
const ORTHOGRAPHIC: ViewExtent = { orthographic: true, halfWidth: 8, halfHeight: 6 };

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
    body: { center, radius: RADIUS },
  };
}

const AHEAD: Vec3 = [0, 0, -10];

describe("labelClearOfBody", () => {
  it("leaves a name at its arrow's tip when it is beside the body", () => {
    const label = arrow(AHEAD, Math.PI / 2, 0);
    expect(labelClearOfBody(label, PERSPECTIVE)).toEqual({ at: label.name, leaderEnd: null });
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
        const { at } = labelClearOfBody(label, view);
        expect(coversBody(at, center, view), `lean ${i}, around ${j}`).toBe(false);
        expect(at[2]).toBe(label.name[2]);
        if (at !== label.name) moved++;
      }
    }
    expect(moved).toBeGreaterThan(0);
  });

  it("moves the name to the side its arrow leans to", () => {
    const label = arrow(AHEAD, 0.1, Math.PI / 2 + 0.3);
    const { at } = labelClearOfBody(label, PERSPECTIVE);
    expect(coversBody(label.name, AHEAD, PERSPECTIVE)).toBe(true);
    expect(Math.atan2(at[1], at[0])).toBeCloseTo(Math.PI / 2 + 0.3, 9);
  });

  it("puts the name above the body when the arrow leans to no side", () => {
    const { at } = labelClearOfBody(arrow(AHEAD, 0, 0), PERSPECTIVE);
    expect(at[0]).toBeCloseTo(0, 12);
    expect(at[1]).toBeGreaterThan(RADIUS);
  });

  it("takes a side with room when the arrow leans to one without", () => {
    // Wide enough for the body, but not for the name to its right.
    const narrow: ViewExtent = { orthographic: false, halfWidth: 0.12, halfHeight: 0.6 };
    const { at } = labelClearOfBody(arrow(AHEAD, 0.1, 0), narrow);
    expect(coversBody(at, AHEAD, narrow)).toBe(false);
    expect((Math.abs(at[0]) + WIDTH / 2) / -at[2]).toBeLessThanOrEqual(narrow.halfWidth);
  });

  it("keeps the name at the tip when the body leaves room on no side", () => {
    const label = arrow(AHEAD, 0.1, 0);
    const filled: ViewExtent = { orthographic: false, halfWidth: 0.1, halfHeight: 0.1 };
    expect(labelClearOfBody(label, filled)).toEqual({ at: label.name, leaderEnd: null });
  });

  it("ends the leader on the edge of a moved name, towards the arrow", () => {
    // The last arrow's tip is hidden by the body's edge, and its name only half over it.
    for (const lean of [0.05, 0.2, 0.4]) {
      const label = arrow(AHEAD, lean, 0.3);
      const { at, leaderEnd } = labelClearOfBody(label, PERSPECTIVE);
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
    const inside = arrow([0, 0, -0.5], 0, 0);
    expect(labelClearOfBody(inside, PERSPECTIVE).at).toBe(inside.name);
    const behind = { ...arrow(AHEAD, 0, 0), name: [0, 0, 2] as Vec3 };
    expect(labelClearOfBody(behind, PERSPECTIVE).at).toBe(behind.name);
  });
});
