import { describe, expect, it } from "vitest";
import type { SatelliteInfo, SimInfo } from "./hooks/useWebSocket.js";
import { deriveSimInfo } from "./simInfoDerived.js";

const sat = (over: Partial<SatelliteInfo> & { id: string }): SatelliteInfo => ({
  name: null,
  altitude: 0,
  period: 0,
  perturbations: [],
  shape: null,
  ...over,
});

const simInfo = (over: Partial<SimInfo>): SimInfo => ({
  mu: 0,
  dt: 1,
  output_interval: 1,
  stream_interval: 1,
  central_body: "earth",
  central_body_radius: 6378.137,
  epoch_jd: null,
  satellites: [],
  ...over,
});

describe("deriveSimInfo", () => {
  it("returns app defaults when simInfo is null", () => {
    expect(deriveSimInfo(null)).toEqual({
      centralBody: "earth",
      centralBodyRadius: 6378.137,
      epochJd: undefined,
      satelliteNames: undefined,
      activePerturbations: [],
      activeTorqueModels: [],
    });
  });

  it("shows the idle body until a source names its own", () => {
    const mars = { id: "mars", radiusKm: 3396.19 };
    const idle = deriveSimInfo(null, mars);
    expect(idle.centralBody).toBe("mars");
    expect(idle.centralBodyRadius).toBe(3396.19);

    const info = simInfo({ central_body: "moon", central_body_radius: 1737.4 });
    const live = deriveSimInfo(info, mars);
    expect(live.centralBody).toBe("moon");
    expect(live.centralBodyRadius).toBe(1737.4);
  });

  // A live run evaluates every model it names, so its torques are available
  // too. A file source reports the torques it decoded separately, because it
  // has no accelerations to go with them — reporting them as perturbations
  // would turn on acceleration charts whose values do not exist.
  it("takes torque models from perturbations and from the file's own list", () => {
    const live = deriveSimInfo(
      simInfo({
        satellites: [
          {
            id: "sat-a",
            name: "sat-a",
            altitude: 400,
            period: 5500,
            perturbations: ["gravity", "panel_srp"],
            shape: null,
          },
        ],
      }),
    );
    expect(live.activeTorqueModels).toEqual(["gravity", "panel_srp"]);

    const fromFile = deriveSimInfo({
      ...simInfo({
        satellites: [
          {
            id: "sat-a",
            name: "sat-a",
            altitude: 400,
            period: 5500,
            perturbations: [],
            shape: null,
          },
        ],
      }),
      torqueModels: { "sat-a": ["panel_drag"] },
    });
    expect(fromFile.activeTorqueModels).toEqual(["panel_drag"]);
    expect(fromFile.activePerturbations).toEqual([]);
  });

  it("maps each satellite id to its name (null names preserved)", () => {
    const d = deriveSimInfo(
      simInfo({
        satellites: [sat({ id: "a", name: "Alpha" }), sat({ id: "b", name: null })],
      }),
    );
    expect(d.satelliteNames).toEqual(
      new Map([
        ["a", "Alpha"],
        ["b", null],
      ]),
    );
  });

  it("unions perturbation names across satellites, de-duplicated", () => {
    const d = deriveSimInfo(
      simInfo({
        satellites: [
          sat({ id: "a", perturbations: ["drag", "srp"] }),
          sat({ id: "b", perturbations: ["srp", "j2"] }),
        ],
      }),
    );
    expect(new Set(d.activePerturbations)).toEqual(new Set(["drag", "srp", "j2"]));
    expect(d.activePerturbations).toHaveLength(3);
  });

  it("passes through central body, radius and epoch (null epoch → undefined)", () => {
    const withEpoch = deriveSimInfo(
      simInfo({ central_body: "mars", central_body_radius: 3389.5, epoch_jd: 2451545.0 }),
    );
    expect(withEpoch.centralBody).toBe("mars");
    expect(withEpoch.centralBodyRadius).toBe(3389.5);
    expect(withEpoch.epochJd).toBe(2451545.0);

    expect(deriveSimInfo(simInfo({ epoch_jd: null })).epochJd).toBeUndefined();
  });

  it("returns an empty perturbation list (not undefined) for a satellite-less sim", () => {
    expect(deriveSimInfo(simInfo({ satellites: [] })).activePerturbations).toEqual([]);
  });
});
