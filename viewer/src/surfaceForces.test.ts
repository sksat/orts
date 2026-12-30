import { describe, expect, it } from "vitest";
import type { OrbitPoint } from "./orbit.js";
import {
  distinctPlates,
  forcesFromLoads,
  forgetLargestForces,
  formatForce,
  fullScaleForce,
  largestForces,
  lerpForces,
  noteForces,
  panelForcesAreMissing,
  partArrows,
  type SurfaceForce,
  type SurfacePanel,
  sumByKind,
  surfaceSpan,
} from "./surfaceForces.js";
import { TrailBuffer } from "./utils/TrailBuffer.js";

const drag = (n: number, panels: SurfaceForce["panels"] = []): SurfaceForce => ({
  kind: "drag",
  force: [-n, 0, 0],
  panels,
});
const at = (t: number, ...forces: SurfaceForce[]) => ({ t, forces }) as unknown as OrbitPoint;

describe("forcesFromLoads", () => {
  it("takes drag and SRP whichever model computed them, and leaves the rest", () => {
    const load = (model: string, force: string, n: number) => ({
      model,
      force,
      force_body_n: [n, 0, 0] as [number, number, number],
      torque_body_nm: [0, 0, 0] as [number, number, number],
    });
    const forces = forcesFromLoads([
      load("gravity_gradient", "gravity_gradient", 0),
      {
        ...load("panel_srp", "srp", 2),
        panels: [{ panel: 3, point_body_m: [1, 2, 3], force_body_n: [2, 0, 0] }],
      },
      load("drag", "drag", 0),
    ]);
    expect(forces).toEqual([
      { kind: "drag", force: [0, 0, 0], panels: [] },
      {
        kind: "srp",
        force: [2, 0, 0],
        panels: [{ panel: 3, model: "panel_srp", point: [1, 2, 3], force: [2, 0, 0] }],
      },
    ]);
  });
});

describe("panelForcesAreMissing", () => {
  const onPanel = [{ panel: 0, point: [0, 0, 1], force: [-1, 0, 0] }] as SurfaceForce["panels"];

  it("is a force that acts on panels nobody names", () => {
    expect(panelForcesAreMissing(true, [drag(1, onPanel), drag(1)])).toBe(true);
    expect(panelForcesAreMissing(true, [drag(1, onPanel)])).toBe(false);
    // Without a force, as the Sun's in eclipse, there is nothing to divide.
    expect(panelForcesAreMissing(true, [drag(0)])).toBe(false);
    expect(panelForcesAreMissing(false, [drag(1)])).toBe(false);
  });
});

describe("two models of one kind", () => {
  type Vec3 = [number, number, number];
  const FIRST = { model: "panel_drag", point: [0, 1, 0] as Vec3 };
  const SECOND = { model: "panel_drag.2", point: [0, 3, 0] as Vec3 };
  /** `n` newtons on panel 0, which the simulation leaves out when there are none. */
  const push = ({ point }: typeof FIRST, n: number) => ({
    // The simulation reports both under the one name.
    model: "panel_drag",
    force: "drag",
    force_body_n: [-n, 0, 0] as Vec3,
    torque_body_nm: [0, 0, 0] as Vec3,
    panels: n ? [{ panel: 0, point_body_m: point, force_body_n: [-n, 0, 0] as Vec3 }] : [],
  });
  const forces = (first: number, second: number) =>
    forcesFromLoads([push(FIRST, first), push(SECOND, second)]);

  it("say how the force is spread only when both do", () => {
    const panels = [{ panel: 0, point: [0, 0, 1], force: [-1, 0, 0] }] as SurfaceForce["panels"];
    expect(sumByKind([drag(1, panels), drag(1)])[0].panels).toEqual([]);
    // One without a force has nothing to spread.
    expect(sumByKind([drag(1, panels), drag(0)])[0].panels).toEqual(panels);
  });

  it("push together, each where it acts", () => {
    expect(forces(1, 2)).toEqual([
      drag(3, [
        { panel: 0, ...FIRST, force: [-1, 0, 0] },
        { panel: 0, ...SECOND, force: [-2, 0, 0] },
      ]),
    ]);
  });

  it("are interpolated each with itself", () => {
    expect(lerpForces(forces(1, 2), forces(3, 6), 0.5)).toEqual([
      drag(6, [
        { panel: 0, ...FIRST, force: [-2, 0, 0] },
        { panel: 0, ...SECOND, force: [-4, 0, 0] },
      ]),
    ]);
  });

  it("fade each where it acts, when one stops or starts pushing", () => {
    const [both, onlySecond] = [forces(4, 2), forces(0, 6)];
    const between = [
      { panel: 0, ...FIRST, force: [-2, 0, 0] as Vec3 },
      { panel: 0, ...SECOND, force: [-4, 0, 0] as Vec3 },
    ];
    expect(lerpForces(both, onlySecond, 0.5)).toEqual([drag(6, between)]);
    expect(lerpForces(onlySecond, both, 0.5)).toEqual([drag(6, [between[1], between[0]])]);
  });
});

