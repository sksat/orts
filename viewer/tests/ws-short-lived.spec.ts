/**
 * E2E test: auto-connect redials a server that closes every socket, and waits
 * longer each time.
 *
 * The server here sends its status and closes at once. The open and the close
 * can land in one render, so what auto-connect does must not depend on having
 * seen the connection open.
 */

import { expect, type Page, test, type WebSocketRoute } from "@playwright/test";
import { REDIAL_BASE_MS } from "../src/autoConnect.js";
import { MIN_OPEN_MS } from "../src/hooks/wsConnection.js";

/** How long to watch for a dial that must not come: past the first two waits. */
const QUIET_MS = 4 * REDIAL_BASE_MS;

function csvFile(rows: number) {
  const lines = ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0"];
  for (let i = 0; i < rows; i++) lines.push(`${i},6778,0,0,0,7.669,0,6778,0,0.9,0,0,0`);
  return { name: "orbit.csv", mimeType: "text/csv", buffer: Buffer.from(lines.join("\n")) };
}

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
  // The sockets before the third may show as connected for a moment too.
  await expect.poll(() => dials, { timeout: 15_000 }).toBe(3);
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
  await page.waitForTimeout(MIN_OPEN_MS);
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
  expect(dials).toBe(3);
});

test("Disconnect stops the redialling while the server is away", async ({ page }) => {
  let dials = 0;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dials++;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    ws.close();
  });

  await page.goto("/");
  await expect(page.getByTestId("ws-status-text")).toHaveText("Reconnecting…");
  await page.getByTestId("ws-disconnect-btn").click();
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
  await expect(page.getByTestId("ws-disconnect-btn")).toBeHidden();
  const before = dials;
  await page.waitForTimeout(QUIET_MS);
  expect(dials).toBe(before);
});

/**
 * A server that closes the first socket as it opens and leaves the second dial
 * waiting for its handshake until `answer` is called.
 */
async function serverSlowToAnswer(page: Page) {
  const urls: string[] = [];
  let answer = () => {};
  const answered = new Promise<void>((resolve) => {
    answer = resolve;
  });
  await page.routeWebSocket(/\/ws$/, async (ws) => {
    urls.push(ws.url());
    if (urls.length > 1) await answered;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    if (urls.length === 1) ws.close();
  });
  return { urls, answer };
}

test("editing the URL gives up a redial that is under way", async ({ page }) => {
  const { urls, answer } = await serverSlowToAnswer(page);
  await page.goto("/");
  await expect.poll(() => urls.length, { timeout: 10_000 }).toBe(2);
  await page.getByTestId("ws-url-input").fill("ws://localhost:1/other/ws");
  answer();
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
  await page.waitForTimeout(QUIET_MS);
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
  expect(urls).toHaveLength(2);
});

test("a file opened during a redial stays the source when the server answers", async ({ page }) => {
  const { urls, answer } = await serverSlowToAnswer(page);
  await page.goto("/");
  await expect.poll(() => urls.length, { timeout: 10_000 }).toBe(2);
  await page.locator('input[type="file"]').setInputFiles(csvFile(10));
  await expect(page.getByTestId("orbit-info-file")).toContainText("10 points");
  answer();
  await page.waitForTimeout(QUIET_MS);
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
  await expect(page.getByTestId("orbit-info-file")).toContainText("10 points");
  expect(urls).toHaveLength(2);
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

test("a server that restarts is connected again", async ({ page }) => {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/ws$/, (ws) => {
    sockets.push(ws);
    // Closed before it opens, as while nothing listens on the port.
    if (sockets.length === 2) ws.close();
    else ws.send(JSON.stringify({ type: "status", state: "idle" }));
  });

  await page.goto("/");
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
  await page.waitForTimeout(MIN_OPEN_MS);
  await sockets[0].close();
  await expect(page.getByTestId("ws-status-text")).toHaveText("Reconnecting…");
  await expect.poll(() => sockets.length, { timeout: 15_000 }).toBe(3);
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

test("a file that is still loading is not cut off by a redial", async ({ page }) => {
  // The read takes longer than the wait before the redial.
  await page.addInitScript((ms) => {
    const read = FileReader.prototype.readAsText;
    FileReader.prototype.readAsText = function (...args) {
      setTimeout(() => read.apply(this, args), ms);
    };
  }, 2 * REDIAL_BASE_MS);
  let dials = 0;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dials++;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    ws.close();
  });

  await page.goto("/");
  await expect(page.getByTestId("ws-status-text")).toHaveText("Reconnecting…");
  await page.locator('input[type="file"]').setInputFiles(csvFile(10));
  const before = dials;
  await expect(page.getByTestId("orbit-info-file")).toContainText("10 points", { timeout: 15_000 });
  await page.waitForTimeout(QUIET_MS);
  expect(dials).toBe(before);
});
