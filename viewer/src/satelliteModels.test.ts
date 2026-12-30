import { afterEach, describe, expect, it, vi } from "vitest";
import {
  computeTrueModelScale,
  DEFAULT_MODEL_DISPLAY_SPAN,
  getSatelliteModelConfig,
  reportSatelliteModelFailure,
  resolveModelSpec,
  type SatelliteModelConfig,
} from "./satelliteModels.js";

const EARTH_RADIUS_KM = 6378.137;

describe("getSatelliteModelConfig", () => {
  it("returns ISS config by id", () => {
    const config = getSatelliteModelConfig("iss");
    expect(config).not.toBeNull();
    expect(config!.physicalSpanKm).toBe(0.109);
  });

  it("returns ISS config by name pattern", () => {
    const config = getSatelliteModelConfig("25544", "ISS (ZARYA)");
    expect(config).not.toBeNull();
    expect(config!.physicalSpanKm).toBe(0.109);
  });

  it("returns null for unknown satellite", () => {
    expect(getSatelliteModelConfig("unknown")).toBeNull();
    expect(getSatelliteModelConfig("12345", "NOAA 19")).toBeNull();
  });
});

describe("computeTrueModelScale", () => {
  it("returns null when nativeSpanUnits is not set", () => {
    const config = {
      modelUrl: "test.glb",
      scale: 0.001,
      rotation: [0, 0, 0] as [number, number, number],
    };
    expect(computeTrueModelScale(config, EARTH_RADIUS_KM)).toBeNull();
  });

  it("returns null when nativeSpanUnits is zero", () => {
    const config = {
      modelUrl: "test.glb",
      scale: 0.001,
      rotation: [0, 0, 0] as [number, number, number],
      nativeSpanUnits: 0,
    };
    expect(computeTrueModelScale(config, EARTH_RADIUS_KM)).toBeNull();
  });

  it("computes correct true scale for ISS with Earth", () => {
    const config = getSatelliteModelConfig("iss")!;
    const trueScale = computeTrueModelScale(config, EARTH_RADIUS_KM)!;
    expect(trueScale).not.toBeNull();

    // At true scale, model span × trueScale should equal physical span in scene units
    // physicalSpanKm / centralBodyRadius = desired span in scene units
    const expectedSpanSceneUnits = 0.109 / EARTH_RADIUS_KM; // ~1.709e-5
    const actualSpanSceneUnits = config.nativeSpanUnits! * trueScale;
    expect(actualSpanSceneUnits).toBeCloseTo(expectedSpanSceneUnits, 10);
  });

  it("ISS true scale is much smaller than exaggerated scale", () => {
    const config = getSatelliteModelConfig("iss")!;
    const trueScale = computeTrueModelScale(config, EARTH_RADIUS_KM)!;
    // Exaggerated scale = 0.0003, true scale should be ~1.5e-7
    // Ratio (exaggeration factor) should be ~1966
    expect(config.scale / trueScale).toBeGreaterThan(1000);
    expect(config.scale / trueScale).toBeLessThan(3000);
  });

  it("true scale gives physically correct size ratio to Earth", () => {
    const config = getSatelliteModelConfig("iss")!;
    const trueScale = computeTrueModelScale(config, EARTH_RADIUS_KM)!;

    // ISS physical span = 109 m. Earth diameter = 12756.274 km = 12,756,274 m
    // Ratio: 109 / 12,756,274 ≈ 8.54e-6
    const physicalRatio = 109 / (EARTH_RADIUS_KM * 2 * 1000);

    // In scene units: satellite span = nativeSpanUnits * trueScale
    // Earth diameter = 2.0 (Earth radius = 1.0 in scene units)
    const sceneRatio = (config.nativeSpanUnits! * trueScale) / 2.0;

    expect(sceneRatio).toBeCloseTo(physicalRatio, 8);
  });

  it("scales inversely with central body radius", () => {
    const config = getSatelliteModelConfig("iss")!;
    const scaleEarth = computeTrueModelScale(config, EARTH_RADIUS_KM)!;
    const scaleMars = computeTrueModelScale(config, 3396.2)!;

    // Larger body radius → smaller true scale (satellite is smaller relative to body)
    expect(scaleEarth).toBeLessThan(scaleMars);
    expect(scaleEarth / scaleMars).toBeCloseTo(3396.2 / EARTH_RADIUS_KM, 5);
  });
});

