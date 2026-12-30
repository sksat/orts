import * as THREE from "three";
import { resolveAttitude } from "./attitude.js";
import { TORQUE_AXES, TORQUE_CHART_MODELS } from "./chartMetrics.js";
import { holdMechanisms, lerpJoints } from "./joints.js";
import type { JointState } from "./protocol/generated/JointState.js";
import type { MechanismState } from "./protocol/generated/MechanismState.js";
import { lerpForces, type SurfaceForce, type Turn } from "./surfaceForces.js";

/**
 * Earth radius in km -- used as the scene scale factor.
 * Positions in CSV are expected in km; divide by this to get scene units.
 */
const EARTH_RADIUS_KM = 6378.137;

/** A single orbit state point from CSV or WebSocket. */
export interface OrbitPoint {
  /** Entity path identifier (from WebSocket protocol). */
  entityPath?: string;
  t: number;
  x: number;
  y: number;
  z: number;
  vx: number;
  vy: number;
  vz: number;
  /** Semi-major axis [km] */
  a: number;
  /** Eccentricity [-] */
  e: number;
  /** Inclination [rad] */
  inc: number;
  /** Right ascension of ascending node [rad] */
  raan: number;
  /** Argument of periapsis [rad] */
  omega: number;
  /** True anomaly [rad] */
  nu: number;
  /** Pre-computed derived values from server (for chart display). */
  altitude?: number;
  specific_energy?: number;
  angular_momentum?: number;
  velocity_mag?: number;
  /** Acceleration magnitudes [km/s²] — 0 when perturbation is inactive. */
  accel_gravity?: number;
  accel_drag?: number;
  accel_srp?: number;
  accel_third_body_sun?: number;
  accel_third_body_moon?: number;
  /** Per-model body torque [N·m], by model and axis.
   *
   * One field per known environmental model rather than a map, because the
   * chart metrics, the DuckDB columns and the chart definitions all name their
   * metrics statically. A model the viewer does not know about still reaches
   * the wire; it just has no chart yet.
   */
  torque_gravity_gradient_x?: number;
  torque_gravity_gradient_y?: number;
  torque_gravity_gradient_z?: number;
  torque_panel_srp_x?: number;
  torque_panel_srp_y?: number;
  torque_panel_srp_z?: number;
  torque_panel_drag_x?: number;
  torque_panel_drag_y?: number;
  torque_panel_drag_z?: number;
  /** Body-to-inertial quaternion components (Hamilton scalar-first: w,x,y,z). */
  qw?: number;
  qx?: number;
  qy?: number;
  qz?: number;
  /** Angular velocity in body frame [rad/s]. */
  wx?: number;
  wy?: number;
  wz?: number;
  /** The forces on its surface; absent when the source does not report them. */
  forces?: readonly SurfaceForce[];
  /** The joints its mechanisms move; absent when it has none. */
  joints?: readonly JointState[];
  mechanisms?: readonly MechanismState[];
}

/** One `torque_<model>_<axis>` component, read by column name.
 *
 * The chart layer addresses these by name — DuckDB columns and chart rows are
 * both keyed by the column name — so reading one back needs an index.
 * `OrbitPoint` cannot declare a numeric index signature because `entityPath`
 * is a string, which is what this cast stands in for.
 */
export function torqueComponent(p: OrbitPoint, metric: string): number | undefined {
  return (p as unknown as Record<string, number | undefined>)[metric];
}

/** Metadata parsed from CSV comment headers. */
export interface CSVMetadata {
  epochJd: number | null;
  mu: number | null;
  centralBody: string | null;
  centralBodyRadius: number | null;
  satelliteName: string | null;
  /** Multi-satellite CSV: list of satellite IDs from `# satellites = ...` */
  satellites: string[] | null;
  /** The inertial frame the states are in, from `# frame = ...`; `null` for
   * a file written before it was recorded, which is `simple-eci`. */
  frame?: string | null;
  /** The satellites' panels, in the JSON of `# panels = ...`. */
  panels?: string | null;
}

/**
 * Holds the Three.js objects for a rendered orbit so they can be
 * removed from the scene when a new orbit is loaded.
 */
export interface OrbitVisualization {
  orbitLine: THREE.Line;
  satelliteMarker: THREE.Mesh;
}

/**
 * Create Three.js objects for the orbit trajectory and satellite marker.
 *
 * @param points - Parsed orbit points (positions in km)
 * @returns The line and marker meshes to be added to the scene
 */
