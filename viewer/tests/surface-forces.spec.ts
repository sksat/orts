/**
 * E2E test for the forces drawn on the spacecraft: where each arrow starts and
 * ends, what the readout says of its length, and what stands in for the
 * spacecraft while they are drawn. Positions are read off the scene graph.
 */
import { expect, type Page, test } from "@playwright/test";
import type { HistoryState } from "../src/protocol/generated/HistoryState.js";
import type { ModelLoad } from "../src/protocol/generated/ModelLoad.js";
import type { PanelGeometry } from "../src/protocol/generated/PanelGeometry.js";
import { DEPLOYABLE_MODEL } from "./paddle.js";
import { openPanel } from "./panels.js";

const SAT = "/world/sat/default";
const MODEL_URL = "http://models.example.test/spacecraft.glb";

type Vec3 = [number, number, number];
type Quat = [number, number, number, number];

/** Reaches 1.5 m from the centre of mass, so 3 m are drawn as one scene unit. */
const PANELS: PanelGeometry[] = [
  {
    center_m: [1, 0, 0],
    normal: [1, 0, 0],
    area_m2: 2,
    corners_m: [
      [1, 0.5, 1],
      [1, -0.5, 1],
      [1, -0.5, -1],
      [1, 0.5, -1],
    ],
  },
  // Its outline is not known: a disc of half a metre radius.
  { center_m: [0, 1, 0], normal: [0, 1, 0], area_m2: Math.PI / 4 },
];

const load = (
  model: string,
  force: string,
  total: Vec3,
  panels: ModelLoad["panels"] = [],
): ModelLoad => ({ model, force, force_body_n: total, torque_body_nm: [0, 0, 0], panels });

/** Drag grows to 300 µN over the run; radiation pressure stays at 2 µN. */
function loads(t: number): ModelLoad[] {
  const grown = t / 200;
  return [
    load("zonal_gravity", "zonal_gravity", [0, 0, 1]),
    load(
      "panel_drag",
      "drag",
      [-3e-4 * grown, 0, 0],
      [
        { panel: 0, point_body_m: [1, 0, 0], force_body_n: [-2e-4 * grown, 0, 0] },
        { panel: 1, point_body_m: [0, 1, 0], force_body_n: [-1e-4 * grown, 0, 0] },
      ],
    ),
    load(
      "panel_srp",
      "srp",
      [0, -2e-6, 0],
      [{ panel: 1, point_body_m: [0, 1, 0], force_body_n: [0, -2e-6, 0] }],
    ),
  ];
}

/** A quarter turn about Z: body X is along inertial Y, body Y along -X. */
const QUARTER_TURN: Quat = [Math.SQRT1_2, 0, 0, Math.SQRT1_2];

function sample(
  t: number,
  model_loads: ModelLoad[] | undefined,
  quaternion_wxyz: Quat,
): HistoryState {
  const [r, v, period] = [6778, 7.669, 5554];
  const theta = (t / period) * 2 * Math.PI;
  return {
    entity_path: SAT,
    t,
    position: [r * Math.cos(theta), r * Math.sin(theta), 0],
    velocity: [-v * Math.sin(theta), v * Math.cos(theta), 0],
    semi_major_axis: r,
    eccentricity: 0,
    inclination: 0,
    raan: 0,
    argument_of_periapsis: 0,
    true_anomaly: theta,
    altitude: 400,
    specific_energy: -29.4,
    angular_momentum: r * v,
    velocity_mag: v,
    attitude: {
      quaternion_wxyz,
      angular_velocity_body: [0, 0, 0],
      source: "propagated",
    },
    model_loads,
  };
}

