/**
 * E2E test: replaying a loaded file to its end leaves the bar paused there.
 *
 * A loaded file rests paused at its end. Playing it from the start runs until
 * the end and pauses again rather than going live, and the playback bar has
 * to show that: the frame that reaches the end changes the mode without any
 * new point arriving. Play from the end starts the recording over.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

/** Load 490 s of a recording, which then rests at its end. */
async function loadRecording(page: Page) {
  const lines = ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0"];
  for (let i = 0; i < 50; i++) lines.push(`${i * 10},6778,0,0,0,7.669,0,6778,0,0.9,0,0,0`);
  const csvPath = join(tmpdir(), `orts-replay-end-${Date.now()}.csv`);
  writeFileSync(csvPath, lines.join("\n"));

  await page.goto("/?noAutoConnect=1");
  await page.locator('input[type="file"]').setInputFiles(csvPath);
  await expect(page.locator('[data-testid="orbit-info-file"]')).toContainText("50 points", {
    timeout: 10_000,
  });

  const playPause = page.locator('[data-testid="play-pause-btn"]');
  const time = page.locator('[data-testid="playback-time"]');
  await expect(playPause).toHaveText("Play");
  await expect(time).toContainText("T+8m 10.0s / 8m 10.0s");
  return { playPause, time };
}

test("Play on a file that was just loaded starts it from the beginning", async ({ page }) => {
  const { playPause, time } = await loadRecording(page);
  await playPause.click();
  // At 1x the recording lasts minutes, so the button has to stay as it is.
  await page.waitForTimeout(1000);
  await expect(playPause).toHaveText("Pause playback");
  await expect(time).toHaveText(/T\+\d+\.\d s \/ 8m 10\.0s/);
});

test("replaying a loaded file to its end leaves the bar paused there", async ({ page }) => {
  const { playPause, time } = await loadRecording(page);

  // 490 s of sim time at 100x: about five seconds to the end.
  await page.locator('[data-testid="replay-speed-select"]').selectOption("100");
  await page.locator('[data-testid="time-slider"]').fill("0");
  await playPause.click();
  await expect(playPause).toHaveText("Pause playback");

  await expect(playPause).toHaveText("Play", { timeout: 20_000 });
  await expect(time).toContainText("T+8m 10.0s / 8m 10.0s");
  await expect(page.locator('[data-testid="playback-mode"]')).toHaveText("Replay");
});
