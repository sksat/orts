import { describe, expect, it, vi } from "vitest";
import { parseDataLineWithColumns, parseHeaderLine } from "./parseCSVLine.js";
import { recordedForces, recordedPanels } from "./recordedForces.js";
import { rowToPoint } from "./rrdParseLogic.js";

const force = (n: number): [number, number, number] => [n, 0, 0];
const load = (model: string, n: number) => ({ model, force: force(n), panels: [] });

describe("recordedForces", () => {
  it("adds up the models that compute one force, two of a name included", () => {
    expect(
      recordedForces([
        load("zonal_gravity", 9),
        load("panel_srp", 1),
        load("panel_drag", 2),
        load("panel_drag.2", 3),
      ]),
    ).toEqual([
      { kind: "drag", force: force(5), panels: [] },
      { kind: "srp", force: force(1), panels: [] },
    ]);
  });

  it("tells a satellite without them from a recording that does not say", () => {
    expect(recordedForces([load("zonal_gravity", 9)])).toEqual([]);
    expect(recordedForces([])).toBeUndefined();
  });
});

describe("the force columns", () => {
  const drag = { kind: "drag", force: [-1e-4, 2e-5, 0], panels: [] };

  it("are read from a CSV, for the satellite that has values in them", () => {
    const header = parseHeaderLine(
      "# entity,t[s],x[km],y[km],z[km],panel_drag.force_body_x_N,panel_drag.force_body_y_N," +
        "panel_drag.force_body_z_N,panel_drag.torque_body_x_Nm",
    );
    if (!header) throw new Error("the header must parse");
    const at = (cells: string) => parseDataLineWithColumns(`a,10,7000,0,0,${cells}`, header);
    expect(at("-1.000000000e-4,2.000000000e-5,0.000000000e0,5")?.forces).toEqual([drag]);
    expect(at(",,,")).not.toHaveProperty("forces");
    expect(at("1,2,,")).not.toHaveProperty("forces");
  });

  it("say the force on each panel that has one, under any index", () => {
    const vector = (key: string, unit: string) =>
      ["x", "y", "z"].map((axis) => `${key}_body_${axis}_${unit}`);
    const model = "panel_drag.2";
    const names = [
      ...vector(`${model}.force`, "N"),
      ...[1, 10].flatMap((i) => [
        ...vector(`${model}.panel.${i}.force`, "N"),
        ...vector(`${model}.panel.${i}.point`, "m"),
      ]),
    ];
    const header = parseHeaderLine(`# entity,t[s],x[km],y[km],z[km],${names.join(",")}`);
    if (!header) throw new Error("the header must parse");
    const at = (cells: string) => parseDataLineWithColumns(`a,10,7000,0,0,${cells}`, header);
    const [near, far] = [
      { panel: 1, model, force: [1, 0, 0], point: [0, 1, 0] },
      { panel: 10, model, force: [2, 0, 0], point: [0, 0, 3] },
    ];
    expect(at("3,0,0,1,0,0,0,1,0,2,0,0,0,0,3")?.forces?.[0].panels).toEqual([near, far]);
    expect(at("2,0,0,,,,,,,2,0,0,0,0,3")?.forces?.[0].panels).toEqual([far]);
    expect(at("0,0,0,,,,,,,,,,,,")?.forces?.[0].panels).toEqual([]);
  });

  it("are read from a decoded .rrd row", () => {
    const row = { t: 0, x: 7000, y: 0, z: 0, vx: 0, vy: 7.5, vz: 0, entity_path: "a" };
    expect(
      rowToPoint({ ...row, forces: [{ model: "panel_drag", force: [-1e-4, 2e-5, 0], panels: [] }] })
        .forces,
    ).toEqual([drag]);
    expect(rowToPoint({ ...row, forces: [] })).not.toHaveProperty("forces");
    expect(rowToPoint(row)).not.toHaveProperty("forces");
  });
});

describe("recordedPanels", () => {
  const plate = {
    center_m: [1, 0, 0],
    normal: [1, 0, 0],
    area_m2: 2,
    corners_m: [
      [1, 1, 1],
      [1, -1, 1],
      [1, -1, -1],
    ],
  };
  const disc = { center_m: [0, 1, 0], normal: [0, 1, 0], area_m2: 1 };

  it("gives each satellite its own", () => {
    const panels = recordedPanels(
      JSON.stringify([
        { entity: "/world/sat/a", panels: [plate, disc] },
        { entity: "/world/sat/b", panels: [disc] },
      ]),
    );
    expect(panels.get("/world/sat/a")).toEqual([
      { center: [1, 0, 0], normal: [1, 0, 0], area: 2, corners: plate.corners_m },
      { center: [0, 1, 0], normal: [0, 1, 0], area: 1, corners: undefined },
    ]);
    expect(panels.get("/world/sat/b")).toHaveLength(1);
  });

  it("leaves out what it cannot read", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(recordedPanels(undefined).size).toBe(0);
    expect(recordedPanels("[{").size).toBe(0);
    expect(warn).toHaveBeenCalledOnce();
    warn.mockRestore();
    for (const broken of [
      null,
      { ...disc, center_m: [0, 1] },
      { ...disc, area_m2: null },
      { ...disc, corners_m: [[0, 0, 0]] },
    ]) {
      const json = JSON.stringify([
        { entity: "a", panels: [disc, broken] },
        { entity: "b", panels: [disc] },
        null,
      ]);
      expect([...recordedPanels(json).keys()]).toEqual(["b"]);
    }
  });
});
