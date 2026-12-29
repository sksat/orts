/**
 * E2E test: a server whose simulation info the viewer refuses is dialled once.
 *
 * The viewer closes the socket when it cannot read the server's `info`
 * (here, a `mu` that is not positive). Auto-connect must not treat that close
 * as a dropped connection and dial again: the same server sends the same
 * `info`, so every retry is refused the same way and wipes the buffers.
 *
 * The socket is mocked with `page.routeWebSocket`, so auto-connect stays on
 * (the loop goes through it) and no real server is reached.
 */

import { expect, test, type WebSocketRoute } from "@playwright/test";
import { MIN_OPEN_MS } from "../src/hooks/wsConnection.js";

/** Simulation info that `resolveCentralBody` refuses: `mu` must be positive. */
const REFUSED_INFO = JSON.stringify({
  type: "info",
  mu: -1,
  dt: 10,
  output_interval: 10,
  stream_interval: 10,
  central_body: "earth",
  central_body_radius: 6378.137,
  epoch_jd: null,
  satellites: [{ id: "leo", name: "LEO", altitude: 400, period: 5554 }],
});

/**
 * How long to keep watching for a second dial after the first refusal.
 * A redial goes out on the next render, well inside this window: before the
 * fix, the viewer dialled dozens of times in it.
 */
const RETRY_WINDOW_MS = 2_000;

test("a refused server info is not redialled by auto-connect", async ({ page }) => {
  const sockets: WebSocketRoute[] = [];
  // The default and CI WebSocket URLs both end in `/ws`; Vite's HMR socket
  // does not, so it keeps reaching the dev server.
  await page.routeWebSocket(/\/ws$/, (ws) => {
    sockets.push(ws);
    // A redial is refused at once, as the same server would refuse it.
    if (sockets.length > 1) ws.send(REFUSED_INFO);
  });

  await page.goto("/");
  // The first socket sends its info only once the viewer shows it open, as a
  // real server's arrives after the open has rendered. Sent together, the open
  // and the refusal can land in one render and hide the close from auto-connect.
  await expect(page.getByTestId("ws-status-text")).toHaveText(/^Connected/);
  // Past this, a plain close is redialled at once, so only the refusal can stop it.
  await page.waitForTimeout(MIN_OPEN_MS);
  const refused = page.waitForEvent("console", {
    predicate: (msg) => msg.type() === "error" && msg.text().includes("simulation info"),
  });
  sockets[0].send(REFUSED_INFO);
  await refused;

  await page.waitForTimeout(RETRY_WINDOW_MS);
  expect(sockets).toHaveLength(1);
  // The refused connection reads as closed, and the user can dial it again.
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
  await expect(page.getByTestId("ws-connect-btn")).toBeVisible();
});
