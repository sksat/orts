/**
 * Derive the orbital quantities a recorded file does not carry.
 *
 * A `.rrd` gives position and velocity, and a CSV the Keplerian elements as
 * well; the scalar quantities the charts plot have to be computed from the
 * state. The WebSocket source gets them from the server, so this is the file
 * sources' half of the same job.
 *
 * The arithmetic lives in `arika-wasm` (`orbit_derived_batch`), which calls the
 * same `KeplerianElements::from_state_vector` the CLI writes into CSV.
 */

import { TORQUE_CHART_METRICS } from "../chartMetrics.js";
import type { OrbitPoint } from "../orbit.js";
import { orbit_derived_batch } from "../wasm/arikaInit.js";
import type { CentralBody } from "./centralBody.js";
import type { RrdPointOut } from "./rrdParseLogic.js";

/** The state vector the batch reads. */
type State = Pick<OrbitPoint, "x" | "y" | "z" | "vx" | "vy" | "vz">;

/** Values `orbit_derived_batch` returns per state. */
export const ORBIT_DERIVED_STRIDE = 10;

/** Flatten points into the `[x,y,z,vx,vy,vz, ...]` layout the batch takes. */
export function packStates(points: readonly State[]): Float64Array {
  const out = new Float64Array(points.length * 6);
  for (let i = 0; i < points.length; i++) {
    const p = points[i];
    const o = i * 6;
    out[o] = p.x;
    out[o + 1] = p.y;
    out[o + 2] = p.z;
    out[o + 3] = p.vx;
    out[o + 4] = p.vy;
    out[o + 5] = p.vz;
  }
  return out;
}

/**
 * Run the batch over `points`, which `arika-wasm` must be loaded for.
 *
 * Where it cannot run, every value comes back `NaN`: the points keep their
 * state vectors and the charts show a gap, where dropping them would lose the
 * trajectory as well.
 */
export function deriveOrbit(points: readonly State[], body: CentralBody): Float64Array {
  try {
    return orbit_derived_batch(packStates(points), body.mu, body.bodyRadius);
  } catch (e) {
    console.warn("could not derive orbital values:", e);
    return new Float64Array(points.length * ORBIT_DERIVED_STRIDE).fill(Number.NaN);
  }
}

/**
 * Add the chart scalars to points that already hold their Keplerian elements,
 * which stay as the file wrote them.
 */
export function withChartScalars(points: readonly OrbitPoint[], body: CentralBody): OrbitPoint[] {
  const derived = deriveOrbit(points, body);
  return points.map((p, i) => ({ ...p, ...chartScalars(derived, i) }));
}

/** The four values of the `i`th state the charts plot beside the elements. */
function chartScalars(derived: Float64Array | readonly number[], i: number) {
  const o = i * ORBIT_DERIVED_STRIDE;
  return {
    altitude: derived[o + 6],
    specific_energy: derived[o + 7],
    angular_momentum: derived[o + 8],
    velocity_mag: derived[o + 9],
  };
}

/**
 * Build `OrbitPoint`s from decoded states and the batch's output.
 *
 * `derived` is the flat result of `orbit_derived_batch` over the same points in
 * the same order. A state with no orbital plane comes back as `NaN`s and is
 * carried through as such, because zero is a real reading — a circular
 * equatorial orbit at the body's surface — and cannot double as "no value".
 */
export function toOrbitPoints(
  points: readonly RrdPointOut[],
  derived: Float64Array | readonly number[],
): OrbitPoint[] {
  if (derived.length !== points.length * ORBIT_DERIVED_STRIDE) {
    throw new Error(
      `orbit-derived batch returned ${derived.length} values for ${points.length} points ` +
        `(expected ${points.length * ORBIT_DERIVED_STRIDE})`,
    );
  }
  return points.map((p, i) => {
    const o = i * ORBIT_DERIVED_STRIDE;
    return {
      t: p.t,
      x: p.x,
      y: p.y,
      z: p.z,
      vx: p.vx,
      vy: p.vy,
      vz: p.vz,
      entityPath: p.entityPath ?? undefined,
      a: derived[o],
      e: derived[o + 1],
      inc: derived[o + 2],
      raan: derived[o + 3],
      omega: derived[o + 4],
      nu: derived[o + 5],
      ...chartScalars(derived, i),
      qw: p.qw,
      qx: p.qx,
      qy: p.qy,
      qz: p.qz,
      wx: p.wx,
      wy: p.wy,
      wz: p.wz,
      // The decoded row's torque columns, which are named as the charts name
      // them. A row is rebuilt here, so leaving them out drops the values
      // between the decoder and the chart.
      ...Object.fromEntries(
        TORQUE_CHART_METRICS.map((metric) => [metric, p[metric as `torque_${string}`]]).filter(
          ([, v]) => v !== undefined,
        ),
      ),
      forces: p.forces,
      joints: p.joints,
      mechanisms: p.mechanisms,
    };
  });
}
