import { beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_BODIES, DEFAULT_CENTRAL_BODY } from "../bodies.js";
import {
  DEFAULT_MODEL_DISPLAY_SPAN,
  resolveModelChoice,
  type SatelliteModelConfig,
  type SatelliteModelSpec,
} from "../satelliteModels.js";
import {
  readBodyParam,
  readCameraFromParam,
  readCenterParam,
  readSatelliteFrameParam,
  readSatModelParam,
  readTimeRangeParam,
  readViewParam,
  satModelFor,
  writeBodyParam,
  writeCenterParam,
  writeFrameParam,
  writeTimeRangeParam,
  writeViewParam,
} from "./urlParams.js";

describe("readTimeRangeParam", () => {
  beforeEach(() => {
    // Reset to clean URL
    history.replaceState(null, "", "/");
  });

  it("returns null when no timeRange param", () => {
    expect(readTimeRangeParam()).toBeNull();
  });

  it("returns number when timeRange is a valid number", () => {
    history.replaceState(null, "", "/?timeRange=300");
    expect(readTimeRangeParam()).toBe(300);
  });

  it("returns null when timeRange is 'all'", () => {
    history.replaceState(null, "", "/?timeRange=all");
    expect(readTimeRangeParam()).toBeNull();
  });

  it("returns null when timeRange is non-numeric", () => {
    history.replaceState(null, "", "/?timeRange=abc");
    expect(readTimeRangeParam()).toBeNull();
  });

  it("returns null when timeRange is empty string", () => {
    history.replaceState(null, "", "/?timeRange=");
    expect(readTimeRangeParam()).toBeNull();
  });

  it("parses floating point values", () => {
    history.replaceState(null, "", "/?timeRange=1800");
    expect(readTimeRangeParam()).toBe(1800);
  });

  it("returns null for negative values", () => {
    history.replaceState(null, "", "/?timeRange=-100");
    expect(readTimeRangeParam()).toBeNull();
  });

  it("returns null for zero", () => {
    history.replaceState(null, "", "/?timeRange=0");
    expect(readTimeRangeParam()).toBeNull();
  });
});

describe("writeTimeRangeParam", () => {
  beforeEach(() => {
    history.replaceState(null, "", "/");
  });

  it("sets timeRange param for a number", () => {
    writeTimeRangeParam(300);
    expect(window.location.search).toBe("?timeRange=300");
  });

  it("removes timeRange param for null", () => {
    history.replaceState(null, "", "/?timeRange=300");
    writeTimeRangeParam(null);
    expect(window.location.search).toBe("");
  });

  it("preserves other query params when setting", () => {
    history.replaceState(null, "", "/?foo=bar");
    writeTimeRangeParam(300);
    const params = new URLSearchParams(window.location.search);
    expect(params.get("foo")).toBe("bar");
    expect(params.get("timeRange")).toBe("300");
  });

  it("preserves other query params when removing", () => {
    history.replaceState(null, "", "/?foo=bar&timeRange=300");
    writeTimeRangeParam(null);
    const params = new URLSearchParams(window.location.search);
    expect(params.get("foo")).toBe("bar");
    expect(params.has("timeRange")).toBe(false);
  });

  it("overwrites existing timeRange value", () => {
    history.replaceState(null, "", "/?timeRange=300");
    writeTimeRangeParam(1800);
    expect(new URLSearchParams(window.location.search).get("timeRange")).toBe("1800");
  });

  it("uses replaceState (no history entry)", () => {
    const spy = vi.spyOn(history, "replaceState");
    writeTimeRangeParam(300);
    expect(spy).toHaveBeenCalled();
    spy.mockRestore();
  });
});

