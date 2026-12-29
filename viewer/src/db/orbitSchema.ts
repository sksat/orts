import type { TableSchema } from "@sksat/uneri";
import { TORQUE_CHART_METRICS } from "../chartMetrics.js";
import { type OrbitPoint, torqueComponent } from "../orbit.js";

const MU_EARTH = 398600.4418;
const RADIUS_EARTH = 6378.137;

/**
 * `sql`, or a gap where the source recorded no velocity: it reaches the table as
 * exactly zero, which no satellite's velocity is, and `orbit_derived_one`
 * (arika-wasm) gives no value for it either.
 */
const needsVelocity = (sql: string): string =>
  `CASE WHEN vx = 0 AND vy = 0 AND vz = 0 THEN 'NaN'::DOUBLE ELSE ${sql} END`;

export function createOrbitSchema(
  mu: number = MU_EARTH,
  bodyRadius: number = RADIUS_EARTH,
): TableSchema<OrbitPoint> {
  return {
    tableName: "orbit_points",
    columns: [
      { name: "t", type: "DOUBLE" },
      { name: "x", type: "DOUBLE" },
      { name: "y", type: "DOUBLE" },
      { name: "z", type: "DOUBLE" },
      { name: "vx", type: "DOUBLE" },
      { name: "vy", type: "DOUBLE" },
      { name: "vz", type: "DOUBLE" },
      { name: "a", type: "DOUBLE" },
      { name: "e", type: "DOUBLE" },
      { name: "inc", type: "DOUBLE" },
      { name: "raan", type: "DOUBLE" },
      { name: "omega", type: "DOUBLE" },
      { name: "nu", type: "DOUBLE" },
      { name: "accel_gravity", type: "DOUBLE" },
      { name: "accel_drag", type: "DOUBLE" },
      { name: "accel_srp", type: "DOUBLE" },
      { name: "accel_third_body_sun", type: "DOUBLE" },
      { name: "accel_third_body_moon", type: "DOUBLE" },
      { name: "qw", type: "DOUBLE" },
      { name: "qx", type: "DOUBLE" },
      { name: "qy", type: "DOUBLE" },
      { name: "qz", type: "DOUBLE" },
      { name: "wx", type: "DOUBLE" },
      { name: "wy", type: "DOUBLE" },
      { name: "wz", type: "DOUBLE" },
      ...TORQUE_CHART_METRICS.map((metric) => ({ name: metric, type: "DOUBLE" as const })),
    ],
    derived: [
      // Pass-through: expose base columns for charting
      // (buildDerivedQuery only SELECTs derived columns, not base columns)
      { name: "a", sql: "a", unit: "km" },
      { name: "e", sql: "e", unit: "-" },
      {
        name: "altitude",
        sql: `sqrt(x*x + y*y + z*z) - ${bodyRadius}`,
        unit: "km",
      },
      {
        name: "energy",
        sql: needsVelocity(`(vx*vx + vy*vy + vz*vz)/2.0 - ${mu} / sqrt(x*x + y*y + z*z)`),
        unit: "km^2/s^2",
      },
      {
        name: "angular_momentum",
        sql: needsVelocity(
          `sqrt(power(y*vz - z*vy, 2) + power(z*vx - x*vz, 2) + power(x*vy - y*vx, 2))`,
        ),
        unit: "km^2/s",
      },
      {
        name: "velocity",
        sql: needsVelocity(`sqrt(vx*vx + vy*vy + vz*vz)`),
        unit: "km/s",
      },
      {
        name: "inc_deg",
        sql: `inc * 180.0 / 3.141592653589793`,
        unit: "deg",
      },
      {
        name: "raan_deg",
        sql: `raan * 180.0 / 3.141592653589793`,
        unit: "deg",
      },
      {
        name: "omega_deg",
        sql: `omega * 180.0 / 3.141592653589793`,
        unit: "deg",
      },
      {
        name: "nu_deg",
        sql: `nu * 180.0 / 3.141592653589793`,
        unit: "deg",
      },
      // Acceleration pass-through columns
      { name: "accel_gravity", sql: "accel_gravity", unit: "km/s²" },
      { name: "accel_drag", sql: "accel_drag", unit: "km/s²" },
      { name: "accel_srp", sql: "accel_srp", unit: "km/s²" },
      { name: "accel_third_body_sun", sql: "accel_third_body_sun", unit: "km/s²" },
      { name: "accel_third_body_moon", sql: "accel_third_body_moon", unit: "km/s²" },
      {
        name: "accel_perturbation_total",
        sql: "accel_drag + accel_srp + accel_third_body_sun + accel_third_body_moon",
        unit: "km/s²",
      },
      // Attitude columns (nullable — only present for attitude-enabled runs)
      { name: "qw", sql: "qw", unit: "-" },
      { name: "qx", sql: "qx", unit: "-" },
      { name: "qy", sql: "qy", unit: "-" },
      { name: "qz", sql: "qz", unit: "-" },
      { name: "wx", sql: "wx", unit: "rad/s" },
      { name: "wy", sql: "wy", unit: "rad/s" },
      { name: "wz", sql: "wz", unit: "rad/s" },
      // Per-model torque columns. A run carries only its own models, and a
      // model it does not carry has to read as a gap rather than as a torque
      // measured to be zero, so the query asks for NaN explicitly: what a
      // NULL double becomes in a `Float64Array` is a detail of Arrow's export.
      ...TORQUE_CHART_METRICS.map((metric) => ({
        name: metric,
        sql: `COALESCE(${metric}, 'NaN'::DOUBLE)`,
        unit: "N\u00B7m",
      })),
    ],
    toRow: (p: OrbitPoint) => [
      p.t,
      p.x,
      p.y,
      p.z,
      p.vx,
      p.vy,
      p.vz,
      p.a,
      p.e,
      p.inc,
      p.raan,
      p.omega,
      p.nu,
      p.accel_gravity ?? 0,
      p.accel_drag ?? 0,
      p.accel_srp ?? 0,
      p.accel_third_body_sun ?? 0,
      p.accel_third_body_moon ?? 0,
      p.qw ?? null,
      p.qx ?? null,
      p.qy ?? null,
      p.qz ?? null,
      p.wx ?? null,
      p.wy ?? null,
      p.wz ?? null,
      // `null` for a model this run does not carry, as the attitude columns
      // do. `buildInsertSQLFromRows` writes any non-finite value as SQL NULL
      // anyway, so NaN here would reach the table as the same thing; the
      // derived query is where the gap is made explicit.
      ...TORQUE_CHART_METRICS.map((metric) => torqueComponent(p, metric) ?? null),
    ],
  };
}
