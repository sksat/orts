import { describe, expect, it } from "vitest";
import { formatAngle, jointClipProgress } from "./joints.js";
import { lerpPoint, type OrbitPoint } from "./orbit.js";

const hinge = (rotation_rad: number, name = "hinge") => ({ name, rotation_rad });

describe("jointClipProgress", () => {
  const clip = (fromRad: number, toRad: number) => [
    { clip: "Deploy", joint: "hinge", fromRad, toRad },
  ];

  it("is how far the joint is from one angle to the other, whichever is larger", () => {
    const joints = [hinge(9, "other"), hinge(0.5)];
    expect(jointClipProgress(clip(0, 2), joints)).toEqual({ Deploy: 0.25 });
    expect(jointClipProgress(clip(2, 0), joints)).toEqual({ Deploy: 0.75 });
    expect(jointClipProgress(clip(-0.5, 0.75), joints)).toEqual({ Deploy: 0.8 });
  });

  it("stays at an end of the clip for a joint beyond it", () => {
    expect(jointClipProgress(clip(1, 2), [hinge(0.5)])).toEqual({ Deploy: 0 });
    expect(jointClipProgress(clip(1, 2), [hinge(5)])).toEqual({ Deploy: 1 });
  });

  it("says nothing of a clip whose joint is not reported", () => {
    expect(jointClipProgress(clip(0, 2), [hinge(1, "other")])).toEqual({});
    for (const angle of [Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(jointClipProgress(clip(0, 2), [hinge(angle)])).toEqual({});
    }
  });

  it("throws on angles that place nothing", () => {
    for (const [from, to] of [
      [1, 1],
      [0, Number.NaN],
      [Number.NEGATIVE_INFINITY, 0],
    ]) {
      expect(() => jointClipProgress(clip(from, to), [])).toThrow("Deploy");
    }
  });
});

describe("an interpolated point", () => {
  const point = (t: number, more: Partial<OrbitPoint>): OrbitPoint => ({
    ...{ t, x: 7000, y: 0, z: 0, vx: 0, vy: 7.5, vz: 0 },
    ...{ a: 7000, e: 0, inc: 0, raan: 0, omega: 0, nu: 0 },
    ...more,
  });
  const latch = (faulted: boolean) => [{ name: "latch", faulted }];

  it("has its joints between those of the samples, by name", () => {
    const a = point(0, { joints: [hinge(1, "a"), hinge(5, "b")] });
    const b = point(10, { joints: [hinge(5, "b"), hinge(3, "a")] });
    expect(lerpPoint(a, b, 0.25).joints).toEqual([hinge(1.5, "a"), hinge(5, "b")]);
  });

  it("has a mechanism fail at the sample that says so", () => {
    const [a, b] = [point(0, { mechanisms: latch(false) }), point(10, { mechanisms: latch(true) })];
    expect(lerpPoint(a, b, 0.99).mechanisms).toEqual(latch(false));
    expect(lerpPoint(a, b, 1).mechanisms).toEqual(latch(true));
  });

  it("is a sample's own at that sample, and has none where the samples have none", () => {
    const [a, b] = [point(0, {}), point(10, { joints: [hinge(1)] })];
    expect(lerpPoint(a, b, 1).joints).toEqual([hinge(1)]);
    expect(lerpPoint(a, b, 0.5)).not.toHaveProperty("joints");
    expect(lerpPoint(a, b, 0.5)).not.toHaveProperty("mechanisms");
  });
});

it("reads an angle to a tenth of a degree, without a minus on zero", () => {
  expect([Math.PI / 2, -0.61, -1e-6].map(formatAngle)).toEqual(["90.0°", "-35.0°", "0.0°"]);
});