describe("view param", () => {
  beforeEach(() => {
    history.replaceState(null, "", "/");
  });

  it("defaults to the orbit view", () => {
    expect(readViewParam()).toBe("orbit");
    history.replaceState(null, "", "/?view=");
    expect(readViewParam()).toBe("orbit");
  });

  it("reads the attitude view", () => {
    history.replaceState(null, "", "/?view=attitude");
    expect(readViewParam()).toBe("attitude");
  });

  it("falls back to the orbit view for an unrecognised value", () => {
    // A hand-edited or stale link must land somewhere, and the orbit view is
    // what the app opens with.
    history.replaceState(null, "", "/?view=spin");
    expect(readViewParam()).toBe("orbit");
    history.replaceState(null, "", "/?view=ATTITUDE");
    expect(readViewParam()).toBe("orbit");
  });

  it("round-trips through the URL", () => {
    writeViewParam("attitude");
    expect(window.location.search).toContain("view=attitude");
    expect(readViewParam()).toBe("attitude");
    writeViewParam("orbit");
    expect(window.location.search).not.toContain("view");
    expect(readViewParam()).toBe("orbit");
  });

  it("leaves the other view params alone", () => {
    // Both writers rebuild the query string, so each has to preserve what the
    // other put there.
    history.replaceState(null, "", "/?timeRange=300&satShape=axes-cube");
    writeViewParam("attitude");
    expect(readTimeRangeParam()).toBe(300);
    expect(window.location.search).toContain("satShape=axes-cube");

    writeTimeRangeParam(600);
    expect(readViewParam()).toBe("attitude");

    writeViewParam("orbit");
    expect(readTimeRangeParam()).toBe(600);
    expect(window.location.search).toContain("satShape=axes-cube");
  });
});

describe("readBodyParam / writeBodyParam", () => {
  beforeEach(() => {
    history.replaceState(null, "", "/");
  });

  it("is the Earth when absent or empty", () => {
    expect(readBodyParam()).toEqual(DEFAULT_CENTRAL_BODY);
    history.replaceState(null, "", "/?body=");
    expect(readBodyParam()).toEqual(DEFAULT_CENTRAL_BODY);
  });

  it("reads a body with its radius, in any letter case", () => {
    const moon = { id: "moon", radiusKm: DEFAULT_BODIES.moon.radiusKm };
    for (const raw of ["moon", "Moon", "MOON"]) {
      history.replaceState(null, "", `/?body=${raw}`);
      expect(readBodyParam(), raw).toEqual(moon);
    }
  });

  it("warns about a body it does not have and shows the Earth", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      // `constructor` is a key every object inherits, not a body.
      for (const raw of ["jupiter", "constructor"]) {
        warn.mockClear();
        history.replaceState(null, "", `/?body=${raw}`);
        expect(readBodyParam(), raw).toEqual(DEFAULT_CENTRAL_BODY);
        expect(warn, raw).toHaveBeenCalledTimes(1);
      }
    } finally {
      warn.mockRestore();
    }
  });

  it("round-trips a body, omits the Earth and leaves the other params alone", () => {
    history.replaceState(null, "", "/?view=attitude");
    writeBodyParam("mars");
    expect(readBodyParam().id).toBe("mars");
    expect(readViewParam()).toBe("attitude");

    writeBodyParam("earth");
    expect(window.location.search).toBe("?view=attitude");
  });
});

describe("readCenterParam / writeCenterParam", () => {
  beforeEach(() => {
    history.replaceState(null, "", "/");
  });

  it("defaults to the central body when absent", () => {
    expect(readCenterParam()).toEqual({ type: "central_body" });
  });

  it("reads a satellite centre", () => {
    history.replaceState(null, "", "/?center=satellite:leo");
    expect(readCenterParam()).toEqual({ type: "satellite", id: "leo" });
  });

  it("keeps everything after the prefix as the id", () => {
    // Entity paths can themselves contain the separator.
    history.replaceState(null, "", "/?center=satellite:a:b%2Fc");
    expect(readCenterParam()).toEqual({ type: "satellite", id: "a:b/c" });
  });

  it("reads central_body as the central body", () => {
    history.replaceState(null, "", "/?center=central_body");
    expect(readCenterParam()).toEqual({ type: "central_body" });
  });

  it("falls back to the central body for anything it does not recognise", () => {
    for (const raw of ["", "satellite:", "satellite", "leo", "moon", "Satellite:leo"]) {
      history.replaceState(null, "", `/?center=${encodeURIComponent(raw)}`);
      expect(readCenterParam(), raw).toEqual({ type: "central_body" });
    }
  });

  it("round-trips a satellite centre and omits the central body", () => {
    writeCenterParam({ type: "satellite", id: "leo" });
    expect(new URLSearchParams(window.location.search).get("center")).toBe("satellite:leo");
    expect(readCenterParam()).toEqual({ type: "satellite", id: "leo" });

    writeCenterParam({ type: "central_body" });
    expect(window.location.search).toBe("");
    expect(readCenterParam()).toEqual({ type: "central_body" });
  });

  it("leaves the other view params alone", () => {
    history.replaceState(null, "", "/?view=attitude&timeRange=300");
    writeCenterParam({ type: "satellite", id: "leo" });
    expect(readViewParam()).toBe("attitude");
    expect(readTimeRangeParam()).toBe(300);

    writeCenterParam({ type: "central_body" });
    expect(readViewParam()).toBe("attitude");
    expect(readTimeRangeParam()).toBe(300);
  });
});

