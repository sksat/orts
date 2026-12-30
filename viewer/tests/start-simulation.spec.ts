import { type ChildProcess, spawn } from "node:child_process";
import path from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { openPanel } from "./panels.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

// These tests require an idle server (no pre-started simulation).
// Skip when ORTS_WS_URL is set (CI uses a pre-started running server).
test.skip(!!process.env.ORTS_WS_URL, "Requires idle server; CI uses pre-started running server");

let ortsProcess: ChildProcess | undefined;
let wsUrl: string;

/** Start orts in idle mode (no simulation args). */
test.beforeAll(async () => {
  const binary = process.env.ORTS_BINARY ?? path.resolve(__dirname, "../../target/debug/orts");
  const child = spawn(binary, ["serve", "--port", "0"], {
    env: { ...process.env, ORTS_DISABLE_TEXTURE_DOWNLOAD: "1" },
  });
  ortsProcess = child;

  const port = await new Promise<number>((resolve, reject) => {
    const rl = createInterface({ input: child.stderr! });
    const timeout = setTimeout(() => {
      rl.close();
      reject(new Error("Timed out waiting for orts server to start"));
    }, 30000);

    rl.on("line", (line) => {
      const match = line.match(/ws:\/\/localhost:(\d+)/);
      if (match) {
        clearTimeout(timeout);
        resolve(parseInt(match[1], 10));
      }
    });

    child.on("error", (err) => {
      clearTimeout(timeout);
      reject(err);
    });
    child.on("exit", (code) => {
      clearTimeout(timeout);
      reject(new Error(`orts exited with code ${code} before listening`));
    });
  });

  wsUrl = `ws://localhost:${port}/ws`;
  console.log(`orts idle server started at ${wsUrl}`);
});

test.afterAll(async () => {
  if (ortsProcess && !ortsProcess.killed) {
    ortsProcess.kill("SIGTERM");
  }
});

/** Connect to the idle test server. */
async function connectToIdleServer(page: import("@playwright/test").Page) {
  await page.goto("/");

  // Disconnect from auto-connected default server if needed
  const disconnectBtn = page.locator('[data-testid="ws-disconnect-btn"]');
  try {
    await disconnectBtn.waitFor({ state: "visible", timeout: 3000 });
    await disconnectBtn.click();
  } catch {
    // Not connected; continue
  }

  const urlInput = page.locator('[data-testid="ws-url-input"]');
  await urlInput.fill(wsUrl);
  const connectBtn = page.locator('[data-testid="ws-connect-btn"]');
  await connectBtn.click();
}

/** An idle server offers the form behind a button. */
async function openSimConfig(page: import("@playwright/test").Page) {
  await page.locator('[data-testid="sim-configure-btn"]').click();
}

test("Escape closes the simulation form and leaves an open panel open", async ({ page }) => {
  await connectToIdleServer(page);
  await openPanel(page, "frame");
  await openSimConfig(page);
  const form = page.locator('[data-testid="sim-config-form"]');
  await expect(form).toBeVisible();

  await page.keyboard.press("Escape");
  await expect(form).not.toBeVisible();
  await expect(page.locator("#panel-frame")).toBeVisible();

  await page.keyboard.press("Escape");
  await expect(page.locator("#panel-frame")).not.toBeVisible();
});

test("Cancel closes the simulation form and returns focus to its button", async ({ page }) => {
  await connectToIdleServer(page);
  await openSimConfig(page);
  await page.locator('[data-testid="sim-config-cancel-btn"]').click();
  await expect(page.locator('[data-testid="sim-config-form"]')).not.toBeVisible();
  await expect(page.locator('[data-testid="sim-configure-btn"]')).toBeFocused();
});

test("idle server sends status message and viewer shows idle state", async ({ page }) => {
  await connectToIdleServer(page);

  // Should show "Connected (Idle)"
  const statusText = page.locator('[data-testid="ws-status-text"]');
  await expect(statusText).toHaveText("Connected (Idle)", { timeout: 10000 });

  await openSimConfig(page);

  // SimConfigForm should be visible
  const form = page.locator('[data-testid="sim-config-form"]');
  await expect(form).toBeVisible({ timeout: 5000 });

  // Preset buttons should exist
  const presetBtns = page.locator('[data-testid="preset-btn"]');
  expect(await presetBtns.count()).toBe(3);

  // Start button should exist
  const startBtn = page.locator('[data-testid="sim-config-start-btn"]');
  await expect(startBtn).toBeVisible();
  await expect(startBtn).toHaveText("Start Simulation");
});

