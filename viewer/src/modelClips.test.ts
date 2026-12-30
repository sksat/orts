import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { clipProgressAt, createModelInstance } from "./modelClips.js";

const DEPLOY = { clip: "Deploy", startSec: 100, durationSec: 40 };

describe("clipProgressAt", () => {
  it.each([
    [0, 0],
    [100, 0],
    [110, 0.25],
    [140, 1],
    [1e6, 1],
  ])("at t = %f s is %f of the way through", (t, expected) => {
    expect(clipProgressAt([DEPLOY], t).Deploy).toBeCloseTo(expected, 12);
  });

  it.each([
    ["startSec", { startSec: Number.NaN }],
    ["durationSec", { durationSec: 0 }],
    ["durationSec", { durationSec: -40 }],
    ["durationSec", { durationSec: Number.POSITIVE_INFINITY }],
  ])("throws naming %s for %o", (name, field) => {
    expect(() => clipProgressAt([{ ...DEPLOY, ...field }], 100)).toThrow(name);
  });

  it("is at the end from the start of the run for a clip that ended before it", () => {
    const before = { clip: "Deploy", startSec: -40, durationSec: 40 };
    expect(clipProgressAt([before], 0).Deploy).toBe(1);
  });
});

/** A hinge turning 0° → 90° about Z over `duration` s, as a glTF rotation channel. */
function hingeClip(name: string, target: string, duration = 2): THREE.AnimationClip {
  const h = Math.SQRT1_2;
  return new THREE.AnimationClip(name, duration, [
    new THREE.QuaternionKeyframeTrack(
      `${target}.quaternion`,
      [0, duration],
      [0, 0, 0, 1, 0, 0, h, h],
    ),
  ]);
}

/** A body with two hinges, the left one resting at 30° outside any clip. */
function spacecraft() {
  const scene = new THREE.Group();
  const left = new THREE.Object3D();
  left.name = "left";
  left.rotation.z = Math.PI / 6;
  const right = new THREE.Object3D();
  right.name = "right";
  scene.add(left, right);
  return scene;
}

/** Where the node's +X axis points, in degrees about Z. */
function hingeDeg(root: THREE.Object3D, index: number): number {
  const x = new THREE.Vector3(1, 0, 0).applyQuaternion(root.children[index].quaternion);
  return THREE.MathUtils.radToDeg(Math.atan2(x.y, x.x));
}

const LEFT = 0;
const RIGHT = 1;

