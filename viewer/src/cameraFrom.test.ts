import { describe, expect, it } from "vitest";
import { cameraDirectionFrom, trackedCameraDirectionFrom } from "./cameraFrom.js";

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

  it("places the camera along a given direction, normalised, ignoring the Sun", () => {
    expectClose(cameraDirectionFrom([1, 0, 0], { direction: [-3, 0, 4] }), [-0.6, 0, 0.8]);
    expectClose(cameraDirectionFrom([Number.NaN, 0, 0], { direction: [0, 2, 0] }), [0, 1, 0]);
  });

  it("offsets a given direction as it does the Sun's", () => {
    expectClose(
      cameraDirectionFrom([0, 0, 0], { direction: [1, 0, 0], azimuthDeg: 90 }),
      [0, 1, 0],
    );
  });

  it("normalises a direction of any finite non-zero length", () => {
    expectClose(cameraDirectionFrom([1, 0, 0], { direction: [1e-300, 0, 0] }), [1, 0, 0]);
    expectClose(cameraDirectionFrom([1, 0, 0], { direction: [0, 1e308, 1e308] }), [
      0,
      Math.SQRT1_2,
      Math.SQRT1_2,
    ]);
  });

  it("returns null for a zero direction", () => {
    expect(cameraDirectionFrom([1, 0, 0], { direction: [0, 0, 0] })).toBeNull();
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

describe("trackedCameraDirectionFrom", () => {
  // A body on +Y moving toward -X.
  const axes = {
    inTrack: [-1, 0, 0] as [number, number, number],
    crossTrack: [0, 0, 1] as [number, number, number],
    radial: [0, 1, 0] as [number, number, number],
  };

  it("reads a vector along in-track, cross-track and radial", () => {
    const at = (direction: [number, number, number]) =>
      trackedCameraDirectionFrom([1, 0, 0], { direction }, axes);
    expectClose(at([1, 0, 0]), [-1, 0, 0]);
    expectClose(at([0, 1, 0]), [0, 0, 1]);
    expectClose(at([3, 0, 4]), [-0.6, 0.8, 0]);
  });

  it("points at the Sun wherever the orbit frame is", () => {
    expectClose(
      trackedCameraDirectionFrom([0.6, 0, 0.8], { direction: "sun" }, axes),
      [0.6, 0, 0.8],
    );
  });

  it("raises the camera toward the radial and turns it about the radial", () => {
    // Sun on -X, which is in-track. 30° up tilts toward the radial, +Y.
    expectClose(
      trackedCameraDirectionFrom([-1, 0, 0], { direction: "sun", elevationDeg: 30 }, axes),
      [-Math.cos(Math.PI / 6), 0.5, 0],
    );
    // A quarter turn about the radial takes in-track to cross-track, +Z.
    expectClose(
      trackedCameraDirectionFrom([-1, 0, 0], { direction: "sun", azimuthDeg: 90 }, axes),
      [0, 0, 1],
    );
  });

  it("returns null when there is no direction to aim at", () => {
    expect(trackedCameraDirectionFrom([1, 0, 0], { direction: [0, 0, 0] }, axes)).toBeNull();
  });
});
