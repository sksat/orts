/**
 * The published `AttitudeViewer`, mounted on its own.
 *
 * `attitude-view.spec.ts` drives the app; this drives the seam an embedder uses.
 * Between them sits everything the app happens to configure correctly: prop
 * wiring, WASM readiness, the frame fallbacks, and whether the arrows and the
 * spacecraft reach the scene graph at all.
 *
 * Assertions read the *rendered* scene graph through the dev hooks rather than
 * pixels — a frame invariant ("body +X points along scene +Y") is immune to the
 * ±q sign ambiguity, and a few triangles on a dark background make a poor pixel
 * test. See .claude/skills/playwright-viewer-testing.
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";
import { drawnExtentForSpan, NOMINAL_SPACECRAFT_SPAN } from "../src/spacecraftScale.js";
import { DEPLOYABLE_MODEL, paddleAngles } from "./paddle.js";

test.describe.configure({ mode: "parallel" });

/** The fixture's own id, which is what the debug registries are keyed by. */
const SAT = "fixture-sat";

/** Epoch used wherever the Sun has to be computable (UTC JD). */
const EPOCH = 2460000.5;

/** Equatorial circular orbit at +X: radial +X, in-track +Y, cross-track +Z. */
const POSITION = "7000,0,0";
const VELOCITY = "0,7.546,0";

type Drawn = { kind: string; direction: [number, number, number]; distance: number };

async function open(page: Page, query: string) {
  await page.goto(`/fixtures/attitude-viewer.html?${query}`, { waitUntil: "load" });
  await expect(page.locator("canvas")).toBeVisible();
  // The spacecraft appears once React has mounted the scene and the group's ref
  // is attached; the hook's presence is what says so.
  await expect
    .poll(
      () =>
        page.evaluate(
          (id) =>
            typeof window.__debug_get_sat_world_quat === "function" &&
            window.__debug_get_sat_world_quat(id) != null,
          SAT,
        ),
      { timeout: 15000 },
    )
    .toBe(true);
}

interface CameraView {
  position: [number, number, number];
  forward: [number, number, number];
  near: number;
  far: number;
}

/** The rendered camera, after R3F's `lookAt` and the initial fit have moved it. */
async function cameraView(page: Page): Promise<CameraView> {
  const view = await page.evaluate(() => {
    const w = window as unknown as { __debug_get_camera_view?: () => CameraView | null };
    return w.__debug_get_camera_view?.() ?? null;
  });
  if (view == null) throw new Error("no camera hook: the probe did not register");
  return view;
}

/**
 * What the scene actually draws, counted from the live graph. An object hidden for
 * now, such as the line to an arrow's name that was moved, is left out.
 *
 * The quaternion registry hands back the spacecraft's `Object3D`, and walking
 * `.parent` from it reaches the scene root — `canvas.__r3f` is null, so this is
 * the way in. See .claude/skills/playwright-viewer-testing.
 */
async function sceneInventory(page: Page) {
  return await page.evaluate((id) => {
    const w = window as unknown as {
      __debug_sat_quat_registry?: Map<string, () => { parent: unknown } | null>;
      __debug_direction_vector_registry?: Map<
        string,
        () => { origin: { parent: unknown } | null }[]
      >;
    };
    // The arrows' registry is the way in when the attitude was refused: no
    // attitude hook is registered then, and walking `.parent` from either
    // reaches the same scene root.
    const start =
      w.__debug_sat_quat_registry?.get(id)?.() ??
      w.__debug_direction_vector_registry?.get(id)?.()?.[0]?.origin;
    if (start == null) return null;
    type Node = {
      type: string;
      parent: Node | null;
      children: Node[];
      visible: boolean;
      material?: { depthTest?: boolean };
      renderOrder?: number;
    };
    let root = start as unknown as Node;
    while (root.parent != null) root = root.parent;
    const counts: Record<string, number> = {};
    const sprites: { depthTest: boolean; renderOrder: number }[] = [];
    const meshGeometries: string[] = [];
    const walk = (node: Node) => {
      if (!node.visible) return;
      counts[node.type] = (counts[node.type] ?? 0) + 1;
      if (node.type === "Mesh") {
        const geo = (node as unknown as { geometry?: { type?: string } }).geometry;
        meshGeometries.push(geo?.type ?? "?");
      }
      if (node.type === "Sprite") {
        sprites.push({
          depthTest: node.material?.depthTest ?? true,
          renderOrder: node.renderOrder ?? 0,
        });
      }
      for (const child of node.children) walk(child);
    };
    walk(root);
    return { counts, sprites, meshGeometries };
  }, SAT);
}