export function createOrbitVisualization(points: OrbitPoint[]): OrbitVisualization {
  // Convert positions from km to scene units (Earth radii)
  const vertices: number[] = [];
  for (const p of points) {
    vertices.push(p.x / EARTH_RADIUS_KM, p.y / EARTH_RADIUS_KM, p.z / EARTH_RADIUS_KM);
  }

  // Orbit trajectory line
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.Float32BufferAttribute(vertices, 3));

  const material = new THREE.LineBasicMaterial({
    color: 0x00ff88,
    linewidth: 1,
  });

  const orbitLine = new THREE.Line(geometry, material);

  // Satellite marker at the last position
  const lastPoint = points[points.length - 1];
  const markerGeometry = new THREE.SphereGeometry(0.03, 16, 16);
  const markerMaterial = new THREE.MeshBasicMaterial({ color: 0xff4444 });
  const satelliteMarker = new THREE.Mesh(markerGeometry, markerMaterial);
  satelliteMarker.position.set(
    lastPoint.x / EARTH_RADIUS_KM,
    lastPoint.y / EARTH_RADIUS_KM,
    lastPoint.z / EARTH_RADIUS_KM,
  );

  return { orbitLine, satelliteMarker };
}

/**
 * Update the satellite marker position to reflect a given orbit point.
 *
 * @param marker - The satellite mesh to reposition
 * @param point  - The orbit state to move to (position in km)
 */
export function updateSatellitePosition(marker: THREE.Mesh, point: OrbitPoint): void {
  marker.position.set(
    point.x / EARTH_RADIUS_KM,
    point.y / EARTH_RADIUS_KM,
    point.z / EARTH_RADIUS_KM,
  );
}

/**
 * Update the orbit line's draw range so that only the trail up to (and
 * including) `visibleCount` vertices is rendered.
 *
 * Call with `visibleCount = points.length` to show the full orbit, or a
 * smaller value for a progressive trail effect during playback.
 *
 * @param line         - The THREE.Line whose geometry to update
 * @param visibleCount - Number of vertices to render (clamped to valid range)
 * @param totalCount   - Total number of vertices in the geometry
 */
export function updateOrbitTrail(line: THREE.Line, visibleCount: number, totalCount: number): void {
  const clamped = Math.max(0, Math.min(visibleCount, totalCount));
  line.geometry.setDrawRange(0, clamped);
}

/**
 * A point's quaternion at unit norm, or null when the display frame would refuse
 * it.
 *
 * Asked of `resolveAttitude`, which is what the marker's rotation goes through, so
 * the interpolation and the drawing agree on which samples name a rotation.
 * Dividing by a finite positive norm is not enough on its own: at subnormal
 * magnitudes `Math.hypot` answers the smallest number there is, so
 * `[5e-324, 5e-324, 0, 0]` divides to `[1, 1, 0, 0]` — norm 1.414, which slerp
 * would carry as a rotation. `unitAttitude` checks the result rather than the
 * input, and this now inherits that.
 */
function unitQuaternion(p: OrbitPoint): THREE.Quaternion | null {
  const resolved = resolveAttitude(p);
  const unit = resolved.kind === "usable" ? resolved.quaternion : undefined;
  if (unit == null) return null;
  const [w, x, y, z] = unit;
  return new THREE.Quaternion(x, y, z, w);
}

/** Whether a point carries a complete quaternion (all of qw/qx/qy/qz). */
function hasQuaternion(p: OrbitPoint): boolean {
  return p.qw != null && p.qx != null && p.qy != null && p.qz != null;
}

/**
 * Linearly interpolate between two OrbitPoints at the given fraction (0..1)
 * between them. Quaternion attitude is interpolated via slerp.
 */