describe("readSatelliteFrameParam / writeFrameParam", () => {
  const leo = { type: "satellite", id: "leo" } as const;

  beforeEach(() => {
    history.replaceState(null, "", "/");
    vi.restoreAllMocks();
  });

  it("returns null without a satellite centre", () => {
    expect(readSatelliteFrameParam()).toBeNull();
  });

  it("defaults a satellite centre to the orbit frame, as the Center selector does", () => {
    history.replaceState(null, "", "/?center=satellite:leo");
    expect(readSatelliteFrameParam()).toEqual({ center: leo, orientation: "local_orbital" });
    history.replaceState(null, "", "/?center=satellite:leo&frame=lvlh");
    expect(readSatelliteFrameParam()).toEqual({ center: leo, orientation: "local_orbital" });
  });

  it("reads frame=eci as the inertial axes", () => {
    history.replaceState(null, "", "/?center=satellite:leo&frame=eci");
    expect(readSatelliteFrameParam()).toEqual({ center: leo, orientation: "inertial" });
  });

  it("ignores a frame it does not recognise, with a warning", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    for (const raw of ["", "ECI", "ecef", "inertial"]) {
      history.replaceState(null, "", `/?center=satellite:leo&frame=${raw}`);
      expect(readSatelliteFrameParam(), raw).toEqual({ center: leo, orientation: "local_orbital" });
    }
    expect(warn).toHaveBeenCalledTimes(4);
  });

  it("ignores a frame without a satellite centre, with a warning", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    history.replaceState(null, "", "/?frame=eci");
    expect(readSatelliteFrameParam()).toBeNull();
    expect(warn).toHaveBeenCalledOnce();
  });

  it("writes eci for an inertial satellite centre and nothing otherwise", () => {
    history.replaceState(null, "", "/?center=satellite:leo&view=orbit");
    writeFrameParam({ center: leo, orientation: "inertial" });
    expect(new URLSearchParams(window.location.search).get("frame")).toBe("eci");
    expect(readSatelliteFrameParam()).toEqual({ center: leo, orientation: "inertial" });

    writeFrameParam({ center: leo, orientation: "local_orbital" });
    expect(new URLSearchParams(window.location.search).has("frame")).toBe(false);

    writeFrameParam({ center: leo, orientation: "inertial" });
    writeFrameParam({ center: { type: "central_body" }, orientation: "inertial" });
    expect(new URLSearchParams(window.location.search).has("frame")).toBe(false);
    expect(window.location.search).toBe("?center=satellite%3Aleo&view=orbit");
  });
});

describe("readCameraFromParam", () => {
  beforeEach(() => {
    history.replaceState(null, "", "/");
    vi.restoreAllMocks();
  });

  it("returns null when absent", () => {
    expect(readCameraFromParam()).toBeNull();
  });

  it("reads the Sun side", () => {
    history.replaceState(null, "", "/?cameraFrom=sun");
    expect(readCameraFromParam()).toEqual({ direction: "sun" });
  });

  it("reads an elevation and azimuth offset in degrees", () => {
    history.replaceState(null, "", "/?cameraFrom=sun:20,-30");
    expect(readCameraFromParam()).toEqual({ direction: "sun", elevationDeg: 20, azimuthDeg: -30 });
    history.replaceState(null, "", "/?cameraFrom=sun:-90,0.5");
    expect(readCameraFromParam()).toEqual({ direction: "sun", elevationDeg: -90, azimuthDeg: 0.5 });
  });

  it("reads a direction in the display frame", () => {
    history.replaceState(null, "", "/?cameraFrom=dir:-1,0.6,0.3");
    expect(readCameraFromParam()).toEqual({ direction: [-1, 0.6, 0.3] });
  });

  it("refuses values it cannot use, with a warning", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    for (const raw of [
      "dir:",
      "dir:1,0",
      "dir:0,0,0",
      "dir:1,x,0",
      "dir:1,,0",
      "dir:1,2,3,4",
      "dir",
      "",
      "Sun",
      "earth",
      "sun:",
      "sun:10",
      "sun:10,",
      "sun:10,x",
      "sun:91,0",
      "sun:1,2,3",
    ]) {
      history.replaceState(null, "", `/?cameraFrom=${encodeURIComponent(raw)}`);
      expect(readCameraFromParam(), raw).toBeNull();
    }
    expect(warn).toHaveBeenCalledTimes(16);
  });
});