/** Rendered body axis `axis` in scene coordinates, from the world quaternion. */
async function bodyAxisInScene(page: Page, axis: 0 | 1 | 2) {
  const q = await page.evaluate((id) => window.__debug_get_sat_world_quat?.(id), SAT);
  if (q == null) throw new Error("no rendered attitude");
  const [x, y, z, w] = q;
  const cols: [number, number, number][] = [
    [1 - 2 * (y * y + z * z), 2 * (x * y + z * w), 2 * (x * z - y * w)],
    [2 * (x * y - z * w), 1 - 2 * (x * x + z * z), 2 * (y * z + x * w)],
    [2 * (x * z + y * w), 2 * (y * z - x * w), 1 - 2 * (x * x + y * y)],
  ];
  return cols[axis];
}

async function drawnArrows(page: Page): Promise<Drawn[]> {
  return await page.evaluate(
    (id) => (window.__debug_get_direction_vectors?.(id) ?? []) as Drawn[],
    SAT,
  );
}

/**
 * Wait until the arika WASM has loaded.
 *
 * Before it does, a body-fixed frame falls back to inertial and no body has a
 * Sun direction — the same picture the fallbacks produce on purpose. A test about
 * either has to start from readiness, or it passes for the wrong reason.
 */
async function waitForArika(page: Page) {
  await expect
    .poll(() => page.evaluate(() => window.__fixture_arika_ready?.() ?? false), { timeout: 15000 })
    .toBe(true);
}

/**
 * Wait until exactly these arrow kinds are drawn.
 *
 * The Sun's arrow appears only once the arika WASM has loaded — the scene asks
 * it whether this body has an ephemeris, and the answer before it is ready is
 * "no". So a set of arrows is something to wait for, and asserting an arrow's
 * *absence* means first waiting for the ones that should be there.
 */
async function expectArrows(page: Page, kinds: string[]) {
  await expect
    .poll(async () => (await drawnArrows(page)).map((a) => a.kind).sort(), { timeout: 15000 })
    .toEqual([...kinds].sort());
}

test("inertial: the delivered attitude reaches the scene unchanged", async ({ page }) => {
  // +90° about Z maps body +X onto inertial +Y, and the inertial view's scene
  // axes *are* the inertial axes.
  await open(page, `epoch=${EPOCH}`);
  const bodyX = await bodyAxisInScene(page, 0);
  expect(bodyX[0]).toBeCloseTo(0, 2);
  expect(bodyX[1]).toBeCloseTo(1, 2);
  expect(bodyX[2]).toBeCloseTo(0, 2);
});

test("local orbital: nadir is drawn on scene -Z, whatever the orbit phase", async ({ page }) => {
  // The viewer's basis is [in-track, cross-track, radial], so radial is scene +Z
  // and nadir — its negative — is exactly scene -Z. Nothing about the phase
  // enters, which is the point of asserting it here.
  await open(
    page,
    `orientation=localOrbital&epoch=${EPOCH}&position=${POSITION}&velocity=${VELOCITY}`,
  );
  await expectArrows(page, ["nadir", "sun"]);
  const arrows = await drawnArrows(page);
  const nadir = arrows.find((a) => a.kind === "nadir");
  expect(nadir, "the local-orbital view draws nadir").toBeDefined();
  if (nadir == null) return;
  expect(nadir.direction[0]).toBeCloseTo(0, 2);
  expect(nadir.direction[1]).toBeCloseTo(0, 2);
  expect(nadir.direction[2]).toBeCloseTo(-1, 2);
});

test("no epoch: the Sun arrow is left out rather than guessed", async ({ page }) => {
  // Establish that arrows do reach this scene, so the absence below means the
  // Sun was dropped and not that the whole subtree failed to mount.
  await open(page, `epoch=${EPOCH}&position=${POSITION}`);
  await expectArrows(page, ["nadir", "sun"]);

  await open(page, `position=${POSITION}`);
  await expectArrows(page, ["nadir"]);
});

test("no position: nadir is left out, and the spacecraft still renders", async ({ page }) => {
  await open(page, `epoch=${EPOCH}`);
  await expectArrows(page, ["sun"]);
});

