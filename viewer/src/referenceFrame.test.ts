import { describe, expect, it } from "vitest";
import {
  DEFAULT_FRAME,
  encodeCenterKey,
  type FrameCenter,
  frameCenterEquals,
  frameWithCenter,
  isDefaultEci,
  isLegacyEcef,
  type ReferenceFrame,
} from "./referenceFrame.js";

describe("DEFAULT_FRAME", () => {
  it("is central-body inertial", () => {
    expect(DEFAULT_FRAME.center.type).toBe("central_body");
    expect(DEFAULT_FRAME.orientation).toBe("inertial");
  });
});

describe("isDefaultEci", () => {
  it("returns true for central_body + inertial", () => {
    expect(isDefaultEci(DEFAULT_FRAME)).toBe(true);
  });

  it("returns false for central_body + body_fixed (ECEF)", () => {
    const frame: ReferenceFrame = {
      center: { type: "central_body" },
      orientation: "body_fixed",
    };
    expect(isDefaultEci(frame)).toBe(false);
  });

  it("returns false for satellite + inertial", () => {
    const frame: ReferenceFrame = {
      center: { type: "satellite", id: "sat-0" },
      orientation: "inertial",
    };
    expect(isDefaultEci(frame)).toBe(false);
  });

  it("returns false for moon + inertial", () => {
    const frame: ReferenceFrame = {
      center: { type: "moon" },
      orientation: "inertial",
    };
    expect(isDefaultEci(frame)).toBe(false);
  });
});

describe("isLegacyEcef", () => {
  it("returns true for central_body + body_fixed", () => {
    const frame: ReferenceFrame = {
      center: { type: "central_body" },
      orientation: "body_fixed",
    };
    expect(isLegacyEcef(frame)).toBe(true);
  });

  it("returns false for central_body + inertial", () => {
    expect(isLegacyEcef(DEFAULT_FRAME)).toBe(false);
  });

  it("returns false for satellite + body_fixed", () => {
    const frame: ReferenceFrame = {
      center: { type: "satellite", id: "sat-0" },
      orientation: "body_fixed",
    };
    expect(isLegacyEcef(frame)).toBe(false);
  });
});

describe("frameCenterEquals", () => {
  it("central_body equals central_body", () => {
    const a: FrameCenter = { type: "central_body" };
    const b: FrameCenter = { type: "central_body" };
    expect(frameCenterEquals(a, b)).toBe(true);
  });

  it("satellite equals same satellite", () => {
    const a: FrameCenter = { type: "satellite", id: "sat-0" };
    const b: FrameCenter = { type: "satellite", id: "sat-0" };
    expect(frameCenterEquals(a, b)).toBe(true);
  });

  it("satellite does not equal different satellite", () => {
    const a: FrameCenter = { type: "satellite", id: "sat-0" };
    const b: FrameCenter = { type: "satellite", id: "sat-1" };
    expect(frameCenterEquals(a, b)).toBe(false);
  });

  it("central_body does not equal satellite", () => {
    const a: FrameCenter = { type: "central_body" };
    const b: FrameCenter = { type: "satellite", id: "sat-0" };
    expect(frameCenterEquals(a, b)).toBe(false);
  });

  it("moon equals moon", () => {
    const a: FrameCenter = { type: "moon" };
    const b: FrameCenter = { type: "moon" };
    expect(frameCenterEquals(a, b)).toBe(true);
  });

  it("moon does not equal sun", () => {
    const a: FrameCenter = { type: "moon" };
    const b: FrameCenter = { type: "sun" };
    expect(frameCenterEquals(a, b)).toBe(false);
  });
});

describe("encodeCenterKey", () => {
  it("prefixes a satellite id", () => {
    expect(encodeCenterKey({ type: "satellite", id: "leo" })).toBe("satellite:leo");
  });

  it("uses the type for a body centre", () => {
    expect(encodeCenterKey({ type: "central_body" })).toBe("central_body");
  });
});

describe("frameWithCenter", () => {
  const sat: FrameCenter = { type: "satellite", id: "leo" };
  const other: FrameCenter = { type: "satellite", id: "geo" };
  const body: FrameCenter = { type: "central_body" };

  it("starts a satellite centre in the orbit frame from a body centre", () => {
    expect(frameWithCenter(DEFAULT_FRAME, sat)).toEqual({
      center: sat,
      orientation: "local_orbital",
    });
    expect(frameWithCenter({ center: body, orientation: "body_fixed" }, sat)).toEqual({
      center: sat,
      orientation: "local_orbital",
    });
  });

  it("keeps the orientation when moving between satellites", () => {
    expect(frameWithCenter({ center: sat, orientation: "inertial" }, other)).toEqual({
      center: other,
      orientation: "inertial",
    });
    expect(frameWithCenter({ center: sat, orientation: "local_orbital" }, other)).toEqual({
      center: other,
      orientation: "local_orbital",
    });
  });

  it("drops the orbit frame when returning to the body", () => {
    expect(frameWithCenter({ center: sat, orientation: "local_orbital" }, body)).toEqual({
      center: body,
      orientation: "inertial",
    });
    expect(frameWithCenter({ center: sat, orientation: "inertial" }, body)).toEqual({
      center: body,
      orientation: "inertial",
    });
  });
});
