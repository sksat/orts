/** What the attitude view drew of the forces on a spacecraft, off the scene graph. */

import type { Page } from "@playwright/test";

export type Vec3 = [number, number, number];

/** The drawn arrows as `name: [tail, tip]`, to a thousandth of the spacecraft's size. */
export const drawnArrows = (page: Page, satId: string): Promise<Record<string, [Vec3, Vec3]>> =>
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
  }, satId);

/** The box around each drawn panel, as `[min, max]`. */
export const drawnPanels = (page: Page, satId: string): Promise<[Vec3, Vec3][]> =>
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
  }, satId);

/** The button that shows a force or the panels, in the Display panel. */
export const forceToggle = (page: Page, id: "drag" | "srp" | "panels") =>
  page.getByTestId(`force-${id}`);
