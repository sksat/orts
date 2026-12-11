import { describe, expect, it } from "vitest";
import { cameraDirectionFrom } from "./cameraFrom.js";

function expectClose(actual: number[] | null, expected: number[]): void {
  expect(actual).not.toBeNull();
  for (let i = 0; i < 3; i++) expect(actual?.[i]).toBeCloseTo(expected[i], 9);
}

describe("cameraDirectionFrom", () => {
  it("places the camera along the Sun direction, normalised", () => {
    expectClose(cameraDirectionFrom([3, 0, 4], { direction: "sun" }), [0.6, 0, 0.8]);
  });

  it("raises the camera toward +Z by the elevation", () => {
    // Sun on +X; 30° up keeps the azimuth and tilts toward +Z.
    expectClose(cameraDirectionFrom([1, 0, 0], { direction: "sun", elevationDeg: 30 }), [
      Math.cos(Math.PI / 6),
      0,
      0.5,
    ]);
  });

  it("turns the camera about +Z by the azimuth, counter-clockwise seen from +Z", () => {
    expectClose(cameraDirectionFrom([1, 0, 0], { direction: "sun", azimuthDeg: 90 }), [0, 1, 0]);
  });

  it("applies the elevation to a Sun that is already raised", () => {
    // Sun 30° above the XY plane toward +Y, lowered by 30°: on +Y.
    const sun = [0, Math.cos(Math.PI / 6), 0.5];
    expectClose(cameraDirectionFrom(sun, { direction: "sun", elevationDeg: -30 }), [0, 1, 0]);
  });

  it("stays short of the pole, where the camera would be parallel to its up axis", () => {
    const dir = cameraDirectionFrom([1, 0, 0], { direction: "sun", elevationDeg: 120 });
    expect(dir).not.toBeNull();
    expect(dir?.[2]).toBeLessThan(1);
    expect(dir?.[2]).toBeGreaterThan(Math.cos((0.2 * Math.PI) / 180));
    expect(Math.hypot(...(dir ?? []))).toBeCloseTo(1, 12);
  });

  it("returns null when there is no Sun direction to aim at", () => {
    expect(cameraDirectionFrom([0, 0, 0], { direction: "sun" })).toBeNull();
    expect(cameraDirectionFrom([Number.NaN, 0, 1], { direction: "sun" })).toBeNull();
  });

  it("returns null for a non-finite offset", () => {
    expect(
      cameraDirectionFrom([1, 0, 0], { direction: "sun", azimuthDeg: Number.POSITIVE_INFINITY }),
    ).toBeNull();
  });
});
