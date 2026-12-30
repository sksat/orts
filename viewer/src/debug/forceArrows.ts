/**
 * Dev/E2E-only registry of the force arrows a scene drew, by spacecraft.
 *
 * As with {@link registerDirectionVectors}, what is published is measured from the
 * scene graph: where an arrow starts and ends in world axes, not the force it was
 * given. No-op outside dev builds.
 */
import * as THREE from "three";
import { IS_DEV } from "../env.js";

/** One drawn arrow, in world (scene) axes. */
export interface DebugForceArrow {
  /** `drag` for the whole of a force, `drag:3` for its part on panel 3. */
  name: string;
  tail: [number, number, number];
  tip: [number, number, number];
}

type RootGetter = () => THREE.Object3D | null;

interface DebugWindow extends Record<string, unknown> {
  __debug_force_arrow_registry?: Map<string, RootGetter>;
  __debug_get_force_arrows?: (id: string) => DebugForceArrow[] | null;
}

/** An arrow is built along +Y, so its ends are those of its box in its own axes. */
function measure(root: THREE.Object3D): DebugForceArrow[] {
  root.updateWorldMatrix(true, true);
  const arrows: DebugForceArrow[] = [];
  root.traverse((object) => {
    if (!object.name.startsWith("arrow:")) return;
    const box = new THREE.Box3();
    for (const mesh of object.children) {
      if (!(mesh instanceof THREE.Mesh)) continue;
      mesh.geometry.computeBoundingBox();
      box.union(mesh.geometry.boundingBox.clone().applyMatrix4(mesh.matrix));
    }
    const end = (y: number) => object.localToWorld(new THREE.Vector3(0, y, 0)).toArray();
    arrows.push({
      name: object.name.slice("arrow:".length),
      tail: end(box.min.y),
      tip: end(box.max.y),
    });
  });
  return arrows;
}

export function registerForceArrows(id: string, getRoot: RootGetter): () => void {
  if (!IS_DEV) return () => {};
  const w = window as unknown as DebugWindow;
  w.__debug_force_arrow_registry ??= new Map();
  const registry = w.__debug_force_arrow_registry;
  w.__debug_get_force_arrows ??= (key) => {
    const root = registry.get(key)?.();
    return root == null ? null : measure(root);
  };
  registry.set(id, getRoot);
  return () => {
    registry.delete(id);
  };
}