describe("createModelInstance", () => {
  it("poses the hinge by progress, in any order, and holds the last frame", () => {
    const model = createModelInstance(spacecraft(), [hingeClip("Deploy", "left")]);
    for (const [progress, deg] of [
      [0, 0],
      [0.5, 45],
      [1, 90],
      [1, 90],
      [0.5, 45],
      [0, 0],
    ]) {
      model.setClipProgress({ Deploy: progress });
      expect(hingeDeg(model.object, LEFT)).toBeCloseTo(deg, 4);
    }
  });

  it("starts at the first keyframe of a clip that has none at time zero", () => {
    const clip = hingeClip("Deploy", "left");
    clip.tracks[0].shift(2);
    clip.resetDuration();
    const model = createModelInstance(spacecraft(), [clip]);
    for (const [progress, deg] of [
      [0, 0],
      [0.5, 45],
      [1, 90],
    ]) {
      model.setClipProgress({ Deploy: progress });
      expect(hingeDeg(model.object, LEFT)).toBeCloseTo(deg, 4);
    }
  });

  it("poses each copy on its own and leaves the loaded scene alone", () => {
    const scene = spacecraft();
    const clips = [hingeClip("Deploy", "left")];
    const a = createModelInstance(scene, clips);
    const b = createModelInstance(scene, clips);
    a.setClipProgress({ Deploy: 1 });
    b.setClipProgress({ Deploy: 0 });
    expect(hingeDeg(a.object, LEFT)).toBeCloseTo(90, 4);
    expect(hingeDeg(b.object, LEFT)).toBeCloseTo(0, 4);
    expect(hingeDeg(scene, LEFT)).toBeCloseTo(30, 4);
  });

  it("returns a node to where the glTF put it once its clip is no longer named", () => {
    const model = createModelInstance(spacecraft(), [hingeClip("Deploy", "left")]);
    model.setClipProgress({ Deploy: 1 });
    model.setClipProgress({});
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(30, 4);
  });

  it("leaves a clip out while its progress is not a number", () => {
    const model = createModelInstance(spacecraft(), [hingeClip("Deploy", "left")]);
    model.setClipProgress({ Deploy: Number.NaN });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(30, 4);
    model.setClipProgress({ Deploy: 1 });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(90, 4);
  });

  it("copies a skinned mesh with its own bones", () => {
    const bone = new THREE.Bone();
    bone.name = "hinge";
    const mesh = new THREE.SkinnedMesh(new THREE.BufferGeometry(), new THREE.MeshBasicMaterial());
    mesh.add(bone);
    mesh.bind(new THREE.Skeleton([bone]));
    const scene = new THREE.Group().add(mesh);

    const { object } = createModelInstance(scene, []);
    const copy = object.children[0] as THREE.SkinnedMesh;
    expect(copy.skeleton.bones[0]).toBe(copy.children[0]);
    expect(copy.skeleton.bones[0]).not.toBe(bone);
  });

  it("moves a node the glTF gave no name", () => {
    const scene = spacecraft();
    scene.children[LEFT].name = "";
    const clip = hingeClip("Deploy", scene.children[LEFT].uuid);
    const model = createModelInstance(scene, [clip]);
    model.setClipProgress({ Deploy: 1 });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(90, 4);
  });

  it("shows clips that move different nodes at once", () => {
    const clips = [hingeClip("Left", "left"), hingeClip("Right", "right", 5)];
    const model = createModelInstance(spacecraft(), clips);
    model.setClipProgress({ Left: 1, Right: 0.5 });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(90, 4);
    expect(hingeDeg(model.object, RIGHT)).toBeCloseTo(45, 4);
  });

  it("leaves out a clip that moves what an earlier one moves, and says so once", () => {
    const warnings: string[] = [];
    const clips = [hingeClip("Deploy", "left"), hingeClip("Track", "left")];
    const model = createModelInstance(spacecraft(), clips, (m) => warnings.push(m));
    model.setClipProgress({ Deploy: 1, Track: 0 });
    model.setClipProgress({ Deploy: 1, Track: 0.1 });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(90, 4);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain('"Track"');
  });

  it("shows neither of two clips with one name", () => {
    const warnings: string[] = [];
    const clips = [hingeClip("Deploy", "left"), hingeClip("Deploy", "right")];
    const model = createModelInstance(spacecraft(), clips, (m) => warnings.push(m));
    model.setClipProgress({ Deploy: 1 });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(30, 4);
    expect(hingeDeg(model.object, RIGHT)).toBeCloseTo(0, 4);
    expect(warnings).toHaveLength(1);
  });

  it("chooses between clips on one node by their order in the glTF, not in the request", () => {
    // A record lists the key "2" first however it was written.
    const clips = [hingeClip("Deploy", "left"), hingeClip("2", "left")];
    const model = createModelInstance(spacecraft(), clips, () => {});
    model.setClipProgress({ Deploy: 1, 2: 0 });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(90, 4);
  });

  it("keeps drawing a skinned mesh that a clip moves out of its first bounds", () => {
    const bone = new THREE.Bone();
    bone.name = "hinge";
    const geometry = new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(1, 0, 0)]);
    geometry.setAttribute("skinIndex", new THREE.Uint8BufferAttribute([0, 0, 0, 0], 4));
    geometry.setAttribute("skinWeight", new THREE.Float32BufferAttribute([1, 0, 0, 0], 4));
    const mesh = new THREE.SkinnedMesh(geometry, new THREE.MeshBasicMaterial());
    mesh.add(bone);
    mesh.bind(new THREE.Skeleton([bone]));
    const slide = new THREE.AnimationClip("Slide", 1, [
      new THREE.VectorKeyframeTrack("hinge.position", [0, 1], [100, 0, 0, 0, 0, 0]),
    ]);
    const model = createModelInstance(new THREE.Group().add(mesh), [slide]);
    const copy = model.object.children[0] as THREE.SkinnedMesh;
    const camera = new THREE.OrthographicCamera(-5, 5, 5, -5, -5, 5);
    const frustum = new THREE.Frustum().setFromProjectionMatrix(camera.projectionMatrix);
    // As WebGLRenderer decides it.
    const drawn = () => {
      model.object.updateMatrixWorld(true);
      return !copy.frustumCulled || frustum.intersectsObject(copy);
    };
    model.setClipProgress({ Slide: 0 });
    drawn();
    model.setClipProgress({ Slide: 1 });
    expect(drawn()).toBe(true);
  });

  it("culls by bounds a clip may have outgrown only while no clip is shown", () => {
    const geometry = new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(1, 0, 0)]);
    geometry.morphAttributes.position = [new THREE.Float32BufferAttribute([0, 1, 0], 3)];
    const scene = new THREE.Group().add(new THREE.Mesh(geometry), new THREE.Mesh());
    scene.children[0].name = "panel";
    const bend = new THREE.AnimationClip("Bend", 1, [
      new THREE.NumberKeyframeTrack("panel.morphTargetInfluences", [0, 1], [0, 2]),
    ]);
    const model = createModelInstance(scene, [bend]);
    const culled = () => model.object.children.map((mesh) => mesh.frustumCulled);
    expect(culled()).toEqual([true, true]);
    model.setClipProgress({ Bend: 1 });
    expect(culled()).toEqual([false, true]);
    model.setClipProgress({});
    expect(culled()).toEqual([true, true]);
  });

  it("names the clips the model has when asked for one it does not", () => {
    const warnings: string[] = [];
    const model = createModelInstance(spacecraft(), [hingeClip("Deploy", "left")], (m) =>
      warnings.push(m),
    );
    model.setClipProgress({ deploy: 1 });
    expect(hingeDeg(model.object, LEFT)).toBeCloseTo(30, 4);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain('"Deploy"');
  });
});
