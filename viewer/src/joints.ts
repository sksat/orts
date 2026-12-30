import * as THREE from "three";
import type { ModelClipProgress } from "./modelClips.js";
import type { JointState } from "./protocol/generated/JointState.js";
import type { MechanismState } from "./protocol/generated/MechanismState.js";

/**
 * An animation clip of a satellite's glTF model that shows a joint of the
 * simulation: which angle the clip's first frame has the joint at, and which its last.
 * The clip turns the joint at one rate in between: one that eases or pauses is drawn at
 * another angle than the simulation has.
 */
export interface ModelJointClip {
  /** Name of the animation clip in the glTF. */
  clip: string;
  /** Name of the joint, as the simulation reports it. */
  joint: string;
  /** Angle at the clip's first frame [rad]. */
  fromRad: number;
  /** Angle at its last frame [rad]; another than `fromRad`. */
  toRad: number;
}

/**
 * How far through its clips a model is with its joints where `joints` has them. A
 * joint outside the angles of its clip is at the nearer end, and a clip whose joint
 * is not among them, or has no finite angle, is left out. Throws on angles that place nothing: not finite, or
 * the same at both ends.
 */
export function jointClipProgress(
  clips: readonly ModelJointClip[],
  joints: readonly JointState[],
): ModelClipProgress {
  return Object.fromEntries(
    clips.flatMap(({ clip, joint, fromRad, toRad }) => {
      if (!Number.isFinite(toRad - fromRad) || toRad === fromRad) {
        throw new Error(
          `clip "${clip}": fromRad and toRad must be finite and different (got ${fromRad} and ${toRad})`,
        );
      }
      const angle = joints.find(({ name }) => name === joint)?.rotation_rad;
      if (angle == null || !Number.isFinite(angle)) return [];
      return [[clip, THREE.MathUtils.clamp((angle - fromRad) / (toRad - fromRad), 0, 1)]];
    }),
  );
}

/** The joints between two samples, `frac` (0..1) of the way from `a` to `b`. */
export function lerpJoints(
  a: readonly JointState[] | undefined,
  b: readonly JointState[] | undefined,
  frac: number,
): readonly JointState[] | undefined {
  if (frac <= 0 || a == null || b == null) return frac < 1 ? a : b;
  if (frac >= 1) return b;
  return a.map((from) => {
    const to = b.find(({ name }) => name === from.name);
    if (to == null) return from;
    const rotation_rad = from.rotation_rad + (to.rotation_rad - from.rotation_rad) * frac;
    return { name: from.name, rotation_rad };
  });
}

/**
 * The mechanisms between two samples: as the one before has them, since a failure is
 * known from the sample that reports it on.
 */
export function holdMechanisms(
  a: readonly MechanismState[] | undefined,
  b: readonly MechanismState[] | undefined,
  frac: number,
): readonly MechanismState[] | undefined {
  return frac < 1 ? a : b;
}

/** An angle for reading, to a tenth of a degree. */
export function formatAngle(rad: number): string {
  // Adding 0 makes a rounded -0 plain.
  const tenths = Math.round(THREE.MathUtils.radToDeg(rad) * 10) + 0;
  return `${(tenths / 10).toFixed(1)}°`;
}
