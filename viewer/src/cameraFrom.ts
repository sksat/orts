/**
 * Where the orbit camera starts, for a display that nobody turns.
 *
 * In a satellite-centred view the default camera sits behind the satellite in
 * its orbit frame, slightly to the +cross-track side and above. Whether the lit
 * side faces it depends on where the Sun is. The camera can instead start from
 * the scene centre toward the Sun, so the reader sees what the Sun lights, or
 * along a direction given in the display frame, such as behind the satellite on
 * the side of the orbit plane the Sun is on.
 */

type Vec3 = [number, number, number];

/** The camera's starting direction, from the scene centre. */
export interface CameraFrom {
  /**
   * `"sun"`: toward the Sun. A vector: that direction in the display frame
   * (in the orbit frame +X in-track, +Y cross-track, +Z radial; in an inertial
   * frame the central body's inertial axes), of any non-zero length.
   */
  direction: "sun" | readonly [number, number, number];
  /**
   * Degrees to raise the camera from the direction toward the display frame's
   * +Z (north in an inertial frame, radial in the orbit frame). Default 0.
   * Negative lowers it.
   */
  elevationDeg?: number;
  /**
   * Degrees to turn the camera from the direction about the display frame's +Z,
   * right-handed (counter-clockwise seen from +Z). Default 0.
   */
  azimuthDeg?: number;
}

/**
 * Elevation the camera is held within, short of the poles. At a pole the
 * camera's position is parallel to its up axis (+Z), where OrbitControls has no
 * azimuth to start from.
 */
const MAX_ELEVATION_RAD = (89.9 * Math.PI) / 180;

/**
 * The unit direction to place the camera along, in the display frame. The Sun
 * direction, in that same frame, is read only when `from` asks for the Sun.
 * Null for a zero or non-finite direction, or a non-finite offset: there is
 * then no direction to aim at, and the camera keeps the placement it would have
 * had.
 */
export function cameraDirectionFrom(
  sunDirection: readonly number[],
  from: CameraFrom,
): Vec3 | null {
  const [rx, ry, rz] = from.direction === "sun" ? sunDirection : from.direction;
  // Scaled by the largest component first, so any finite non-zero length works:
  // a tiny one does not fall under a threshold, and a huge one does not overflow.
  const max = Math.max(Math.abs(rx), Math.abs(ry), Math.abs(rz));
  if (!(Number.isFinite(max) && max > 0)) return null;
  const [x, y, z] = [rx / max, ry / max, rz / max];
  const len = Math.hypot(x, y, z);
  const elevationDeg = from.elevationDeg ?? 0;
  const azimuthDeg = from.azimuthDeg ?? 0;
  if (!Number.isFinite(elevationDeg) || !Number.isFinite(azimuthDeg)) return null;

  // The direction as elevation above the XY plane and azimuth about +Z,
  // offset, and turned back into a unit vector.
  const baseElevation = Math.asin(Math.min(1, Math.max(-1, z / len)));
  const baseAzimuth = Math.atan2(y, x);
  const elevation = Math.min(
    MAX_ELEVATION_RAD,
    Math.max(-MAX_ELEVATION_RAD, baseElevation + (elevationDeg * Math.PI) / 180),
  );
  const azimuth = baseAzimuth + (azimuthDeg * Math.PI) / 180;
  const c = Math.cos(elevation);
  return [c * Math.cos(azimuth), c * Math.sin(azimuth), Math.sin(elevation)];
}
