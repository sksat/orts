/** A mocked server that streams satellites into the viewer without end. */

import { expect, type Page } from "@playwright/test";

/** Time between two samples [s]. */
const SAMPLE_S = 10;
/** Time covered by the samples the server has at once [s]. */
export const BACKLOG_S = 1000;

export function state(id: string, t: number, radius: number): string {
  const theta = t * 0.0011;
  const speed = 7.67;
  return JSON.stringify({
    type: "state",
    entity_path: id,
    t,
    position: [radius * Math.cos(theta), radius * Math.sin(theta), 0],
    velocity: [-speed * Math.sin(theta), speed * Math.cos(theta), 0],
    semi_major_axis: radius,
    eccentricity: 0.001,
    inclination: 0.9,
    raan: 0,
    argument_of_periapsis: 0,
    true_anomaly: theta,
    altitude: radius - 6378.137,
    specific_energy: -398600.4418 / (2 * radius),
    angular_momentum: radius * speed,
    velocity_mag: speed,
  });
}

/**
 * Open the viewer on a server that has `BACKLOG_S` of data at once and sends
 * one more sample of each satellite every 100 ms. It leaves out what is within
 * `gap`, and gives that when asked for a part of it, one satellite 3 s after another.
 */
export async function openLiveStream(
  page: Page,
  ids: string[] = ["sat"],
  gap: [number, number] = [0, 0],
): Promise<void> {
  await page.routeWebSocket(/\/ws$/, (ws) => {
    ws.send(
      JSON.stringify({
        type: "info",
        mu: 398600.4418,
        dt: SAMPLE_S,
        output_interval: SAMPLE_S,
        stream_interval: SAMPLE_S,
        central_body: "earth",
        central_body_radius: 6378.137,
        epoch_jd: null,
        satellites: ids.map((id, i) => ({ id, name: id, altitude: 400 + i * 100, period: 5554 })),
      }),
    );
    ws.send(JSON.stringify({ type: "history", states: [] }));
    let t = 0;
    const radius = (id: string) => 6778 + ids.indexOf(id) * 100;
    const sendNext = () => {
      const isLeftOut = t > gap[0] && t < gap[1];
      for (const id of isLeftOut ? [] : ids) ws.send(state(id, t, radius(id)));
      t += SAMPLE_S;
    };
    ws.onMessage((message) => {
      const { type, t_min, t_max, entity_path: id } = JSON.parse(message.toString());
      if (type !== "query_range" || t_min <= gap[0] || t_max >= gap[1]) return;
      const states: unknown[] = [];
      for (let at = Math.ceil(t_min / SAMPLE_S) * SAMPLE_S; at <= t_max; at += SAMPLE_S) {
        states.push(JSON.parse(state(id, at, radius(id))));
      }
      const reply = JSON.stringify({ type: "query_range_response", t_min, t_max, states });
      setTimeout(() => ws.send(reply), ids.indexOf(id) * 3000);
    });
    while (t <= BACKLOG_S) sendNext();
    const timer = setInterval(sendNext, 100);
    ws.onClose(() => clearInterval(timer));
  });
  await page.goto("/");
  await expect(page.getByTestId("playback-mode")).toHaveText("Live", { timeout: 15_000 });
}

/** First and last time the charts are given, for one satellite or several. */
export function chartSpan(page: Page): Promise<[number, number] | null> {
  return page.evaluate(() => {
    const w = window as unknown as Record<string, any>;
    const t: ArrayLike<number> | undefined = w.__debug_is_multi_satellite
      ? w.__debug_multi_chart_data?.altitude?.t
      : w.__debug_chart_data?.t;
    return t && t.length > 0 ? [t[0], t[t.length - 1]] : null;
  });
}

/**
 * Drag over the first chart between two fractions of its width, as slowly as a
 * hand does: new data reaches the charts before the release. Returns the range
 * dragged over, on the axis drawn at the time, which `axisLog` has recorded.
 */
export async function dragOverChart(
  page: Page,
  from: number,
  to: number,
  axisLog: () => Promise<[number, number][]>,
): Promise<[number, number]> {
  const box = await page.locator(".uplot .u-over").first().boundingBox();
  if (!box) throw new Error("the chart has no box");
  const y = box.y + box.height / 2;
  await expect.poll(async () => (await axisLog()).length, { timeout: 30_000 }).toBeGreaterThan(0);
  await page.mouse.move(box.x + box.width * from, y);
  await page.mouse.down();
  const pressedAt = await chartSpan(page);
  if (!pressedAt) throw new Error("the chart holds no sample");
  for (let i = 1; i <= 8; i++) {
    await page.mouse.move(box.x + box.width * (from + ((to - from) * i) / 8), y);
    await page.waitForTimeout(100);
  }
  await expect
    .poll(async () => (await chartSpan(page))?.[1], { timeout: 30_000 })
    .toBeGreaterThan(pressedAt[1]);
  // The axis rests during the drag.
  const [min, max] = (await axisLog()).at(-1) as [number, number];
  await page.mouse.up();
  return [min + from * (max - min), min + to * (max - min)];
}

/**
 * Record the range of the first chart's x axis on each frame that draws it, from
 * now on. It is worked out from where the tick labels are drawn, to about 1% of
 * the range, so it is what the reader of the chart sees.
 */
export async function recordAxis(page: Page): Promise<() => Promise<[number, number][]>> {
  await page.evaluate(() => {
    const w = window as unknown as { __axis: [number, number][] };
    w.__axis = [];
    const fillText = CanvasRenderingContext2D.prototype.fillText;
    let ticks: { x: number; value: number }[] = [];
    CanvasRenderingContext2D.prototype.fillText = function (text, x, y, max) {
      const first = document.querySelector(".uplot canvas");
      // uPlot centers the labels of the x axis on their ticks, not those of the y axis.
      if (this.canvas === first && this.textAlign === "center" && /^[\d,.]+$/.test(text)) {
        ticks.push({ x, value: Number(text.replaceAll(",", "")) });
      }
      return fillText.call(this, text, x, y, max);
    };
    // The chart may be drawn more than once in a frame: only the last one counts.
    const clearRect = CanvasRenderingContext2D.prototype.clearRect;
    CanvasRenderingContext2D.prototype.clearRect = function (...rect) {
      if (this.canvas === document.querySelector(".uplot canvas")) ticks = [];
      return clearRect.apply(this, rect);
    };
    const frame = () => {
      const canvas = document.querySelector<HTMLCanvasElement>(".uplot canvas");
      const plot = document.querySelector<HTMLElement>(".uplot .u-over");
      if (ticks.length > 1 && canvas && plot) {
        const scale = canvas.width / canvas.clientWidth;
        const [a, b] = [ticks[0], ticks[ticks.length - 1]];
        const at = (px: number) =>
          a.value + ((px * scale - a.x) / (b.x - a.x)) * (b.value - a.value);
        w.__axis.push([at(plot.offsetLeft), at(plot.offsetLeft + plot.clientWidth)]);
      }
      ticks = [];
      requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  });
  return () => page.evaluate(() => (window as unknown as { __axis: [number, number][] }).__axis);
}

/** Whether an axis read by `recordAxis` shows `range`. */
export function showsRange(axis: [number, number] | undefined, range: [number, number]): boolean {
  const tolerance = 0.02 * (range[1] - range[0]);
  return (
    axis !== undefined &&
    Math.abs(axis[0] - range[0]) < tolerance &&
    Math.abs(axis[1] - range[1]) < tolerance
  );
}