describe("lerpForces", () => {
  it("fades a panel's force where it acts when only one sample has it", () => {
    const a = [drag(4, [{ panel: 0, point: [0, 1, 0], force: [-4, 0, 0] }])];
    const b = [drag(8, [{ panel: 2, point: [0, 5, 0], force: [-8, 0, 0] }])];
    expect(lerpForces(a, b, 0.25)).toEqual([
      drag(5, [
        { panel: 0, point: [0, 1, 0], force: [-3, 0, 0] },
        { panel: 2, point: [0, 5, 0], force: [-2, 0, 0] },
      ]),
    ]);
  });

  it("does not spread a force that one sample does not spread", () => {
    const spread = [drag(4, [{ panel: 0, point: [0, 1, 0], force: [-4, 0, 0] }])];
    expect(lerpForces(spread, [drag(8)], 0.25)).toEqual([drag(5)]);
    expect(lerpForces([drag(8)], spread, 0.25)).toEqual([drag(7)]);
    // Without any force there is nothing to spread, and the panel's fades out.
    expect(lerpForces(spread, [drag(0)], 0.25)).toEqual([
      drag(3, [{ panel: 0, point: [0, 1, 0], force: [-3, 0, 0] }]),
    ]);
  });

  it("answers with a sample's own forces at that sample", () => {
    const [a, b] = [[drag(1)], [drag(2)]];
    expect(lerpForces(a, b, 0)).toBe(a);
    expect(lerpForces(a, b, 1)).toBe(b);
    expect(lerpForces(undefined, b, 0.5)).toBeUndefined();
  });
});

describe("fullScaleForce", () => {
  it.each([
    [1.2e-6, 2e-6],
    [2e-6, 2e-6],
    [5e-6, 5e-6],
    [5.1e-6, 1e-5],
    [3, 5],
  ])("rounds %f N up to %f N", (largest, full) => {
    expect(fullScaleForce(largest)).toBeCloseTo(full, 12);
  });

  it("has nothing to scale by without a force", () => {
    for (const n of [0, Number.NaN, Number.POSITIVE_INFINITY]) expect(fullScaleForce(n)).toBeNull();
  });
});

describe("largestForces", () => {
  it("is of every sample it was given, whichever came last", () => {
    const buffer = new TrailBuffer(2);
    expect(largestForces(buffer)).toEqual({});
    noteForces(buffer, at(0, drag(9)));
    noteForces(buffer, at(1, drag(1)));
    expect(largestForces(buffer)).toEqual({ drag: 9 });
    noteForces(buffer, at(2, drag(12)));
    expect(largestForces(buffer)).toEqual({ drag: 12 });
  });

  it("counts the panels, which can be pushed harder than the whole", () => {
    const buffer = new TrailBuffer(2);
    const push = (panel: number, y: number) => ({
      panel,
      point: [0, 0, 0] as [number, number, number],
      force: [0, y, 0] as [number, number, number],
    });
    noteForces(buffer, at(0, drag(1, [push(0, 5), push(1, -5)])));
    expect(largestForces(buffer)).toEqual({ drag: 5 });
  });

  it("starts again for another run", () => {
    const buffer = new TrailBuffer(10);
    noteForces(buffer, at(0, drag(9)));
    forgetLargestForces(buffer);
    expect(largestForces(buffer)).toEqual({});
    noteForces(buffer, at(0, drag(1)));
    expect(largestForces(buffer)).toEqual({ drag: 1 });
  });
});

