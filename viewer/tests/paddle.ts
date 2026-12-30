import path from "node:path";
import { fileURLToPath } from "node:url";
import type { Page } from "@playwright/test";

/**
 * A model whose `paddle` node its `Deploy` clip turns 0° → 90° about Z, over two
 * seconds of the clip's own time.
 */
export const DEPLOYABLE_MODEL = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "../fixtures/test-deployable.gltf",
);

/**
 * The angle of every drawn paddle on its hinge, in degrees and ascending, read off
 * the world matrices the last frame was drawn with. The scene is found from the
 * arrows at `satId`.
 */
export async function paddleAngles(page: Page, satId: string): Promise<number[]> {
  return await page.evaluate((id) => {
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
    if (root == null) return [];
    while (root.parent != null) root = root.parent;
    const angles: number[] = [];
    const walk = (node: Node) => {
      if (node.name === "paddle") {
        const column = (n: Node, i: number) => n.matrixWorld.elements.slice(4 * i, 4 * i + 3);
        const dot = (a: number[], b: number[]) => a.reduce((sum, c, i) => sum + c * b[i], 0);
        const x = column(node, 0);
        const body = node.parent as Node;
        const angle = Math.atan2(dot(x, column(body, 1)), dot(x, column(body, 0)));
        angles.push((angle * 180) / Math.PI);
      }
      node.children.forEach(walk);
    };
    walk(root);
    return angles.sort((a, b) => a - b);
  }, satId);
}
