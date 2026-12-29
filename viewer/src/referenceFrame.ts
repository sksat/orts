/**
 * Reference frame types for the 3D viewer.
 *
 * A reference frame has two components:
 * - **center**: which object is at the origin (central body, satellite, etc.)
 * - **orientation**: how the axes are aligned — inertial, body-fixed (rotating
 *   with the central body), or local-orbital (LVLH; following the centred
 *   entity's orbit, only meaningful with a satellite centre)
 */

/** Center of the reference frame (what object is at the origin). */
export type FrameCenter =
  | { type: "central_body" }
  | { type: "moon" }
  | { type: "sun" }
  | { type: "satellite"; id: string };

/** Orientation of the reference frame axes. */
export type FrameOrientation = "inertial" | "body_fixed" | "local_orbital";

/** Complete reference frame specification. */
export interface ReferenceFrame {
  center: FrameCenter;
  orientation: FrameOrientation;
}

/** Default frame: central-body-centered inertial (equivalent to legacy "eci"). */
export const DEFAULT_FRAME: ReferenceFrame = {
  center: { type: "central_body" },
  orientation: "inertial",
};

/** Whether the frame is equivalent to legacy ECI (central body + inertial). */
export function isDefaultEci(frame: ReferenceFrame): boolean {
  return frame.center.type === "central_body" && frame.orientation === "inertial";
}

/** Whether the frame is equivalent to legacy ECEF (central body + body-fixed). */
export function isLegacyEcef(frame: ReferenceFrame): boolean {
  return frame.center.type === "central_body" && frame.orientation === "body_fixed";
}

/** Structural equality check for FrameCenter values. */
export function frameCenterEquals(a: FrameCenter, b: FrameCenter): boolean {
  if (a.type !== b.type) return false;
  if (a.type === "satellite" && b.type === "satellite") {
    return a.id === b.id;
  }
  return true;
}

/**
 * Encode a FrameCenter as a string key: `satellite:<id>` for a satellite, the
 * centre's type otherwise. The Center `<select>` and the `center` URL parameter
 * both use this spelling.
 */
export function encodeCenterKey(center: FrameCenter): string {
  if (center.type === "satellite") return `satellite:${center.id}`;
  return center.type;
}

/**
 * The frame that results from moving `current` to a new centre.
 *
 * A satellite centre reached from a body centre starts in the orbit frame (LVLH,
 * the classic "body below" view). Body-fixed has no meaning around a satellite
 * and local-orbital none around a body, so each falls back when the centre kind
 * changes; any other orientation carries over.
 */
export function frameWithCenter(current: ReferenceFrame, center: FrameCenter): ReferenceFrame {
  let orientation: FrameOrientation = current.orientation;
  if (center.type === "satellite") {
    if (orientation === "body_fixed" || current.center.type !== "satellite") {
      orientation = "local_orbital";
    }
  } else if (orientation === "local_orbital") {
    orientation = "inertial";
  }
  return { center, orientation };
}
