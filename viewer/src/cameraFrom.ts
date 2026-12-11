/**
 * Where the orbit camera starts: on the side of the scene centre the Sun is on.
 *
 * In a satellite-centred view the default camera sits behind the satellite in
 * its orbit frame, and whether the lit side faces it depends on where the
 * satellite is in its orbit. A display that nobody turns has to start from the
 * Sun side instead: the camera is placed from the centre toward the Sun, so the
 * reader sees what the Sun lights.
 */

type Vec3 = [number, number, number];

/** The camera's starting direction: from the scene centre toward the Sun. */
export interface CameraFrom {
  /** What the camera starts on the side of. The Sun is the only choice. */
  direction: "sun";
  /**
   * Degrees to raise the camera from the Sun direction toward the display
   * frame's +Z (north in an inertial frame, radial in the orbit frame).
   * Default 0. Negative lowers it.
   */
  elevationDeg?: number;
  /**
   * Degrees to turn the camera from the Sun direction about the display
   * frame's +Z, right-handed (counter-clockwise seen from +Z). Default 0.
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
 * The unit direction to place the camera along, in the display frame, for a
 * Sun direction in that same frame. Null for a zero or non-finite Sun
 * direction, or a non-finite offset: there is then no direction to aim at, and
 * the camera keeps the placement it would have had.
 */
export function cameraDirectionFrom(
  sunDirection: readonly number[],
  from: CameraFrom,
): Vec3 | null {
  const [x, y, z] = sunDirection;
  const len = Math.hypot(x, y, z);
  if (!(Number.isFinite(len) && len > 1e-12)) return null;
  const elevationDeg = from.elevationDeg ?? 0;
  const azimuthDeg = from.azimuthDeg ?? 0;
  if (!Number.isFinite(elevationDeg) || !Number.isFinite(azimuthDeg)) return null;

  // The Sun direction as elevation above the XY plane and azimuth about +Z,
  // offset, and turned back into a unit vector.
  const sunElevation = Math.asin(Math.min(1, Math.max(-1, z / len)));
  const sunAzimuth = Math.atan2(y, x);
  const elevation = Math.min(
    MAX_ELEVATION_RAD,
    Math.max(-MAX_ELEVATION_RAD, sunElevation + (elevationDeg * Math.PI) / 180),
  );
  const azimuth = sunAzimuth + (azimuthDeg * Math.PI) / 180;
  const c = Math.cos(elevation);
  return [c * Math.cos(azimuth), c * Math.sin(azimuth), Math.sin(elevation)];
}