export function lerpPoint(a: OrbitPoint, b: OrbitPoint, frac: number): OrbitPoint {
  const inv = 1 - frac;
  const result: OrbitPoint = {
    t: a.t * inv + b.t * frac,
    x: a.x * inv + b.x * frac,
    y: a.y * inv + b.y * frac,
    z: a.z * inv + b.z * frac,
    vx: a.vx * inv + b.vx * frac,
    vy: a.vy * inv + b.vy * frac,
    vz: a.vz * inv + b.vz * frac,
    a: a.a * inv + b.a * frac,
    e: a.e * inv + b.e * frac,
    inc: a.inc * inv + b.inc * frac,
    raan: a.raan * inv + b.raan * frac,
    omega: a.omega * inv + b.omega * frac,
    nu: a.nu * inv + b.nu * frac,
  };

  let turns: [Turn, Turn] | undefined;
  // Quaternion slerp for attitude interpolation. Require a *complete* quaternion
  // on both points — guarding on qw alone would let a partial one (missing
  // qx/qy/qz, which Three defaults to 0) build an un-normalized rotation.
  if (hasQuaternion(a) && hasQuaternion(b)) {
    // Slerp assumes unit quaternions, and a simulator's attitude drifts off unit
    // norm as it integrates. Equal norms cancel — scaling both endpoints by 2
    // reproduces the unit result to 1e-16 — but unequal ones bend the path: norms
    // of 1 and 2 put the halfway rotation 1.2e-1 off in each component, and a
    // drift of a thousandth 1.9e-4 off. Normalising afterwards cannot recover it,
    // because the error is in which rotation was chosen, not in its length.
    //
    // What cannot be normalised is passed through as it came, so the display
    // frame still sees an attitude to refuse rather than one this function
    // invented: `THREE.Quaternion.normalize` turns a zero quaternion into the
    // identity, which would be exactly that invention.
    const qa = unitQuaternion(a);
    const qb = unitQuaternion(b);
    if (qa != null && qb != null) {
      // Ensure shortest-path interpolation
      if (qa.dot(qb) < 0) {
        qb.set(-qb.x, -qb.y, -qb.z, -qb.w);
      }
      const start = qa.clone();
      qa.slerp(qb, frac);
      turns = [turnBetween(start, qa), turnBetween(qb, qa)];
      result.qw = qa.w;
      result.qx = qa.x;
      result.qy = qa.y;
      result.qz = qa.z;
    } else {
      carryClaimWithoutSlerp(result, a, b, frac);
    }
    // Angular velocity: linear interpolation
    result.wx = (a.wx ?? 0) * inv + (b.wx ?? 0) * frac;
    result.wy = (a.wy ?? 0) * inv + (b.wy ?? 0) * frac;
    result.wz = (a.wz ?? 0) * inv + (b.wz ?? 0) * frac;
  } else {
    // One endpoint's claim is incomplete (qw without qx/qy/qz), so there is
    // nothing to slerp — but the result still has to say what the samples say.
    carryClaimWithoutSlerp(result, a, b, frac);
  }

  const forces = lerpForces(a.forces, b.forces, frac, turns);
  if (forces != null) result.forces = forces;
  const joints = lerpJoints(a.joints, b.joints, frac);
  if (joints != null) result.joints = joints;
  const mechanisms = holdMechanisms(a.mechanisms, b.mechanisms, frac);
  if (mechanisms != null) result.mechanisms = mechanisms;
  return result;
}

/** Turns a vector in the body axes at attitude `from` into those at `to`. */
function turnBetween(from: THREE.Quaternion, to: THREE.Quaternion): Turn {
  const q = to.clone().conjugate().multiply(from);
  return (v) => new THREE.Vector3(...v).applyQuaternion(q).toArray();
}

/** Carries an attitude claim onto a point that could not be slerped.
 *
 * Two rules, in this order.
 *
 * An exact endpoint answers with that sample's own claim, whatever it is, which
 * is what a reader at that sample's timestamp should see. Skipping this loses a
 * measurement the recording holds: `TrailBuffer.interpolateAt` calls with
 * `frac = 0` at a sample's own timestamp, and measured on a buffer whose
 * attitude stops partway, the last sample carrying a rotation read as `absent`
 * because its successor carried none.
 *
 * In between, only a refusal is carried. Interpolating through a refused
 * endpoint would present it as a measurement taken next door — slerp from a zero
 * quaternion returns a multiple of the *other* endpoint, and a quarter of the
 * way along the result normalises to that endpoint's rotation exactly
 * (measured) — so the refusal is copied instead and survives the gap. A sample
 * that claims nothing has nothing to hand on: carrying the other endpoint's
 * rotation there put the later sample's rotation at fractions 0.25 and 0.5 of an
 * absent-to-usable pair (measured), for one ordering only.
 */
function carryClaimWithoutSlerp(
  result: OrbitPoint,
  a: OrbitPoint,
  b: OrbitPoint,
  frac: number,
): void {
  const refusedSide = (p: OrbitPoint) => resolveAttitude(p).kind === "refused";
  const source =
    frac <= 0 ? a : frac >= 1 ? b : refusedSide(a) ? a : refusedSide(b) ? b : undefined;
  if (source == null) return;
  result.qw = source.qw;
  result.qx = source.qx;
  result.qy = source.qy;
  result.qz = source.qz;
}

/** Models whose whole torque triple appears in these points, per entity.
 *
 * A recording's columns are the union over its satellites, so the presence of
 * a column says nothing about a given satellite: what counts is a triple
 * actually decoded for it. A model reporting `[0, 0, 0]` is a model that was
 * there, and is counted.
 */
export function torqueModelsOf(
  points: readonly OrbitPoint[],
  into: Map<string, Set<string>> = new Map(),
): Map<string, Set<string>> {
  for (const point of points) {
    const entity = point.entityPath ?? "default";
    for (const model of TORQUE_CHART_MODELS) {
      const complete = TORQUE_AXES.every(
        (axis) => torqueComponent(point, `torque_${model}_${axis}`) !== undefined,
      );
      if (!complete) continue;
      let models = into.get(entity);
      if (!models) {
        models = new Set();
        into.set(entity, models);
      }
      models.add(model);
    }
  }
  return into;
}
