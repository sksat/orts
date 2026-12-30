import { describe, expect, it } from "vitest";
import type { OrbitPoint } from "./orbit.js";
import {
  distinctPlates,
  forcesFromLoads,
  formatForce,
  fullScaleForce,
  largestForces,
  lerpForces,
  type SurfaceForce,
  type SurfacePanel,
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
      { kind: "srp", force: [2, 0, 0], panels: [{ panel: 3, point: [1, 2, 3], force: [2, 0, 0] }] },
    ]);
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
  it("follows a stream, and keeps the largest after its sample is dropped", () => {
    const buffer = new TrailBuffer(2);
    buffer.push(at(0, drag(9)));
    buffer.push(at(1, drag(1)));
    expect(largestForces(buffer)).toEqual({ drag: 9 });
    buffer.push(at(2, drag(2)));
    buffer.push(at(3, drag(3)));
    expect(buffer.getAll().map((p) => p.t)).toEqual([2, 3]);
    expect(largestForces(buffer)).toEqual({ drag: 9 });
    buffer.push(at(4, drag(12)));
    expect(largestForces(buffer)).toEqual({ drag: 12 });
  });

  it("counts the panels, which can be pushed harder than the whole", () => {
    const buffer = new TrailBuffer(2);
    const push = (panel: number, y: number) => ({
      panel,
      point: [0, 0, 0] as [number, number, number],
      force: [0, y, 0] as [number, number, number],
    });
    buffer.push(at(0, drag(1, [push(0, 5), push(1, -5)])));
    expect(largestForces(buffer)).toEqual({ drag: 5 });
  });

  it("starts again once the buffer is cleared", () => {
    const buffer = new TrailBuffer(10);
    buffer.push(at(0, drag(9)));
    largestForces(buffer);
    buffer.clear();
    expect(largestForces(buffer)).toEqual({});
    buffer.push(at(0, drag(1)));
    expect(largestForces(buffer)).toEqual({ drag: 1 });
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
