/**
 * E2E test: auto-connect does not loop on a server that closes every socket.
 *
 * The server here sends its status and closes at once. The open and the close
 * can land in one render, so what auto-connect does must not depend on having
 * seen the connection open.
 */

import { expect, test, type WebSocketRoute } from "@playwright/test";
import { MIN_OPEN_MS } from "../src/hooks/wsConnection.js";

const RETRY_WINDOW_MS = 2_000;

test("a server that closes the socket right after it opens is dialled once", async ({ page }) => {
  let dials = 0;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    dials++;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
    ws.close();
  });

  await page.goto("/");
  await expect.poll(() => dials).toBeGreaterThan(0);
  await page.waitForTimeout(RETRY_WINDOW_MS);
  expect(dials).toBe(1);
  await expect(page.getByTestId("ws-status-text")).toHaveText("Disconnected");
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
