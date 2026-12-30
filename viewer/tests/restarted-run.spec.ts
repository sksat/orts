/**
 * E2E test for a run started on a server whose last run has ended, over the same
 * connection: it replaces the last run's data, which stays on screen until then.
 */
import { expect, test, type WebSocketRoute } from "@playwright/test";
import { chartSpan, state } from "./liveStream.js";
import { openPanel } from "./panels.js";

const SAMPLE_S = 10;

const info = JSON.stringify({
  type: "info",
  mu: 398600.4418,
  dt: SAMPLE_S,
  output_interval: SAMPLE_S,
  stream_interval: SAMPLE_S,
  central_body: "earth",
  central_body_radius: 6378.137,
  epoch_jd: null,
  satellites: [{ id: "sat", name: "sat", altitude: 400, period: 5554 }],
});

/**
 * A run of the one satellite on a circle of `radius` km, sampled up to `end`. The samples leave `delayMs`
 * after the info: at once, they can all arrive before the viewer renders the
 * info, and later, the viewer renders a run that has no sample yet.
 */
async function sendRun(
  ws: WebSocketRoute,
  radius: number,
  end: number,
  delayMs: number,
): Promise<void> {
  ws.send(info);
  if (delayMs > 0) await new Promise((resolve) => setTimeout(resolve, delayMs));
  for (let t = 0; t <= end; t += SAMPLE_S) ws.send(state("sat", t, radius));
}

for (const delayMs of [0, 500]) {
  test(`a run started after the last one ended does not continue its trail (samples after ${delayMs} ms)`, async ({
    page,
  }) => {
    let server!: WebSocketRoute;
    await page.routeWebSocket(/\/ws$/, (ws) => {
      server = ws;
      void sendRun(ws, 6778, 1000, delayMs);
    });
    await page.goto("/");
    await openPanel(page, "run");
    const points = page.getByTestId("orbit-info-points");
    await expect(points).toHaveText("101 points", { timeout: 15_000 });
    await expect.poll(() => chartSpan(page), { timeout: 15_000 }).toEqual([0, 1000]);

    server.send(JSON.stringify({ type: "status", state: "idle" }));
    await expect(page.getByTestId("ws-status-text")).toHaveText("Connected (Idle)");
    expect(await chartSpan(page)).toEqual([0, 1000]);

    // The same satellite again, 400 km higher: its samples start over at t = 0.
    await sendRun(server, 7178, 200, delayMs);
    await expect(page.getByTestId("ws-status-text")).toHaveText("Connected");
    await openPanel(page, "run");
    await expect(points).toHaveText("21 points", { timeout: 15_000 });
    await expect.poll(() => chartSpan(page), { timeout: 15_000 }).toEqual([0, 200]);

    // Paused, the chart is drawn from DuckDB, which takes the samples separately.
    await page.getByTestId("play-pause-btn").click();
    await expect
      .poll(
        () =>
          page.evaluate(() => {
            const w = window as unknown as Record<
              string,
              Record<"t" | "altitude", ArrayLike<number>> | null
            >;
            const chart = w.__debug_duckdb_chart_data;
            if (!chart) return null;
            const altitudes = new Set(Array.from(chart.altitude, Math.round));
            return [chart.t.length, chart.t[0], chart.t[chart.t.length - 1], ...altitudes];
          }),
        { timeout: 15_000 },
      )
      .toEqual([21, 0, 200, 800]);
  });
}
