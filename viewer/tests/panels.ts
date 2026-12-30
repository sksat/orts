import { expect, type Page } from "@playwright/test";
import type { OverlayPanelId } from "../src/panelState.js";

/** Open one of the panels at the left of the scene, whose controls are hidden until then. */
export async function openPanel(page: Page, id: OverlayPanelId): Promise<void> {
  const button = page.locator(`[data-testid="panel-${id}-btn"]`);
  if ((await button.getAttribute("aria-expanded")) !== "true") await button.click();
  await expect(page.locator(`#panel-${id}`)).toBeVisible();
}
