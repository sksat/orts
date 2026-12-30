import { useFrame } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import { type DrawnArrow, registerDirectionVectors } from "../debug/directionVectors.js";
import { DIRECTION_VECTOR_LABELS, type DirectionVector } from "../directionVectors.js";
import type { Vec3 } from "../displayFrame.js";
import { type ArrowLabel, placeArrowLabels, type ViewExtent } from "../labelPlacement.js";
import {
  type ArrowGeometry,
  arrowGeometryForSpan,
  arrowLabelDistance,
  arrowLabelHeight,
} from "../spacecraftScale.js";
import { Arrow } from "./Arrow.js";
import { LABEL_RENDER_ORDER, labelTexture } from "./labelTexture.js";

interface DirectionArrowsProps {
  /** Spacecraft position in scene units — where the arrows start. */
  position: Vec3;
  /** Directions in scene axes, as resolved by `resolveDirectionVectors`. */
  vectors: readonly DirectionVector[];
  /** The spacecraft's apparent size in scene units, which sets the proportions. */
  visualSpan: number;
  /**
   * Where an arrow's tail sits, in scene units — the radius of what is drawn, so
   * the arrow does not begin inside it. Defaults to the sphere marker's.
   */
  startRadius?: number;
  /**
   * Optional spacecraft id. When set, the *rendered* directions are published
   * (dev/E2E only) via `window.__debug_get_direction_vectors(id)`.
   */
  debugId?: string;
}

/**
 * Reference-direction arrows drawn at a spacecraft.
 *
 * Drawn by the attitude view, at the origin. Proportions come from the
 * spacecraft's apparent size rather than from a scene length, so the component
 * also works in a scene measured in central-body radii — which is how the orbit
 * view draws them at a centred satellite in a follow-up.
 */
export function DirectionArrows({
  position,
  vectors,
  visualSpan,
  startRadius,
  debugId,
}: DirectionArrowsProps) {
  const geometry = useMemo(
    () => arrowGeometryForSpan(visualSpan, startRadius),
    [visualSpan, startRadius],
  );
  const groupRef = useRef<THREE.Group>(null);
  const headsRef = useRef(new Map<string, THREE.Object3D>());
  const labelsRef = useRef(new Map<string, THREE.Object3D>());

  // The getter reads the live scene objects, so it only has to be re-registered
  // when the *set* of arrows changes — not when the array holding them is rebuilt,
  // which a scene does on every sample. Keying the effect on the kinds (and
  // reading the array through a ref) keeps it to one registration.
  const vectorsRef = useRef(vectors);
  vectorsRef.current = vectors;
  const kinds = vectors.map((v) => v.kind).join(",");
  useEffect(() => {
    if (debugId == null) return;
    const heads = headsRef.current;
    const labels = labelsRef.current;
    return registerDirectionVectors(debugId, () =>
      vectorsRef.current.map<DrawnArrow>((v) => ({
        kind: v.kind,
        origin: groupRef.current,
        head: heads.get(v.kind) ?? null,
        label: labels.get(v.kind) ?? null,
      })),
    );
  }, [debugId, kinds]);

  if (vectors.length === 0) return null;

  return (
    <group ref={groupRef} position={position}>
      {vectors.map((v) => (
        <Arrow
          key={v.kind}
          direction={v.direction}
          color={v.color}
          headRef={(mesh) => {
            if (mesh == null) headsRef.current.delete(v.kind);
            else headsRef.current.set(v.kind, mesh);
          }}
          {...geometry}
        />
      ))}
      <ArrowLabels
        vectors={vectors}
        geometry={geometry}
        span={visualSpan}
        sprites={labelsRef.current}
      />
    </group>
  );
}

/** Reused for every name on every frame. */
const toCamera = new THREE.Matrix4();
const toGroup = new THREE.Matrix4();
const scratch = new THREE.Vector3();
const leaderFrom = new THREE.Vector3();

/** A cylinder's own axis, which a leader is turned from. */
const LEADER_AXIS = new THREE.Vector3(0, 1, 0);

/** A leader's thickness, as a ratio of its arrow's. */
const LEADER_RADIUS_RATIO = 0.3;

/** What a camera shows, from the projection it is drawn with. */
function viewExtent(camera: THREE.Camera): ViewExtent {
  const p = camera.projectionMatrix.elements;
  const orthographic = (camera as THREE.OrthographicCamera).isOrthographicCamera === true;
  // Where the edges are when they are not the same distance from the axis.
  const [shiftX, shiftY] = orthographic ? [-p[12], -p[13]] : [p[8], p[9]];
  return {
    orthographic,
    left: (shiftX - 1) / p[0],
    right: (shiftX + 1) / p[0],
    bottom: (shiftY - 1) / p[5],
    top: (shiftY + 1) / p[5],
  };
}