test("an unusable attitude draws no orientation at all", async ({ page }) => {
  // A zero quaternion names no rotation. The body axes are the thing that would
  // claim one, so they must be absent — and the request for an
  // orientation-revealing cube must not be honoured either.
  await page.goto(
    `/fixtures/attitude-viewer.html?epoch=${EPOCH}&attitude=0,0,0,0&shape=axes-cube`,
    { waitUntil: "load" },
  );
  await expect(page.locator("canvas")).toBeVisible();
  // The epoch means this scene draws the Sun. Waiting for that arrow establishes
  // that the subtree mounted, so the absence below is the attitude being refused
  // and not a scene that never arrived.
  await expectArrows(page, ["sun"]);
  const quat = await page.evaluate((id) => window.__debug_get_sat_world_quat?.(id) ?? null, SAT);
  expect(quat, "no body axes are registered without an attitude").toBeNull();

  // The cube was asked for by name, so declining to choose it is not enough: the
  // request has to be refused. Here the sphere can be named as well as the cube
  // denied — the attitude scene holds no central body, so a sphere in it is the
  // marker.
  const inventory = await sceneInventory(page);
  expect(inventory, "the scene graph should be reachable").not.toBeNull();
  expect(
    inventory?.meshGeometries,
    "a requested cube is refused with no attitude to show",
  ).not.toContain("BoxGeometry");
  expect(
    inventory?.meshGeometries,
    "the marker that looks the same from every side stands in",
  ).toContain("SphereGeometry");
});

test("body-fixed rotates the spacecraft about the scene's polar axis", async ({ page }) => {
  // The advertised body-fixed frame co-rotates with Earth: R_z(−ERA). Reading the
  // rendered body +X in both frames pins that without the test having to know the
  // angle — a rotation about Z leaves the z component and the length of the xy
  // part alone, and turns the xy part by something other than nothing. Skipping
  // the rotation, or applying it about the wrong axis, breaks one of the three.
  await open(page, `epoch=${EPOCH}`);
  await waitForArika(page);
  await expectArrows(page, ["sun"]);
  const inertial = await bodyAxisInScene(page, 0);

  await open(page, `orientation=bodyFixed&epoch=${EPOCH}`);
  await waitForArika(page);
  await expectArrows(page, ["sun"]);
  const bodyFixed = await bodyAxisInScene(page, 0);

  expect(bodyFixed[2], "a rotation about Z leaves the polar component").toBeCloseTo(inertial[2], 6);
  expect(
    Math.hypot(bodyFixed[0], bodyFixed[1]),
    "and the length of the equatorial part",
  ).toBeCloseTo(Math.hypot(inertial[0], inertial[1]), 6);
  const turned = Math.hypot(bodyFixed[0] - inertial[0], bodyFixed[1] - inertial[1]);
  expect(turned, "but turns it: an unrotated body-fixed frame is just inertial").toBeGreaterThan(
    0.01,
  );
});

test("a body-fixed request for a body the viewer cannot rotate falls back", async ({ page }) => {
  // `earth_rotation_angle` is Earth's angle; using it for Mars would be a wrong
  // picture rather than a missing one. The fallback is inertial, where +90° about
  // Z still puts body +X on scene +Y.
  await open(page, `orientation=bodyFixed&body=mars&epoch=${EPOCH}`);
  // Mars has an ephemeris, so its Sun arrow appearing says the module is loaded:
  // without that wait this would read the pre-WASM inertial fallback and pass
  // even if a loaded Mars were rotated by Earth's angle.
  await waitForArika(page);
  await expectArrows(page, ["sun"]);
  const bodyX = await bodyAxisInScene(page, 0);
  expect(bodyX[1]).toBeCloseTo(1, 2);
});

test("with controls disabled the camera still faces the spacecraft", async ({ page }) => {
  // Reported twice as a defect: with no `OrbitControls` mounted, the offset
  // default camera was said to keep its −Z view direction and leave the origin
  // outside the frustum. Measured here instead of argued: R3F applies
  // `lookAt(0, 0, 0)` to a camera it builds from props, and the initial fit only
  // scales the position along that same ray.
  await open(page, `epoch=${EPOCH}&controls=0`);
  const view = await cameraView(page);
  const distance = Math.hypot(...view.position);
  expect(distance, "the camera sits away from the spacecraft").toBeGreaterThan(1);
  // The camera looks along the ray from its position to the origin.
  const toOrigin = view.position.map((c) => -c / distance);
  const dot =
    toOrigin[0] * view.forward[0] + toOrigin[1] * view.forward[1] + toOrigin[2] * view.forward[2];
  expect(dot).toBeCloseTo(1, 3);
  // And the frustum reaches the spacecraft: a far plane short of the camera's own
  // distance would clip the origin however well the camera is aimed.
  expect(view.far).toBeGreaterThan(distance);
  expect(view.near).toBeLessThan(distance);
});