describe("partArrows", () => {
  type V = [number, number, number];
  const [radius, gap] = [0.9, 0.4];
  const unit = ([x, y, z]: V): V => {
    const n = Math.hypot(x, y, z);
    return [x / n, y / n, z / n];
  };
  const dot = (a: V, b: V) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  /** Distance between the points the two arrows start from. */
  const startsApart = (a: V, b: V) => {
    const [moveA, moveB] = partArrows(a, b, radius, gap);
    return Math.hypot(...a.map((_, i) => a[i] * radius + moveA[i] - (b[i] * radius + moveB[i])));
  };

  it("sets two along one line side by side, whichever way the line points", () => {
    for (const v of [
      [1, 0, 0],
      [0, 1, 0],
      [0, 0, -1],
      [1, 1, 1],
      [-0.2, 0.9, 0.1],
    ] as V[]) {
      const a = unit(v);
      const [moveA, moveB] = partArrows(a, a, radius, gap);
      expect(startsApart(a, a)).toBeCloseTo(gap, 12);
      expect(dot(moveA, a)).toBeCloseTo(0, 12);
      expect(dot(moveB, a)).toBeCloseTo(0, 12);
    }
  });

  it("moves two that are nearly along one line only as far as they need", () => {
    const a = unit([1, 0.1, 0]);
    const b = unit([1, -0.1, 0]);
    expect(startsApart(a, b)).toBeCloseTo(gap, 12);
    expect(partArrows(a, b, radius, gap)[0][1]).toBeGreaterThan(0);
  });

  it("leaves two that start far enough apart where they are", () => {
    for (const b of [
      [0, 1, 0],
      [-1, 0, 0],
    ] as V[]) {
      expect(partArrows([1, 0, 0], b, radius, gap).flat()).toEqual([0, 0, 0, 0, 0, 0]);
    }
  });
});

describe("formatForce", () => {
  it.each([
    [1.234e-5, "12.3 µN"],
    [9.9996e-4, "1.00 mN"],
    [1e-6, "1.00 µN"],
    [2.5, "2.50 N"],
    [0, "0 N"],
    [1e-20, "1.00e-20 N"],
  ])("writes %f N as %s", (n, text) => {
    expect(formatForce(n)).toBe(text);
  });

  it.each([
    [5e-5, "50 µN"],
    [2e-4, "200 µN"],
    [1e-3, "1 mN"],
  ])("writes the full scale %f N as %s", (n, text) => {
    expect(formatForce(n, 1)).toBe(text);
  });
});

describe("the surface", () => {
  const plate: SurfacePanel = {
    center: [2, 0, 0],
    normal: [1, 0, 0],
    area: 2,
    corners: [
      [2, 1, 0.5],
      [2, -1, 0.5],
      [2, -1, -0.5],
      [2, 1, -0.5],
    ],
  };

  it("spans the cube around the centre of mass that holds every panel", () => {
    expect(surfaceSpan([plate])).toBe(4);
    expect(surfaceSpan([{ center: [0, 3, 0], normal: [0, 1, 0], area: Math.PI }])).toBe(8);
    expect(surfaceSpan([])).toBeNull();
  });

  it("draws a two-sided plate once", () => {
    const back: SurfacePanel = {
      ...plate,
      normal: [-1, -0, -0],
      corners: [...(plate.corners ?? [])].reverse(),
    };
    const other: SurfacePanel = { ...plate, center: [-2, 0, 0], normal: [-1, 0, 0] };
    expect(distinctPlates([plate, back, other])).toEqual([plate, other]);
  });

  it("draws two plates that cross at their centres, and a disc beside an outline", () => {
    const turned: SurfacePanel = {
      ...plate,
      normal: [-1, 0, 0],
      corners: plate.corners?.map(([x, y, z]) => [x, z, y]),
    };
    const disc: SurfacePanel = { ...plate, normal: [-1, 0, 0], corners: undefined };
    expect(distinctPlates([plate, turned, disc])).toEqual([plate, turned, disc]);
    expect(distinctPlates([disc, plate])).toEqual([disc, plate]);
    expect(distinctPlates([{ ...disc, normal: [1, 0, 0] }, disc])).toHaveLength(1);
  });
});