/** The attitude view of a server that has run for 200 s, with a sample every 20 s. */
async function open(
  page: Page,
  {
    query = "",
    panels = PANELS,
    at = loads,
    quaternion = QUARTER_TURN,
  }: {
    query?: string;
    panels?: PanelGeometry[];
    at?: (t: number) => ModelLoad[] | undefined;
    quaternion?: Quat;
  } = {},
): Promise<void> {
  let states: HistoryState[] = [];
  await page.route(MODEL_URL, (route) =>
    route.fulfill({
      path: DEPLOYABLE_MODEL,
      contentType: "model/gltf+json",
      headers: { "Access-Control-Allow-Origin": "*" },
    }),
  );
  // A run started from the viewer: the server reports the last one stopped, and
  // sends the new one sample by sample, with no history first.
  let restart = () => {};
  await page.exposeFunction("__restart", () => restart());
  await page.routeWebSocket(/\/ws$/, (ws) => {
    let first = true;
    const run = () => {
      if (!first) ws.send(JSON.stringify({ type: "status", state: "idle" }));
      states = Array.from({ length: 11 }, (_, i) => sample(i * 20, at(i * 20), quaternion));
      ws.send(
        JSON.stringify({
          type: "info",
          mu: 398600.4418,
          dt: 10,
          output_interval: 20,
          stream_interval: 20,
          central_body: "earth",
          central_body_radius: 6378.137,
          epoch_jd: 2451545,
          satellites: [{ id: SAT, name: "default", altitude: 400, period: 5554, panels }],
        }),
      );
      if (first) ws.send(JSON.stringify({ type: "history", states: states.slice(0, -1) }));
      for (const state of first ? states.slice(-1) : states) {
        ws.send(JSON.stringify({ type: "state", ...state }));
      }
      first = false;
    };
    run();
    restart = run;
    ws.on("message", (data) => {
      const msg = JSON.parse(data.toString());
      if (msg.type !== "query_range") return;
      ws.send(
        JSON.stringify({
          type: "query_range_response",
          t_min: msg.t_min,
          t_max: msg.t_max,
          states: states.filter((s) => s.t >= msg.t_min && s.t <= msg.t_max),
        }),
      );
    });
  });
  await page.goto(`/?${query}`);
  await page.getByTestId("view-attitude").click();
  await expect(page.getByTestId("attitude-info")).toBeVisible({ timeout: 20000 });
  await openPanel(page, "display");
}

/** The drawn arrows as `name: [tail, tip]`, to a thousandth of the spacecraft's size. */
const arrows = (page: Page): Promise<Record<string, [Vec3, Vec3]>> =>
  page.evaluate((id) => {
    const w = window as unknown as {
      __debug_get_force_arrows?: (
        id: string,
      ) => { name: string; tail: number[]; tip: number[] }[] | null;
    };
    const round = (v: number[]) => v.map((c) => Math.round(c * 1000) / 1000 + 0);
    return Object.fromEntries(
      (w.__debug_get_force_arrows?.(id) ?? []).map((a) => [a.name, [round(a.tail), round(a.tip)]]),
    ) as Record<string, [[number, number, number], [number, number, number]]>;
  }, SAT);

/** The box around each drawn panel, as `[min, max]`. */
const drawnPanels = (page: Page): Promise<[Vec3, Vec3][]> =>
  page.evaluate((id) => {
    type Node = {
      name: string;
      parent: Node | null;
      children: Node[];
      isMesh?: boolean;
      geometry?: { attributes: { position: { array: ArrayLike<number> } } };
      matrixWorld: { elements: number[] };
    };
    const w = window as unknown as {
      __debug_direction_vector_registry?: Map<string, () => { origin: Node | null }[]>;
    };
    let root = w.__debug_direction_vector_registry?.get(id)?.()?.[0]?.origin;
    if (root == null) return [];
    while (root.parent != null) root = root.parent;
    const boxes: [number[], number[]][] = [];
    const walk = (node: Node, inside: boolean) => {
      const within = inside || node.name === "panels";
      if (within && node.isMesh && node.geometry) {
        const { array } = node.geometry.attributes.position;
        const m = node.matrixWorld.elements;
        const min = [Infinity, Infinity, Infinity];
        const max = [-Infinity, -Infinity, -Infinity];
        for (let i = 0; i < array.length; i += 3) {
          for (let k = 0; k < 3; k++) {
            const c =
              m[k] * array[i] + m[4 + k] * array[i + 1] + m[8 + k] * array[i + 2] + m[12 + k];
            min[k] = Math.min(min[k], c);
            max[k] = Math.max(max[k], c);
          }
        }
        const round = (v: number[]) => v.map((c) => Math.round(c * 1000) / 1000 + 0);
        boxes.push([round(min), round(max)]);
      }
      for (const child of node.children) walk(child, within);
    };
    walk(root, false);
    return boxes as [[number, number, number], [number, number, number]][];
  }, SAT);