describe("readSatModelParam", () => {
  const url = "http://127.0.0.1:8772/model.glb";
  const q = (extra: string) => `/?satModel=${encodeURIComponent(url)}${extra}`;

  beforeEach(() => {
    history.replaceState(null, "", "/");
    vi.restoreAllMocks();
  });

  it("returns null without satModel", () => {
    expect(readSatModelParam()).toBeNull();
    history.replaceState(null, "", "/?satModel=");
    expect(readSatModelParam()).toBeNull();
  });

  it("sizes a model by its native span, drawn at the default display span", () => {
    history.replaceState(null, "", q("&satModelNativeSpan=1200&satModelSpanKm=0.0012"));
    const param = readSatModelParam();
    expect(param).not.toBeNull();
    expect(param?.satId).toBeNull();
    expect((param!.model as SatelliteModelSpec).url).toBe(url);
    expect((param!.model as SatelliteModelSpec).nativeSpan).toBe(1200);
    expect(param?.model.spanKm).toBe(0.0012);
    expect(param?.model.rotation).toEqual([0, 0, 0]);
    // Drawn span = scale × native span.
    expect((resolveModelChoice(param!.model) as SatelliteModelConfig).scale * 1200).toBeCloseTo(
      DEFAULT_MODEL_DISPLAY_SPAN,
      12,
    );
  });

  it("takes an explicit scale", () => {
    history.replaceState(null, "", q("&satModelNativeSpan=500&satModelScale=0.00002"));
    const param = readSatModelParam();
    expect(param?.model.scale).toBe(0.00002);
    expect((param!.model as SatelliteModelSpec).nativeSpan).toBe(500);
    expect(param?.model).not.toHaveProperty("spanKm");
  });

  it("names the satellite it draws", () => {
    history.replaceState(null, "", q("&satModelNativeSpan=1&satModelFor=leo"));
    expect(readSatModelParam()?.satId).toBe("leo");
  });

  it("draws the model for every satellite when it names none", () => {
    const param = { satId: null, model: { url, nativeSpan: 1 }, clips: [], jointClips: [] };
    expect(satModelFor(param, "leo")).toBe(param);
    expect(satModelFor(param, "iss")).toBe(param);
  });

  it("leaves the other satellites alone when it names one", () => {
    const param = { satId: "leo", model: { url, nativeSpan: 1 }, clips: [], jointClips: [] };
    expect(satModelFor(param, "leo")).toBe(param);
    expect(satModelFor(param, "iss")).toBeNull();
    expect(satModelFor(null, "leo")).toBeNull();
  });

  it("takes a built-in model by name, sized by the viewer", () => {
    history.replaceState(null, "", "/?satModel=iss&satModelFor=leo&satModelRotation=0,90,0");
    expect(readSatModelParam()).toEqual({
      satId: "leo",
      model: { builtIn: "iss", rotation: [0, Math.PI / 2, 0] },
      clips: [],
      jointClips: [],
    });
  });

  it("reads anything but a built-in name as a URL", () => {
    history.replaceState(null, "", "/?satModel=./iss&satModelNativeSpan=2");
    expect(readSatModelParam()?.model).toMatchObject({ url: "./iss", nativeSpan: 2 });
  });

  it("refuses a native span for a built-in model, which has its own", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    history.replaceState(null, "", "/?satModel=iss&satModelNativeSpan=2");
    expect(readSatModelParam()).toBeNull();
    expect(warn).toHaveBeenCalled();
  });

  it("reads the rotation in degrees", () => {
    history.replaceState(null, "", q("&satModelNativeSpan=1&satModelRotation=-90,0,180"));
    const rotation = readSatModelParam()?.model.rotation ?? [];
    expect(rotation).toHaveLength(3);
    expect(rotation[0]).toBeCloseTo(-Math.PI / 2, 12);
    expect(rotation[1]).toBe(0);
    expect(rotation[2]).toBeCloseTo(Math.PI, 12);
  });

  it("gives a model that can be drawn for every rotation it accepts", () => {
    history.replaceState(null, "", q("&satModelNativeSpan=1&satModelRotation=1e308,0,0"));
    expect(() => resolveModelChoice(readSatModelParam()!.model)).not.toThrow();
  });

  it("reads when the model's animation clips play", () => {
    expect(readSatModelParam()?.clips ?? []).toEqual([]);
    history.replaceState(
      null,
      "",
      q(
        "&satModelNativeSpan=1&satModelClip=Deploy,600,30" +
          `&satModelClip=${encodeURIComponent("Array.001, +Y,-60.5,1e2")}`,
      ),
    );
    expect(readSatModelParam()?.clips).toEqual([
      { clip: "Deploy", startSec: 600, durationSec: 30 },
      { clip: "Array.001, +Y", startSec: -60.5, durationSec: 100 },
    ]);
  });

  it("reads which clip shows which joint, between two angles", () => {
    history.replaceState(
      null,
      "",
      q(
        "&satModelNativeSpan=1&satModelJoint=Deploy,wing_hinge,0,90" +
          `&satModelJoint=${encodeURIComponent("Array.001, +Y,boom hinge,45,-135")}`,
      ),
    );
    expect(readSatModelParam()?.jointClips).toEqual([
      { clip: "Deploy", joint: "wing_hinge", fromRad: 0, toRad: Math.PI / 2 },
      { clip: "Array.001, +Y", joint: "boom hinge", fromRad: Math.PI / 4, toRad: -0.75 * Math.PI },
    ]);
  });

  it("refuses values it cannot use, rather than guessing a size or orientation", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    for (const extra of [
      "", // nothing to size the model by
      "&satModelScale=0.00002", // a scale alone leaves the attitude view nothing to size by
      "&satModelNativeSpan=0",
      "&satModelNativeSpan=abc",
      "&satModelNativeSpan=1e-320", // nothing finite scales it to a drawn size
      "&satModelNativeSpan=",
      "&satModelNativeSpan=1&satModelScale=-1",
      "&satModelNativeSpan=1&satModelSpanKm=Infinity",
      "&satModelNativeSpan=1&satModelRotation=90,0",
      "&satModelNativeSpan=1&satModelRotation=90,,0",
      "&satModelNativeSpan=1&satModelRotation=90,x,0",
      "&satModelNativeSpan=1&satModelClip=Deploy",
      "&satModelNativeSpan=1&satModelClip=Deploy,600",
      "&satModelNativeSpan=1&satModelClip=,600,30",
      "&satModelNativeSpan=1&satModelClip=Deploy,,30",
      "&satModelNativeSpan=1&satModelClip=Deploy,600,0",
      "&satModelNativeSpan=1&satModelClip=Deploy,NaN,30",
      "&satModelNativeSpan=1&satModelClip=Deploy,0,30&satModelClip=Deploy,60,30",
      "&satModelNativeSpan=1&satModelJoint=Deploy,hinge,90",
      "&satModelNativeSpan=1&satModelJoint=Deploy,hinge,,90",
      "&satModelNativeSpan=1&satModelJoint=Deploy,hinge,90,90",
      "&satModelNativeSpan=1&satModelJoint=Deploy,hinge,0,x",
      "&satModelNativeSpan=1&satModelJoint=Deploy,a,0,90&satModelJoint=Deploy,b,0,90",
    ]) {
      history.replaceState(null, "", q(extra));
      expect(readSatModelParam(), extra).toBeNull();
    }
    expect(warn).toHaveBeenCalled();
  });
});
