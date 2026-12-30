import { useEffect, useMemo } from "react";
import * as THREE from "three";
import type { Quat } from "../displayFrame.js";
import { discRadius, distinctPlates, type SurfacePanel } from "../surfaceForces.js";

const PLATE_COLOR = 0x9aa4b5;
const EDGE_COLOR = 0xdde3ee;

/** Seen through, so that the model the plates are drawn over stays readable. */
const OVERLAY_OPACITY = 0.18;

/**
 * How much nearer to the camera an overlay is than where it is drawn, as a fraction
 * of the distance. A panel that matches the model lies in its surface, where the two
 * would take turns being in front.
 */
const OVERLAY_LIFT = 0.002;

const DISC_SEGMENTS = 48;

/** Moves each vertex along the line of sight, which leaves it where it is on screen. */
const lift: THREE.Material["onBeforeCompile"] = (shader) => {
  shader.vertexShader = shader.vertexShader.replace(
    "#include <project_vertex>",
    `#include <project_vertex>
    gl_Position = projectionMatrix * vec4(mvPosition.xyz * ${1 - OVERLAY_LIFT}, 1.0);`,
  );
};

/**
 * The outline of a panel around its centre. One whose outline nobody stated is a
 * disc of its area: any polygon would claim an edge that is not known.
 */
function outline(panel: SurfacePanel): THREE.Vector3[] {
  if (panel.corners) return panel.corners.map((c) => new THREE.Vector3(...c));
  const turn = new THREE.Quaternion().setFromUnitVectors(
    new THREE.Vector3(0, 0, 1),
    new THREE.Vector3(...panel.normal),
  );
  const center = new THREE.Vector3(...panel.center);
  const radius = discRadius(panel);
  return Array.from({ length: DISC_SEGMENTS }, (_, i) => {
    const angle = (i / DISC_SEGMENTS) * 2 * Math.PI;
    return new THREE.Vector3(Math.cos(angle) * radius, Math.sin(angle) * radius, 0)
      .applyQuaternion(turn)
      .add(center);
  });
}

function plateGeometry(panel: SurfacePanel): {
  face: THREE.BufferGeometry;
  edge: THREE.BufferGeometry;
} {
  const points = outline(panel);
  const face = new THREE.BufferGeometry().setFromPoints(points);
  face.setIndex(Array.from({ length: points.length - 2 }, (_, i) => [0, i + 1, i + 2]).flat());
  face.computeVertexNormals();
  return { face, edge: new THREE.BufferGeometry().setFromPoints(points) };
}

/**
 * The flat panels the simulation computes drag and radiation pressure on, in place
 * of the spacecraft's marker or, `overlay`, over its 3D model.
 */
export function PanelSurface({
  panels,
  quaternion,
  scale,
  overlay = false,
}: {
  panels: readonly SurfacePanel[];
  /** Body-to-display quaternion [w, x, y, z]. */
  quaternion: Quat;
  /** Scene units per metre. */
  scale: number;
  overlay?: boolean;
}) {
  const plates = useMemo(() => distinctPlates(panels).map(plateGeometry), [panels]);
  useEffect(
    () => () => {
      for (const { face, edge } of plates) {
        face.dispose();
        edge.dispose();
      }
    },
    [plates],
  );
  const [w, x, y, z] = quaternion;
  return (
    <group name="panels" quaternion={[x, y, z, w]} scale={scale}>
      {plates.map(({ face, edge }) => (
        <group key={face.id}>
          <mesh geometry={face}>
            <meshLambertMaterial
              color={PLATE_COLOR}
              side={THREE.DoubleSide}
              transparent={overlay}
              opacity={overlay ? OVERLAY_OPACITY : 1}
              depthWrite={!overlay}
              {...(overlay ? { onBeforeCompile: lift } : {})}
            />
          </mesh>
          <lineLoop geometry={edge}>
            <lineBasicMaterial color={EDGE_COLOR} {...(overlay ? { onBeforeCompile: lift } : {})} />
          </lineLoop>
        </group>
      ))}
    </group>
  );
}