const toggle = (page: Page, id: "drag" | "srp" | "panels") => page.getByTestId(`force-${id}`);

test("each force is drawn where it acts, as long as it is large", async ({ page }) => {
  await open(page);
  expect(await arrows(page)).toEqual({});
  await expect(page.getByTestId("forces")).toHaveCount(0);

  await toggle(page, "drag").click();
  // 300 µN of the 500 a full arrow of 1.5 stands for. Body -X is inertial -Y. The
  // panels' arrows end on them, a third of a scene unit per metre out; the one for
  // the whole force starts outside the spacecraft, at sqrt(3) / 2.
  await expect
    .poll(() => arrows(page))
    .toEqual({
      "drag:0": [
        [0, 0.933, 0],
        [0, 0.333, 0],
      ],
      "drag:1": [
        [-0.333, 0.3, 0],
        [-0.333, 0, 0],
      ],
      drag: [
        [0, -0.866, 0],
        [0, -1.766, 0],
      ],
    });
  await expect(page.getByTestId("force-readout-drag")).toHaveText("Drag300 µNfull arrow 500 µN");

  // Radiation pressure is 150 times smaller, and has a scale of its own.
  await toggle(page, "srp").click();
  await toggle(page, "drag").click();
  await expect
    .poll(() => arrows(page))
    .toEqual({
      "srp:1": [
        [-1.833, 0, 0],
        [-0.333, 0, 0],
      ],
      srp: [
        [0.866, 0, 0],
        [2.366, 0, 0],
      ],
    });
  await expect(page.getByTestId("forces")).toHaveText("SRP2.00 µNfull arrow 2 µN");
});

test("two forces that push the same way have an arrow each", async ({ page }) => {
  await open(page, {
    at: () => [load("drag", "drag", [-5e-4, 0, 0]), load("srp", "srp", [-2e-6, 0, 0])],
  });
  await toggle(page, "drag").click();
  await toggle(page, "srp").click();
  await expect.poll(async () => Object.keys(await arrows(page)).sort()).toEqual(["drag", "srp"]);
  const drawn = await arrows(page);
  const apart = ([a, b]: Vec3[]) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
  // Each is as long as before and along the force, with room between them for a name.
  for (const [tail, tip] of [drawn.drag, drawn.srp]) {
    expect(apart([tail, tip])).toBeCloseTo(1.5, 2);
    expect(tail[1] - tip[1]).toBeCloseTo(1.5, 2);
  }
  expect(apart([drawn.drag[0], drawn.srp[0]])).toBeGreaterThan(0.25);
});

test("the panels stand in for the marker while a force is drawn", async ({ page }) => {
  await open(page);
  await expect(toggle(page, "panels")).toHaveAttribute("aria-pressed", "false");
  expect(await drawnPanels(page)).toEqual([]);

  await toggle(page, "drag").click();
  await expect(toggle(page, "panels")).toHaveAttribute("aria-pressed", "true");
  await expect
    .poll(() => drawnPanels(page))
    .toEqual([
      [
        [-0.167, 0.333, -0.333],
        [0.167, 0.333, 0.333],
      ],
      [
        [-0.333, -0.167, -0.167],
        [-0.333, 0.167, 0.167],
      ],
    ]);

  // The reader's own choice holds, whatever is drawn.
  await toggle(page, "panels").click();
  await expect.poll(() => drawnPanels(page)).toEqual([]);
  await expect.poll(async () => Object.keys(await arrows(page))).toContain("drag:0");
});