describe("a model the caller supplies", () => {
  const config: SatelliteModelConfig = {
    modelUrl: "http://127.0.0.1:8772/model.glb",
    scale: 0.00003,
    rotation: [0, 0, 0],
    nativeSpanUnits: 1000,
  };

  it("draws a satellite the viewer has no model of", () => {
    expect(getSatelliteModelConfig("leo", null, config)).toBe(config);
    expect(getSatelliteModelConfig("12345", "NOAA 19", config)).toBe(config);
  });

  it("takes precedence over the built-in models, found by id or by name", () => {
    expect(getSatelliteModelConfig("iss", null, config)).toBe(config);
    expect(getSatelliteModelConfig("25544", "ISS (ZARYA)", config)).toBe(config);
  });

  it("leaves the built-in lookup as it is when there is none", () => {
    expect(getSatelliteModelConfig("leo", null, null)).toBeNull();
    expect(getSatelliteModelConfig("iss", null, null)?.physicalSpanKm).toBe(0.109);
    expect(getSatelliteModelConfig("iss", null, undefined)?.physicalSpanKm).toBe(0.109);
  });
});

describe("resolveModelSpec", () => {
  const url = "model.glb";

  it("draws a model of any units at the default display span", () => {
    for (const nativeSpan of [0.0012, 1.2, 1200]) {
      const config = resolveModelSpec({ url, nativeSpan });
      expect(config.scale * nativeSpan).toBeCloseTo(DEFAULT_MODEL_DISPLAY_SPAN, 12);
      expect(config.rotation).toEqual([0, 0, 0]);
    }
  });

  it("passes what is given through", () => {
    const rotation: [number, number, number] = [0.1, 0.2, 0.3];
    expect(resolveModelSpec({ url, nativeSpan: 5, spanKm: 0.002, scale: 0.01, rotation })).toEqual({
      modelUrl: url,
      nativeSpanUnits: 5,
      physicalSpanKm: 0.002,
      scale: 0.01,
      rotation,
    });
  });

  it.each([
    ["nativeSpan", { nativeSpan: 0 }],
    ["nativeSpan", { nativeSpan: Number.NaN }],
    ["nativeSpan", { nativeSpan: undefined as unknown as number }],
    ["spanKm", { nativeSpan: 1, spanKm: -1 }],
    ["scale", { nativeSpan: 1, scale: Number.POSITIVE_INFINITY }],
    ["nativeSpan", { nativeSpan: 1e-310 }],
    ["nativeSpan", { nativeSpan: 1e200, scale: 1e200 }],
    ["rotation", { nativeSpan: 1, rotation: [0, Number.NaN, 0] as [number, number, number] }],
    // biome-ignore lint/suspicious/noSparseArray: the hole is the input under test.
    ["rotation", { nativeSpan: 1, rotation: [0, , 0] as unknown as [number, number, number] }],
  ])("throws naming %s for %o", (name, rest) => {
    expect(() => resolveModelSpec({ url, ...rest })).toThrow(name);
  });
});

describe("reportSatelliteModelFailure", () => {
  afterEach(() => vi.restoreAllMocks());

  it("makes the lookup answer no model, and reports each URL once", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const config: SatelliteModelConfig = {
      modelUrl: "http://127.0.0.1:8772/unreachable.glb",
      scale: 0.00003,
      rotation: [0, 0, 0],
      nativeSpanUnits: 1000,
    };
    expect(getSatelliteModelConfig("leo", null, config)).toBe(config);

    reportSatelliteModelFailure(config.modelUrl, new Error("404"));
    reportSatelliteModelFailure(config.modelUrl, new Error("404"));
    expect(getSatelliteModelConfig("leo", null, config)).toBeNull();
    expect(warn).toHaveBeenCalledTimes(1);
    // Other models are unaffected.
    expect(getSatelliteModelConfig("iss")?.physicalSpanKm).toBe(0.109);
  });
});
