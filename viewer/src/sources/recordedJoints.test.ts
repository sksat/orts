import { describe, expect, it } from "vitest";
import { ORBIT_DERIVED_STRIDE, toOrbitPoints } from "./orbitDerived.js";
import { parseDataLineWithColumns, parseHeaderLine } from "./parseCSVLine.js";
import { recordedName } from "./recordedJoints.js";
import { rowToPoint } from "./rrdParseLogic.js";

describe("recordedName", () => {
  // What `encoded` in `orts/src/record/components.rs` writes for each name.
  it.each([
    ["sap_py_hinge", "sap_py_hinge"],
    ["_x2BY_x2Ehinge", "+Y.hinge"],
    ["sap_x20_x2By", "sap +y"],
    ["_x5Fsap", "_sap"],
    ["_x5F", "_"],
    ["_", ""],
    ["a_x5Fx2B", "a_x2B"],
    ["_xE5_xA4_xAA_xE9_x99_xBD", "太陽"],
  ])("%s is of %s", (column, name) => {
    expect(recordedName(column)).toBe(name);
  });

  it("keeps a name that the recorder did not write", () => {
    expect(recordedName("sap_xFF")).toBe("sap_xFF");
  });
});

const joints = [{ name: "+Y.hinge", rotation_rad: 0.6 }];
const mechanisms = [
  { name: "sap_py", faulted: false },
  { name: "sap_my", faulted: true },
];

describe("the joints and the mechanisms of a recording", () => {
  it("are read from a CSV, where a satellite has them", () => {
    const columns = parseHeaderLine(
      "# entity,t[s],x[km],y[km],z[km],joint._x2BY_x2Ehinge.rotation_rad,mechanism.sap_py.faulted,mechanism.sap_my.faulted",
    );
    const at = (cells: string) => {
      const point = columns && parseDataLineWithColumns(`a,0,7000,0,0,${cells}`, columns);
      return { joints: point?.joints, mechanisms: point?.mechanisms };
    };
    expect(at("0.6000000000,0.0000000000,1.0000000000")).toEqual({ joints, mechanisms });
    expect(at(",,")).toEqual({ joints: undefined, mechanisms: undefined });
    for (const angle of ["NaN", "inf"]) expect(at(`${angle},,`).joints).toBeUndefined();
    // Neither of the two values the recorder writes.
    expect(at("0,0.5,1").mechanisms).toEqual([mechanisms[1]]);
  });

  it("are read from a decoded .rrd row, and reach the point the viewer draws", () => {
    const row = { t: 0, x: 7000, y: 0, z: 0, vx: 0, vy: 7.5, vz: 0, entity_path: "a" };
    const read = rowToPoint({
      ...row,
      joints: [{ column: "_x2BY_x2Ehinge", rotation_rad: 0.6 }],
      mechanisms: [
        { column: "sap_py", faulted: false },
        { column: "sap_my", faulted: true },
      ],
    });
    expect(read).toMatchObject({ joints, mechanisms });
    const derived = new Array(ORBIT_DERIVED_STRIDE).fill(0);
    expect(toOrbitPoints([read], derived)[0]).toMatchObject({ joints, mechanisms });

    const without = rowToPoint({ ...row, joints: [], mechanisms: [] });
    expect(without).not.toHaveProperty("joints");
    expect(without).not.toHaveProperty("mechanisms");
  });
});
