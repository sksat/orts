/**
 * E2E test: auto-connect redials a server that closes every socket, and waits
 * longer each time.
 *
 * The server here sends its status and closes at once. The open and the close
 * can land in one render, so what auto-connect does must not depend on having
 * seen the connection open.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, type WebSocketRoute } from "@playwright/test";
import { REDIAL_BASE_MS } from "../src/autoConnect.js";
import { MIN_OPEN_MS } from "../src/hooks/wsConnection.js";

test("a server that closes every socket is redialled at growing intervals", async ({ page }) => {
  const dialledAt: number[] = [];
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dialledAt.push(performance.now());
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    ws.close();
  });

  await page.goto("/");
  await expect.poll(() => dialledAt.length, { timeout: 15_000 }).toBe(3);
  const [first, second, third] = dialledAt;
  // Half of each wait, as the times are taken outside the page.
  expect(second - first).toBeGreaterThan(REDIAL_BASE_MS / 2);
  expect(third - second).toBeGreaterThan(REDIAL_BASE_MS);
});

test("a server that recovers is connected again", async ({ page }) => {
  let dials = 0;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dials++;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    if (dials < 3) ws.close();
  });

  await page.goto("/");
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/, { timeout: 15_000 });
  await page.waitForTimeout(MIN_OPEN_MS);
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
  expect(dials).toBe(3);
});

test("Disconnect stops the redialling", async ({ page }) => {
  let dials = 0;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dials++;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    if (dials === 1) ws.close();
  });

  await page.goto("/");
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/, { timeout: 15_000 });
  await page.getByTestId("ws-disconnect-btn").click();
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
  await page.waitForTimeout(4 * REDIAL_BASE_MS);
  expect(dials).toBe(2);
});

test("a connection lost after it stayed open is dialled again", async ({ page }) => {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/ws$/, (ws) => {
    sockets.push(ws);
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
  });

  await page.goto("/");
  // Counted from when the viewer shows the socket open, not from the dial.
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
  await page.waitForTimeout(MIN_OPEN_MS);
  await sockets[0].close();
  await expect.poll(() => sockets.length, { timeout: 10_000 }).toBe(2);
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
});

test("a malformed WebSocket URL is reported", async ({ page }) => {
  await page.goto("/?noAutoConnect=1");
  await page.getByTestId("ws-url-input").fill("ws://");
  const reported = page.waitForEvent("console", {
    predicate: (msg) => msg.type() === "error" && msg.text().includes('cannot connect to "ws://"'),
  });
  await page.getByTestId("ws-connect-btn").click();
  await reported;
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
});

test("a file loaded while redialling is loaded whole and ends the redialling", async ({ page }) => {
  let dials = 0;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dials++;
    ws.close();
  });
  const rows = 100_000;
  const row = "6778,0,0,0,7.669,0,6778,0,0.9,0,0,0";
  const lines = ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0"];
  for (let i = 0; i < rows; i++) lines.push(`${i},${row}`);
  const path = join(tmpdir(), `orts-redial-${Date.now()}.csv`);
  writeFileSync(path, lines.join("\n"));

  await page.goto("/");
  await expect.poll(() => dials).toBeGreaterThan(0);
  await page.locator('input[type="file"]').setInputFiles(path);
  await expect(page.getByTestId("orbit-info-file")).toContainText(`${rows} points`, {
    timeout: 30_000,
  });
  const before = dials;
  await page.waitForTimeout(4 * REDIAL_BASE_MS);
  expect(dials).toBe(before);
});