test("start simulation from preset transitions to running state", async ({ page }) => {
  await connectToIdleServer(page);

  // Wait for idle state
  const statusText = page.locator('[data-testid="ws-status-text"]');
  await expect(statusText).toHaveText("Connected (Idle)", { timeout: 10000 });

  await openSimConfig(page);

  // Select ISS preset (first one, should be active by default)
  const presetBtns = page.locator('[data-testid="preset-btn"]');
  await expect(presetBtns.first()).toHaveAttribute("data-state", "active");

  // Click start
  const startBtn = page.locator('[data-testid="sim-config-start-btn"]');
  await startBtn.click();

  // Should transition to "Connected" (running)
  await expect(statusText).toHaveText("Connected", { timeout: 10000 });

  // SimConfigForm should disappear
  const form = page.locator('[data-testid="sim-config-form"]');
  await expect(form).not.toBeVisible({ timeout: 5000 });

  // The run panel says what the simulation runs
  await openPanel(page, "run");
  const orbitInfo = page.locator('[data-testid="orbit-info-sim"]');
  await expect(orbitInfo).toBeVisible({ timeout: 10000 });
});

test("pause and resume simulation", async ({ page }) => {
  // Server is running from the previous test
  await connectToIdleServer(page);

  const statusText = page.locator('[data-testid="ws-status-text"]');
  // Server should be running (not idle) from the previous test
  await expect(statusText).toHaveText("Connected", { timeout: 10000 });

  // Pause button should be visible
  const pauseBtn = page.locator('[data-testid="sim-pause-btn"]');
  await expect(pauseBtn).toBeVisible({ timeout: 5000 });

  // Click pause
  await pauseBtn.click();

  // Should show "Connected (Paused)"
  await expect(statusText).toHaveText("Connected (Paused)", { timeout: 10000 });

  // Resume button should appear
  const resumeBtn = page.locator('[data-testid="sim-resume-btn"]');
  await expect(resumeBtn).toBeVisible({ timeout: 5000 });

  // Click resume
  await resumeBtn.click();

  // Should show "Connected" again
  await expect(statusText).toHaveText("Connected", { timeout: 10000 });

  // Pause button should be back
  await expect(pauseBtn).toBeVisible({ timeout: 5000 });
});

test("terminate simulation returns to idle and allows restart", async ({ page }) => {
  // Server is running from the previous tests
  await connectToIdleServer(page);

  const statusText = page.locator('[data-testid="ws-status-text"]');
  await expect(statusText).toHaveText("Connected", { timeout: 10000 });

  // Click stop/terminate
  const terminateBtn = page.locator('[data-testid="sim-terminate-btn"]');
  await expect(terminateBtn).toBeVisible({ timeout: 5000 });
  await terminateBtn.click();

  // Should return to idle
  await expect(statusText).toHaveText("Connected (Idle)", { timeout: 10000 });

  await openSimConfig(page);

  // SimConfigForm should be visible again
  const form = page.locator('[data-testid="sim-config-form"]');
  await expect(form).toBeVisible({ timeout: 5000 });

  // Start a new simulation
  const startBtn = page.locator('[data-testid="sim-config-start-btn"]');
  await startBtn.click();

  // Should transition back to running
  await expect(statusText).toHaveText("Connected", { timeout: 10000 });
  await expect(form).not.toBeVisible({ timeout: 5000 });
});

test("the form starts an orbit about the chosen body", async ({ page }) => {
  await connectToIdleServer(page);
  const statusText = page.locator('[data-testid="ws-status-text"]');
  // A run is left over from the previous test, unless this one runs alone.
  await expect(statusText).toHaveText(/^Connected( \(Idle\))?$/, { timeout: 10000 });
  if ((await statusText.textContent()) === "Connected") {
    await page.locator('[data-testid="sim-terminate-btn"]').click();
  }
  await expect(statusText).toHaveText("Connected (Idle)", { timeout: 10000 });

  await openSimConfig(page);
  const form = page.locator('[data-testid="sim-config-form"]');
  await page.locator('[data-testid="sim-config-body"]').selectOption("moon");
  // The presets and TLEs are Earth orbits, so the custom orbit is what is left.
  await expect(form.getByRole("button", { name: "Preset" })).toBeDisabled();
  await expect(form.getByRole("button", { name: "TLE" })).toBeDisabled();
  await expect(form.getByText("Atmosphere")).toHaveCount(0);

  const moonTexture = page.waitForRequest((request) => /\/textures\/moon/.test(request.url()));
  await page.locator('[data-testid="sim-config-start-btn"]').click();
  await expect(statusText).toHaveText("Connected", { timeout: 10000 });
  await expect(form).not.toBeVisible({ timeout: 5000 });
  await moonTexture;

  // Stopping leaves the body that was drawn, here and as the form's next choice.
  await page.locator('[data-testid="sim-terminate-btn"]').click();
  await expect(statusText).toHaveText("Connected (Idle)", { timeout: 10000 });
  await expect(page.locator('[data-testid="panel-frame-btn"]')).toContainText("Moon");
  await openSimConfig(page);
  await expect(page.locator('[data-testid="sim-config-body"]')).toHaveValue("moon");
});
