import * as THREE from "three";
import { clone as cloneSkinned } from "three/examples/jsm/utils/SkeletonUtils.js";

/**
 * When an animation clip of a satellite's glTF model plays, in the satellite's
 * own sample time. The clip is stretched to `durationSec`: it is at its first
 * frame until `startSec`, and at its last from `startSec + durationSec` on.
 */
export interface ModelClipSchedule {
  /** Name of the animation clip in the glTF. */
  clip: string;
  /** Seconds since the simulation epoch; negative when it began before it. */
  startSec: number;
  /** Seconds from the clip's first frame to its last (> 0). */
  durationSec: number;
}

/**
 * How far through each animation clip of its glTF a model is, by clip name: 0 is
 * the clip's first frame and 1 its last.
 */
export type ModelClipProgress = Readonly<Record<string, number>>;

/**
 * How far through its scheduled clips a model is at `timeSec`. A function of the
 * time alone, so that seeking, pausing and replaying show the same model at the
 * same time. Throws on a start that is not finite or a duration that is not
 * positive, which say nothing about where the clip is.
 */
export function clipProgressAt(
  schedule: readonly ModelClipSchedule[],
  timeSec: number,
): ModelClipProgress {
  return Object.fromEntries(
    schedule.map(({ clip, startSec, durationSec }) => {
      if (!Number.isFinite(startSec)) {
        throw new Error(`clip "${clip}": startSec must be finite (got ${startSec})`);
      }
      if (!(Number.isFinite(durationSec) && durationSec > 0)) {
        throw new Error(`clip "${clip}": durationSec must be positive (got ${durationSec})`);
      }
      return [clip, THREE.MathUtils.clamp((timeSec - startSec) / durationSec, 0, 1)];
    }),
  );
}

/** One drawn copy of a model, with its clips. */
export interface ModelInstance {
  object: THREE.Object3D;
  /**
   * Put every clip where `progress` says. A clip it does not name, or gives no
   * finite number for, leaves its nodes where the glTF put them. A clip that
   * cannot be shown — the model has none of that name or several, or it moves what
   * a clip before it in the glTF already moves — is left out, and reported through
   * `warn` when it is first asked for.
   */
  setClipProgress(progress: ModelClipProgress): void;
  /** Free what the copy does not share with the loaded scene. */
  dispose(): void;
}

/**
 * Copy a loaded model so that it can be posed on its own: satellites drawn with
 * one model share the loaded scene, and each is at its own time.
 */
export function createModelInstance(
  scene: THREE.Object3D,
  animations: readonly THREE.AnimationClip[],
  warn: (message: string) => void = (message) => console.warn(message),
): ModelInstance {
  // `Object3D.clone` would leave a skinned mesh bound to the bones of the loaded
  // scene, which stay where they are.
  const object = cloneSkinned(scene);
  // GLTFLoader addresses the tracks of a nameless node by its uuid, which the
  // copy does not keep. Tracks are looked up by name too, so it becomes the name.
  nameByOriginalUuid(scene, object);
  const skinned: THREE.SkinnedMesh[] = [];
  const bendable: THREE.Object3D[] = [];
  object.traverse((node) => {
    if (node instanceof THREE.SkinnedMesh) skinned.push(node);
    if (node instanceof THREE.SkinnedMesh || (node as THREE.Mesh).morphTargetInfluences) {
      bendable.push(node);
    }
  });

  const mixer = new THREE.AnimationMixer(object);
  let selection: string | null = null;
  let actions: THREE.AnimationAction[] = [];

  const select = (names: readonly string[]) => {
    mixer.stopAllAction();
    actions = [];
    const movedBy = new Map<string, string>();
    for (const name of names) {
      const count = animations.filter((clip) => clip.name === name).length;
      if (count === 1) continue;
      if (count > 1) {
        warn(
          `[SatelliteModel] not showing the animation "${name}": the model has ${count} of them`,
        );
        continue;
      }
      const known = animations.map((clip) => `"${clip.name}"`).join(", ") || "none";
      warn(`[SatelliteModel] the model has no animation "${name}" (it has: ${known})`);
    }
    // In the order of the glTF: the keys of a record do not keep the caller's
    // order when one is a number, and which clip is shown would change with it.
    for (const clip of animations) {
      const name = clip.name;
      if (!names.includes(name)) continue;
      if (animations.some((other) => other !== clip && other.name === name)) continue;
      // Two clips on one property would be averaged into a pose neither describes.
      const contested = clip.tracks.find((track) => movedBy.has(track.name));
      if (contested != null) {
        warn(
          `[SatelliteModel] not showing the animation "${name}": ` +
            `"${movedBy.get(contested.name)}" already moves "${contested.name}"`,
        );
        continue;
      }
      for (const track of clip.tracks) movedBy.set(track.name, name);
      const action = mixer.clipAction(clip);
      action.play();
      // Paused, the mixer evaluates the clip at the time it is given; a playing
      // action wraps its last frame round to its first.
      action.paused = true;
      actions.push(action);
    }
    // Three.js culls a mesh by bounds that do not follow a clip bending it with bones
    // or morph targets. Measuring each pose would cost more than drawing the model.
    for (const mesh of bendable) mesh.frustumCulled = actions.length === 0;
    // Measured again on the next frame, in case it is culled by them from here on.
    for (const mesh of skinned) mesh.boundingSphere = null;
  };

  return {
    object,
    setClipProgress(progress) {
      const names = Object.keys(progress).filter((name) => Number.isFinite(progress[name]));
      const key = JSON.stringify(names);
      if (key !== selection) {
        select(names);
        selection = key;
      }
      for (const action of actions) {
        const clip = action.getClip();
        const [first, last] = keyframeSpan(clip);
        const t = THREE.MathUtils.clamp(progress[clip.name], 0, 1);
        action.time = THREE.MathUtils.lerp(first, last, t);
      }
      mixer.update(0);
    },
    dispose() {
      // Bone textures are the copy's own; geometries and materials are shared.
      for (const mesh of skinned) mesh.skeleton.dispose();
    },
  };
}

/**
 * The times of a clip's first and last keyframes. A clip's time starts at 0, but
 * exporters write keyframes from where they are on the timeline.
 */
function keyframeSpan(clip: THREE.AnimationClip): [first: number, last: number] {
  const first = Math.min(...clip.tracks.map((track) => track.times[0]));
  return [Number.isFinite(first) ? first : 0, clip.duration];
}

function nameByOriginalUuid(original: THREE.Object3D, copy: THREE.Object3D): void {
  if (copy.name === "") copy.name = original.uuid;
  original.children.forEach((child, i) => {
    nameByOriginalUuid(child, copy.children[i]);
  });
}