test("a near plane past the scene pulls the camera back instead of blanking it", async ({
  page,
}) => {
  // `near` reaches the camera from a public prop, chosen without knowing this
  // view's scale. Ten spans is a perfectly good frustum that the default framing
  // — some seven spans out — leaves entirely behind the near plane, so the fit
  // has to clear it as well as fit the viewport.
  const near = 10;
  await open(page, `epoch=${EPOCH}&near=${near}&controls=0`);
  const view = await cameraView(page);
  expect(view.near, "the prop reached the camera").toBeCloseTo(near, 6);

  const distance = Math.hypot(...view.position);
  const extent = drawnExtentForSpan(NOMINAL_SPACECRAFT_SPAN);
  // The whole drawn sphere sits between the planes, so something is on screen.
  expect(distance - extent).toBeGreaterThanOrEqual(near);
  expect(view.far).toBeGreaterThanOrEqual(distance + extent);
});

test("a near plane the scene cannot be resolved against falls back to the default", async ({
  page,
}) => {
  // Past 1e17 spans the drawn extent rounds away against the near plane — adding
  // it changes nothing — so no camera distance can put the spacecraft between
  // the planes, and a position fitted for that plane squares to infinity when
  // its length is taken. The framing reverts rather than compute with it.
  await open(page, `epoch=${EPOCH}&near=1e17&controls=0`);
  const view = await cameraView(page);
  expect(view.near, "the unusable near plane was replaced").toBeLessThan(1);
  const distance = Math.hypot(...view.position);
  expect(Number.isFinite(distance)).toBe(true);
  expect(Number.isFinite(view.far)).toBe(true);
  expect(view.far).toBeGreaterThan(distance);
  expect(view.near).toBeLessThan(distance - drawnExtentForSpan(NOMINAL_SPACECRAFT_SPAN));
});

test("an extreme zoom leaves the camera somewhere Three.js can measure", async ({ page }) => {
  // `zoom: 1e200` narrows the effective field of view to 5.3e-199°, which the fit
  // would answer with a distance of 6.5e200 spans — past what the view matrix can
  // carry to the GPU. Its projection coefficient, 2.1e200, is past that too, so
  // the guard replaces the zoom; either way the camera has to end up somewhere
  // the renderer can place it.
  await open(page, `epoch=${EPOCH}&zoom=1e200&controls=0`);
  const view = await cameraView(page);
  const distance = Math.hypot(...view.position);
  expect(Number.isFinite(distance), `camera at ${view.position}`).toBe(true);
  expect(Number.isFinite(view.far), `far plane ${view.far}`).toBe(true);
  expect(view.far).toBeGreaterThan(distance);
  expect(distance).toBeGreaterThan(0);
});

test("a caller's own camera position still gets a far plane that reaches the scene", async ({
  page,
}) => {
  // Supplying a position takes the *distance* out of the viewer's hands, not the
  // depth range: 200 spans out with the default far plane of 100 leaves the
  // spacecraft behind it, so the canvas is blank from a camera aimed correctly at
  // it. The camera stays where the caller put it and the far plane opens.
  await open(page, `epoch=${EPOCH}&campos=200,0,0&controls=0`);
  const view = await cameraView(page);
  const distance = Math.hypot(...view.position);
  expect(distance, "the caller's distance is kept").toBeCloseTo(200, 3);
  expect(view.far, "the far plane reaches past the spacecraft").toBeGreaterThan(distance);
});

