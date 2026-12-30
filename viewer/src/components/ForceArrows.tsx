import { useEffect, useRef } from "react";
import type * as THREE from "three";
import { registerForceArrows } from "../debug/forceArrows.js";
import type { Quat, Vec3 } from "../displayFrame.js";
import { arrowGeometryForSpan, arrowLabelHeight } from "../spacecraftScale.js";
import {
  FORCE_COLORS,
  FORCE_LABELS,
  type ForceKind,
  type LargestForces,
  magnitude,
  partArrows,
  type SurfaceForce,
} from "../surfaceForces.js";
import { Arrow } from "./Arrow.js";
import { LABEL_RENDER_ORDER, labelTexture } from "./labelTexture.js";

/** Panel arrows are slenderer than the one for the whole force. */
const PANEL_ARROW_RATIO = 0.55;

/** Space between the tip of an arrow and its name, as a fraction of the span. */
const LABEL_GAP_RATIO = 0.15;

/** Below this fraction of full length an arrow is not drawn: nobody could see it. */
const SHORTEST = 1e-3;

interface ForceArrowsProps {
  forces: readonly SurfaceForce[];
  /** Body-to-display quaternion [w, x, y, z]. */
  quaternion: Quat;
  /** The force an arrow of full length stands for, per kind [N]. */
  fullScale: LargestForces;
  /**
   * Scene units per metre, for the points the forces act at. Null when nothing says
   * how large the spacecraft is: the panels' arrows are left out then.
   */
  metre: number | null;
  /** The spacecraft's apparent size in scene units. */
  span: number;
  /** Radius of the sphere around what is drawn, where the arrow of a whole force starts. */
  startRadius: number;
  /** (dev/E2E only) Publishes the drawn arrows under this id. */
  debugId?: string | undefined;
}

/**
 * The forces on a spacecraft: for each, an arrow at every panel it acts on and one
 * for the whole of it.
 *
 * A panel's arrow ends where the force acts, coming from the side that pushes: it
 * is outside the spacecraft that way, and reads as a push. The arrow for the whole
 * force starts outside the spacecraft and points where the spacecraft is pushed,
 * with the force's name at its tip. Both are to one scale, so the panels' arrows
 * show how the force is shared out.
 */
export function ForceArrows({
  forces,
  quaternion,
  fullScale,
  metre,
  span,
  startRadius,
  debugId,
}: ForceArrowsProps) {
  const rootRef = useRef<THREE.Group>(null);
  useEffect(() => {
    if (debugId == null) return;
    return registerForceArrows(debugId, () => rootRef.current);
  }, [debugId]);

  const [w, x, y, z] = quaternion;
  const shifts = netArrowShifts(forces, fullScale, span, startRadius);
  return (
    <group ref={rootRef} quaternion={[x, y, z, w]}>
      {forces.map(({ kind, force, panels }) => {
        const full = fullScale[kind];
        if (full == null || !(full > 0)) return null;
        return (
          <group key={kind}>
            {metre != null &&
              panels.map((p, i) => (
                <PanelArrow
                  // biome-ignore lint/suspicious/noArrayIndexKey: two models can push one panel, and an arrow has no state.
                  key={i}
                  kind={kind}
                  panel={p.panel}
                  point={[p.point[0] * metre, p.point[1] * metre, p.point[2] * metre]}
                  force={p.force}
                  full={full}
                  span={span}
                />
              ))}
            <group position={shifts[kind] ?? [0, 0, 0]}>
              <NetArrow
                kind={kind}
                force={force}
                full={full}
                span={span}
                startRadius={startRadius}
              />
            </group>
          </group>
        );
      })}
    </group>
  );
}

/** Unit vector and fraction of full length, or null for a force too small to draw. */
function drawn(force: Vec3, full: number): { direction: Vec3; fraction: number } | null {
  const n = magnitude(force);
  const fraction = n / full;
  if (!(Number.isFinite(fraction) && fraction >= SHORTEST)) return null;
  return { direction: [force[0] / n, force[1] / n, force[2] / n], fraction };
}

/**
 * Where to move the arrows of the whole forces so that two along one line, as drag
 * and radiation pressure are with the Sun ahead, are seen as two with their names.
 */
function netArrowShifts(
  forces: readonly SurfaceForce[],
  fullScale: LargestForces,
  span: number,
  startRadius: number,
): Partial<Record<ForceKind, Vec3>> {
  const arrows = forces.flatMap(({ kind, force }) => {
    const arrow = drawn(force, fullScale[kind] ?? 0);
    return arrow == null ? [] : [{ kind, direction: arrow.direction }];
  });
  if (arrows.length !== 2) return {};
  const [a, b] = arrows;
  const widths = arrows.map(
    ({ kind }) => labelTexture(FORCE_LABELS[kind], FORCE_COLORS[kind]).aspect,
  );
  const gap = arrowLabelHeight(span) * Math.max(...widths);
  const [shiftA, shiftB] = partArrows(a.direction, b.direction, startRadius, gap);
  return { [a.kind]: shiftA, [b.kind]: shiftB };
}

function PanelArrow({
  kind,
  panel,
  point,
  force,
  full,
  span,
}: {
  kind: ForceKind;
  panel: number;
  point: Vec3;
  force: Vec3;
  full: number;
  span: number;
}) {
  const arrow = drawn(force, full);
  if (arrow == null) return null;
  const { length: fullLength, shaftRadius, headLength, headRadius } = arrowGeometryForSpan(span);
  const length = fullLength * arrow.fraction;
  return (
    <group position={point}>
      <Arrow
        direction={arrow.direction}
        color={FORCE_COLORS[kind]}
        length={length}
        shaftRadius={shaftRadius * PANEL_ARROW_RATIO}
        headLength={headLength * PANEL_ARROW_RATIO}
        headRadius={headRadius * PANEL_ARROW_RATIO}
        startOffset={-length}
        name={`${kind}:${panel}`}
      />
    </group>
  );
}

function NetArrow({
  kind,
  force,
  full,
  span,
  startRadius,
}: {
  kind: ForceKind;
  force: Vec3;
  full: number;
  span: number;
  startRadius: number;
}) {
  const arrow = drawn(force, full);
  if (arrow == null) return null;
  const geometry = arrowGeometryForSpan(span, startRadius);
  const length = geometry.length * arrow.fraction;
  const label = labelTexture(FORCE_LABELS[kind], FORCE_COLORS[kind]);
  const height = arrowLabelHeight(span);
  const labelAt = startRadius + length + span * LABEL_GAP_RATIO;
  const [dx, dy, dz] = arrow.direction;
  return (
    <>
      <Arrow
        {...geometry}
        direction={arrow.direction}
        color={FORCE_COLORS[kind]}
        length={length}
        name={kind}
      />
      <sprite
        position={[dx * labelAt, dy * labelAt, dz * labelAt]}
        scale={[height * label.aspect, height, height]}
        renderOrder={LABEL_RENDER_ORDER}
      >
        <spriteMaterial
          map={label.texture}
          transparent
          depthTest={false}
          depthWrite={false}
          toneMapped={false}
        />
      </sprite>
    </>
  );
}