/**
 * Each arrow's name, at its tip.
 *
 * The alternative is a legend in the overlay, which asks the reader to hold a
 * colour in mind and match it against the picture — and leaves a still image
 * with nothing to go on. The axis triads name themselves for the same reason,
 * and these read the same way: a sprite past the tip, coloured like the arrow it
 * belongs to, drawn last and without a depth test so a name on an arrow pointing
 * away stays legible. A name that would cover the spacecraft is moved beside it,
 * with a thin line from the arrow's tip ({@link placeArrowLabels}).
 */
function ArrowLabels({
  vectors,
  geometry,
  span,
  sprites,
}: {
  vectors: readonly DirectionVector[];
  geometry: ArrowGeometry;
  span: number;
  /** Receives the drawn name of each kind. */
  sprites: Map<string, THREE.Object3D>;
}) {
  const labels = useMemo(() => {
    const distance = arrowLabelDistance(geometry);
    const height = arrowLabelHeight(span);
    const tip = geometry.startOffset + geometry.length;
    return vectors.map((v) => {
      const label = labelTexture(DIRECTION_VECTOR_LABELS[v.kind], v.color);
      return {
        kind: v.kind,
        texture: label.texture,
        color: v.color,
        tip: [v.direction[0] * tip, v.direction[1] * tip, v.direction[2] * tip] as Vec3,
        position: [
          v.direction[0] * distance,
          v.direction[1] * distance,
          v.direction[2] * distance,
        ] as [number, number, number],
        scale: [height * label.aspect, height, height] as [number, number, number],
      };
    });
  }, [vectors, geometry, span]);

  const leaders = useRef<(THREE.Mesh | null)[]>([]);

  // Every frame, since turning the camera is what brings a name over the
  // spacecraft. The controls have moved the camera by now (priority -1), but its
  // matrices are only brought up to date when the scene is rendered.
  useFrame(({ camera }) => {
    const group = sprites.get(labels[0].kind)?.parent;
    if (group == null) return;
    camera.updateWorldMatrix(true, false);
    group.updateWorldMatrix(true, false);
    toCamera.multiplyMatrices(camera.matrixWorldInverse, group.matrixWorld);
    toGroup.copy(toCamera).invert();
    // The group may be drawn larger or smaller than its own units.
    const scale = toCamera.getMaxScaleOnAxis();
    const inCamera = (p: Vec3) => scratch.fromArray(p).applyMatrix4(toCamera).toArray();

    const placed = placeArrowLabels(
      labels.map(
        (label): ArrowLabel => ({
          name: inCamera(label.position),
          width: label.scale[0] * scale,
          height: label.scale[1] * scale,
          arrowTip: inCamera(label.tip),
        }),
      ),
      { center: inCamera([0, 0, 0]), radius: geometry.startOffset * scale },
      viewExtent(camera),
    );
    for (const [i, { at, leaderEnd }] of placed.entries()) {
      sprites.get(labels[i].kind)?.position.fromArray(at).applyMatrix4(toGroup);
      const leader = leaders.current[i];
      if (leader == null) continue;
      leader.visible = leaderEnd != null;
      if (leaderEnd == null) continue;
      const from = leaderFrom.fromArray(labels[i].tip);
      const along = scratch.fromArray(leaderEnd).applyMatrix4(toGroup).sub(from);
      const length = along.length();
      leader.position.copy(from).addScaledVector(along, 0.5);
      leader.scale.set(1, length, 1);
      leader.quaternion.setFromUnitVectors(LEADER_AXIS, along.divideScalar(length));
    }
  });

  return (
    <>
      {labels.map((label) => (
        <sprite
          key={label.kind}
          ref={(sprite) => {
            if (sprite == null) sprites.delete(label.kind);
            else sprites.set(label.kind, sprite);
          }}
          position={label.position}
          scale={label.scale}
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
      ))}
      {labels.map((label, i) => (
        <LabelLeader
          key={`${label.kind}-leader`}
          color={label.color}
          radius={geometry.shaftRadius * LEADER_RADIUS_RATIO}
          leaderRef={(leader) => {
            leaders.current[i] = leader;
          }}
        />
      ))}
    </>
  );
}

/**
 * The line from an arrow to its name, drawn only while the name is away from it.
 *
 * One unit long until it is placed. A mesh like the arrows themselves, since a GL
 * line is one pixel wide at any scale.
 */
function LabelLeader({
  color,
  radius,
  leaderRef,
}: {
  color: number;
  radius: number;
  leaderRef: (leader: THREE.Mesh | null) => void;
}) {
  return (
    <mesh ref={leaderRef} visible={false} renderOrder={LABEL_RENDER_ORDER}>
      <cylinderGeometry args={[radius, radius, 1, 6]} />
      <meshBasicMaterial
        color={color}
        transparent
        depthTest={false}
        depthWrite={false}
        toneMapped={false}
      />
    </mesh>
  );
}