test("arrows start at the marker when a registered model is not the thing drawn", async ({
  page,
}) => {
  // Two scenes that draw the same thing. `ISS` matches the model registry, so a
  // model exists for that spacecraft — but a zero quaternion is no attitude, and
  // a model at its own default orientation would read as a measured one, so both
  // scenes fall back to the sphere marker. The arrows therefore have to reach
  // exactly as far in both. Keyed on the registry knowing a model rather than on
  // one being drawn, the named scene starts its arrows at the model's envelope
  // and they reach 0.37 spans further than the sphere they are drawn against.
  const reach = async (query: string) => {
    // Not through `open`: it waits for the body-axis hook, which a spacecraft
    // with no usable attitude never registers. The Sun arrow says the scene
    // mounted.
    await page.goto(`/fixtures/attitude-viewer.html?${query}`, { waitUntil: "load" });
    await expect(page.locator("canvas")).toBeVisible();
    await expectArrows(page, ["sun"]);
    const sun = (await drawnArrows(page)).find((a) => a.kind === "sun");
    if (sun == null) throw new Error("no Sun arrow was drawn");
    return sun.distance;
  };

  const registered = await reach(`epoch=${EPOCH}&attitude=0,0,0,0&name=ISS`);
  const plain = await reach(`epoch=${EPOCH}&attitude=0,0,0,0`);
  expect(registered, "both scenes draw a sphere, so both arrows reach the same").toBeCloseTo(
    plain,
    6,
  );
});

/**
 * Camera distance the way Three.js measures it, by summing the squared
 * components. `Math.hypot` scales first and lands a bit-level step away, which is
 * enough to make an assertion about a far plane derived from the other formula
 * fail by one ULP.
 */
function renderedDistance(position: readonly number[]): number {
  return Math.sqrt(position[0] ** 2 + position[1] ** 2 + position[2] ** 2);
}

/** Dolly the camera out until `past` spans, or fail the poll trying. */
async function dollyPast(page: Page, past: number) {
  await page.locator("canvas").hover();
  await expect
    .poll(
      async () => {
        for (let i = 0; i < 10; i++) await page.mouse.wheel(0, 240);
        const view = await cameraView(page);
        return Math.hypot(...view.position) > past;
      },
      { timeout: 20000 },
    )
    .toBe(true);
}

test("the far plane follows the camera out, instead of clipping the scene away", async ({
  page,
}) => {
  // `OrbitControls` dollies without a limit while the scene sits at the origin,
  // so a viewer who scrolls past the far plane would lose the whole picture at
  // once rather than watch it get small. This plane is the viewer's own default,
  // which makes keeping up with the camera its job.
  await open(page, `epoch=${EPOCH}`);
  const before = await cameraView(page);
  await dollyPast(page, before.far);

  const after = await cameraView(page);
  const distance = renderedDistance(after.position);
  expect(after.far, "the far plane is still beyond the scene").toBeGreaterThanOrEqual(
    distance + drawnExtentForSpan(NOMINAL_SPACECRAFT_SPAN),
  );
});

test("a caller's own far plane is left where they put it", async ({ page }) => {
  // The other half of that rule. A depth range someone chose is theirs, including
  // a tight one they chose on purpose, and the viewer has no business widening it
  // just because the camera moved.
  await open(page, `epoch=${EPOCH}&far=12`);
  expect((await cameraView(page)).far, "the caller's plane is in effect").toBeCloseTo(12, 6);
  await dollyPast(page, 12);
  expect((await cameraView(page)).far, "and it stays where they put it").toBeCloseTo(12, 6);
});

test("both triads are drawn as meshes with letters, and no GL lines remain", async ({ page }) => {
  // The point of the whole axis rework: WebGL ignores `linewidth`, so an
  // `AxesHelper`'s lines are one pixel wide however close the camera gets, and a
  // static picture gives a reader nothing to tell the axes apart by. The
  // quaternion hook reads the spacecraft group's transform, so it passes just the
  // same if the triads regress to lines or lose their letters — this counts what
  // is in the scene instead.
  await open(page, `epoch=${EPOCH}`);
  // The Sun's arrow waits on the WASM ephemeris, and it is part of the count
  // below; taking the inventory before it mounts would count 13 meshes and pass
  // for the wrong reason.
  await expectArrows(page, ["sun"]);

  const scene = await sceneInventory(page);
  expect(scene, "the scene graph should be reachable").not.toBeNull();
  if (scene == null) return;

  // Six letters — X, Y and Z on the body triad and on the reference frame's — and
  // one name per arrow, which is what the scene has instead of a legend entry.
  const arrows = await drawnArrows(page);
  expect(scene.counts.Sprite, "a letter per axis and a name per arrow").toBe(6 + arrows.length);
  // Each is drawn last and without a depth test, so text on an axis or an arrow
  // pointing away from the reader stays readable rather than buried in the
  // spacecraft.
  for (const sprite of scene.sprites) {
    expect(sprite.depthTest).toBe(false);
    expect(sprite.renderOrder).toBeGreaterThan(0);
  }

  // Every arrow is a shaft and a head: six axes across the two triads plus the
  // Sun's, so seven of each. The marker is the box that reveals orientation.
  const geometries = scene.meshGeometries;
  expect(
    geometries.filter((g) => g === "CylinderGeometry"),
    "one shaft per arrow",
  ).toHaveLength(7);
  expect(
    geometries.filter((g) => g === "ConeGeometry"),
    "one head per arrow",
  ).toHaveLength(7);
  expect(
    geometries.filter((g) => g === "BoxGeometry"),
    "the marker",
  ).toHaveLength(1);
  expect(scene.counts.AxesHelper ?? 0, "no 1px triad is left").toBe(0);
  expect(scene.counts.LineSegments ?? 0, "and no GL lines at all").toBe(0);
});

