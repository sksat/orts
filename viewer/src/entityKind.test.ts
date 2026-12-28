import { describe, expect, it } from "vitest";
import { celestialBodyId, entityKind } from "./entityKind.js";

describe("entityKind", () => {
  it("reads satellites under /world/sat", () => {
    expect(entityKind("/world/sat/iss").type).toBe("satellite");
    expect(entityKind("/world/sat/artemis1/outbound").type).toBe("satellite");
  });

  it("names a body by the segment after celestial_body", () => {
    expect(celestialBodyId("/world/celestial_body/moon")).toBe("moon");
    expect(celestialBodyId("/world/celestial_body/moon/outbound")).toBe("moon");
  });

  it("knows a body the viewer has no definition for", () => {
    expect(celestialBodyId("/world/celestial_body/phobos")).toBe("phobos");
  });

  it("takes everything else under /world as a bare trajectory", () => {
    for (const id of [
      "/world/ref/artemis1/outbound",
      "/world/analysis/error_km/outbound",
      "/world/saturn",
      "/world/moon",
      "/world/sat",
      "/world/celestial_body",
    ]) {
      expect(entityKind(id).type, id).toBe("trajectory");
    }
  });

  it("takes an id outside /world as a satellite", () => {
    for (const id of ["iss", "default", "sat/a"]) {
      expect(entityKind(id).type, id).toBe("satellite");
    }
  });
});
