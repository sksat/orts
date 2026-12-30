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

test.describe.configure({ mode: "parallel" });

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

test("Cancel stops the redialling while the server is away", async ({ page }) => {
  let dials = 0;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dials++;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    ws.close();
  });

  await page.goto("/");
  await expect(page.getByTestId("ws-status-text")).toHaveText("Reconnecting…");
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
  await expect(page.getByRole("button", { name: "Cancel" })).toBeHidden();
  await expect(page.getByRole("button", { name: "Connect" })).toBeVisible();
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
  // Reading starts once the page has the arika WASM and a worker, which at this
  // point, right after the page load, may still be on their way.
  await expect(page.getByTestId("orbit-info-file")).toContainText("10 points", { timeout: 30_000 });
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

test("reconnecting and loading a file do not get in each other's way", async ({ page }) => {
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
  const status = page.getByTestId("ws-status-text");
  const fileInfo = page.getByTestId("orbit-info-file");

  await page.goto("/");
  await expect(status).toHaveText("Reconnecting…");
  // A file that proves unusable leaves the reconnection going.
  await page.locator('input[type="file"]').setInputFiles(csvFile(0));
  await expect(fileInfo).toContainText("Loading");
  await expect(status).toHaveText("Reconnecting…");
  await expect(page.getByRole("button", { name: "Cancel" })).toBeVisible();
  await expect(fileInfo).toContainText("No valid orbit data", { timeout: 15_000 });
  await expect(status).toHaveText("Reconnecting…");

  // A usable one takes over from it.
  await page.locator('input[type="file"]').setInputFiles(csvFile(10));
  await expect(fileInfo).toContainText("10 points", { timeout: 15_000 });
  await expect(status).toHaveText("Disconnected");
  const before = dials;
  await page.waitForTimeout(QUIET_MS);
  expect(dials).toBe(before);
});

/** Times of the points on the chart. */
function chartTimes(page: Page): Promise<number[]> {
  return page.evaluate(() => {
    const data = (window as unknown as Record<string, unknown>).__debug_chart_data as {
      t?: ArrayLike<number>;
    } | null;
    return data?.t ? Array.from(data.t) : [];
  });
}

const INFO = {
  type: "info",
  mu: 398600.4418,
  dt: 10,
  output_interval: 10,
  stream_interval: 10,
  central_body: "earth",
  central_body_radius: 6378.137,
  epoch_jd: null,
  satellites: [{ id: "leo", name: "LEO", altitude: 400, period: 5554 }],
};
const state = (t: number) => ({
  type: "state",
  entity_path: "leo",
  t,
  position: [6778, 0, 0],
  velocity: [0, 7.669, 0],
  semi_major_axis: 6778,
  eccentricity: 0,
  inclination: 0,
  raan: 0,
  argument_of_periapsis: 0,
  true_anomaly: 0,
  altitude: 400,
  specific_energy: -29.4,
  angular_momentum: 51_980,
  velocity_mag: 7.669,
});

test("the received data stays on screen until the server is back", async ({ page }) => {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/ws$/, (ws) => {
    sockets.push(ws);
    if (sockets.length === 2) {
      // Opens, and closes without a word.
      setTimeout(() => ws.close(), 100);
      return;
    }
    if (sockets.length === 3) {
      ws.close();
      return;
    }
    // The server that comes back starts its simulation over.
    const from = sockets.length === 1 ? 100 : 0;
    for (const message of [INFO, state(from), state(from + 10), state(from + 20)]) {
      ws.send(JSON.stringify(message));
    }
  });

  await page.clock.install();
  await page.goto("/");
  await expect.poll(() => chartTimes(page), { timeout: 15_000 }).toEqual([100, 110, 120]);
  await page.waitForTimeout(MIN_OPEN_MS);
  await sockets[0].close();
  // Past a dial that failed, and still waiting for the next.
  await expect.poll(() => sockets.length, { timeout: 15_000 }).toBe(3);
  await expect(page.getByTestId("ws-status-text")).toHaveText("Reconnecting…");
  // Time stands still from here, so the next dial can only come from the button.
  // Halfway into the wait of 4 s, as the clock runs on until the pause arrives.
  await page.clock.pauseAt(await page.evaluate((ms) => Date.now() + ms, 2 * REDIAL_BASE_MS));
  expect(await chartTimes(page)).toEqual([100, 110, 120]);
  // Nothing claims to be live meanwhile.
  await expect(page.getByText("Offline", { exact: true })).toBeVisible();
  // The data can still be replayed, and left for its newest point again.
  const latest = page.getByRole("button", { name: "Latest" });
  await expect(latest).toBeDisabled();
  await page.getByTestId("play-pause-btn").click();
  await latest.click();
  await expect(latest).toBeDisabled();

  await page.getByRole("button", { name: "Retry now" }).click();
  await expect.poll(() => sockets.length).toBe(4);
  await page.clock.resume();
  await expect.poll(() => chartTimes(page), { timeout: 15_000 }).toEqual([0, 10, 20]);
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
  await expect(page.getByText("Offline", { exact: true })).toBeHidden();
  expect(sockets).toHaveLength(4);
});

test("a server that has not answered yet is not taken for the one before it", async ({ page }) => {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/ws$/, (ws) => {
    sockets.push(ws);
    if (sockets.length === 1) for (const m of [INFO, state(100)]) ws.send(JSON.stringify(m));
  });
  const status = page.getByTestId("ws-status-text");
  const stop = page.getByTestId("sim-terminate-btn");
  const offline = page.getByText("Offline", { exact: true });

  await page.goto("/");
  await expect(stop).toBeVisible();
  await page.waitForTimeout(MIN_OPEN_MS);
  await sockets[0].close();
  await expect.poll(() => sockets.length, { timeout: 10_000 }).toBe(2);
  // The new socket is open and silent: the simulation it runs is not known.
  await expect(status).toHaveText("Connected");
  await expect(stop).toBeHidden();
  await expect(offline).toBeVisible();

  sockets[1].send(JSON.stringify(INFO));
  await expect(stop).toBeVisible();
  await expect(offline).toBeHidden();
});