test("a model of known size sets where the forces are drawn", async ({ page }) => {
  const model = `satModel=${encodeURIComponent(MODEL_URL)}&satModelNativeSpan=1&satModelSpanKm=0.006`;
  await open(page, { query: model });
  await toggle(page, "drag").click();
  // Six metres are one scene unit now.
  await expect
    .poll(async () => (await arrows(page))["drag:0"], { timeout: 20000 })
    .toEqual([
      [0, 0.767, 0],
      [0, 0.167, 0],
    ]);
  await expect(toggle(page, "panels")).toHaveAttribute("aria-pressed", "false");
  expect(await drawnPanels(page)).toEqual([]);

  await toggle(page, "panels").click();
  await expect.poll(async () => (await drawnPanels(page)).length).toBe(2);
});

test("a force the spacecraft does not have leaves its marker alone", async ({ page }) => {
  let onlySrp = false;
  await open(page, { at: (t) => loads(t).filter(({ force }) => !(onlySrp && force === "drag")) });
  await toggle(page, "drag").click();
  await expect(toggle(page, "panels")).toHaveAttribute("aria-pressed", "true");
  onlySrp = true;
  await page.evaluate(() => (window as unknown as { __restart: () => void }).__restart());
  await expect(toggle(page, "drag")).toHaveAttribute("aria-disabled", "true");
  await expect(toggle(page, "panels")).toHaveAttribute("aria-pressed", "false");
  await expect.poll(() => drawnPanels(page)).toEqual([]);
});

test("a new run has a scale of its own", async ({ page }) => {
  let weaker = 1;
  await open(page, { at: () => [load("drag", "drag", [-3e-4 / weaker, 0, 0])] });
  await toggle(page, "drag").click();
  await expect(page.getByTestId("force-readout-drag")).toHaveText("Drag300 µNfull arrow 500 µN");
  weaker = 100;
  await page.evaluate(() => (window as unknown as { __restart: () => void }).__restart());
  await expect(page.getByTestId("force-readout-drag")).toHaveText("Drag3.00 µNfull arrow 5 µN");
});

test("seeking shows the forces as they were, to the same scale", async ({ page }) => {
  await open(page);
  await toggle(page, "drag").click();
  const readout = page.getByTestId("force-readout-drag");
  await expect(readout).toHaveText("Drag300 µNfull arrow 500 µN");

  // The slider is in thousandths of the 200 s: 50 s is halfway between two samples.
  await page.getByTestId("time-slider").fill("250");
  await expect(readout).toHaveText("Drag75.0 µNfull arrow 500 µN");
  await expect
    .poll(async () => (await arrows(page)).drag)
    .toEqual([
      [0, -0.866, 0],
      [0, -1.091, 0],
    ]);
});

test("a spacecraft without panels has the whole force only", async ({ page }) => {
  const pushed: ModelLoad["panels"] = [
    { panel: 0, point_body_m: [1, 0, 0], force_body_n: [-1e-4, 0, 0] },
  ];
  // Nothing says how large the spacecraft is, so there is no place to draw the point at.
  await open(page, { panels: [], at: () => [load("drag", "drag", [-1e-4, 0, 0], pushed)] });
  await toggle(page, "drag").click();
  await expect.poll(async () => Object.keys(await arrows(page))).toEqual(["drag"]);
  await expect(toggle(page, "panels")).toHaveAttribute("aria-disabled", "true");
  await expect(toggle(page, "srp")).toHaveAttribute(
    "title",
    "This spacecraft is simulated without it",
  );
});

test("a source that reports no force says so", async ({ page }) => {
  await open(page, { panels: [], at: () => undefined });
  await expect(toggle(page, "drag")).toHaveAttribute("title", "This source does not report forces");
  // Reachable by keyboard, so that the reason is; `click` would wait for it to be enabled.
  await toggle(page, "drag").press("Enter");
  await expect(toggle(page, "drag")).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByTestId("forces")).toHaveCount(0);
});

test("an attitude that names no rotation takes the forces and the panels with it", async ({
  page,
}) => {
  await open(page, { quaternion: [0, 0, 0, 0] });
  for (const id of ["drag", "srp", "panels"] as const) {
    await expect(toggle(page, id)).toHaveAttribute(
      "title",
      "This spacecraft has no usable attitude",
    );
  }
});