test("a body with no Sun ephemeris draws no Sun arrow", async ({ page }) => {
  // Uranus has no elements in arika, and `sun_direction_from_body` answers +X
  // there — a guess the view must not draw.
  await open(page, `body=uranus&epoch=${EPOCH}&position=${POSITION}`);
  // In *this* document: the module is loaded, and the Sun arrow is still absent.
  // Checking Earth in a later document would prove nothing about this one, since
  // every body lacks the arrow until arika arrives.
  await waitForArika(page);
  await expectArrows(page, ["nadir"]);

  // Earth, for contrast: the same page does draw the Sun once loaded.
  await open(page, `body=earth&epoch=${EPOCH}&position=${POSITION}`);
  await expectArrows(page, ["nadir", "sun"]);
});

test("the spacecraft is drawn with the model it was given, one span across", async ({ page }) => {
  const model = path.join(
    path.dirname(fileURLToPath(import.meta.url)),
    "../fixtures/test-spacecraft.gltf",
  );
  await page.route("**/given.gltf", (route) =>
    route.fulfill({ path: model, contentType: "model/gltf+json" }),
  );
  const nativeSpan = 40;
  await open(page, `position=${POSITION}&model=/given.gltf&modelSpan=${nativeSpan}`);

  /** World scale of the loaded model, found from the scene the arrows are in. */
  const scale = () =>
    page.evaluate((id) => {
      type Node = {
        name: string;
        parent: Node | null;
        children: Node[];
        matrixWorld: { elements: number[] };
      };
      const w = window as unknown as {
        __debug_direction_vector_registry?: Map<string, () => { origin: Node | null }[]>;
      };
      let root = w.__debug_direction_vector_registry?.get(id)?.()?.[0]?.origin;
      if (root == null) return Number.NaN;
      while (root.parent != null) root = root.parent;
      const find = (node: Node): Node | undefined =>
        node.name === "test-spacecraft"
          ? node
          : node.children.map(find).find((found) => found != null);
      const found = find(root);
      return found ? Math.hypot(...found.matrixWorld.elements.slice(0, 3)) : Number.NaN;
    }, SAT);
  await expect.poll(scale, { timeout: 20000 }).toBeCloseTo(NOMINAL_SPACECRAFT_SPAN / nativeSpan, 9);
});

test("the spacecraft's moving parts are where they were given", async ({ page }) => {
  await page.route("**/deployable.gltf", (route) =>
    route.fulfill({ path: DEPLOYABLE_MODEL, contentType: "model/gltf+json" }),
  );
  await open(page, `position=${POSITION}&model=/deployable.gltf&deploy=0.5`);
  await expect
    .poll(async () => (await paddleAngles(page, SAT)).map(Math.round), { timeout: 20000 })
    .toEqual([45]);
});

test("a canvas that draws on request shows moving parts where they are moved to", async ({
  page,
}) => {
  await page.route("**/deployable.gltf", (route) =>
    route.fulfill({ path: DEPLOYABLE_MODEL, contentType: "model/gltf+json" }),
  );
  await open(
    page,
    `position=${POSITION}&model=/deployable.gltf&deploy=0&controls=0&frameloop=demand`,
  );
  const drawnAngles = async () => (await paddleAngles(page, SAT)).map(Math.round);
  await expect.poll(drawnAngles, { timeout: 20000 }).toEqual([0]);
  await page.evaluate(() => window.__fixture_set_deploy?.(1));
  await expect.poll(drawnAngles).toEqual([90]);
});
