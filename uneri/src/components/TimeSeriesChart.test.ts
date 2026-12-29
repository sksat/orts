import React, { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const uPlotMocks = vi.hoisted(() => {
  const instances: Array<{
    opts: any;
    data: any;
    setData: ReturnType<typeof vi.fn>;
    setSize: ReturnType<typeof vi.fn>;
    destroy: ReturnType<typeof vi.fn>;
    setSeries: ReturnType<typeof vi.fn>;
    root: HTMLDivElement;
    series: any[];
    select: { left: number; width: number };
    scales: { x: { min?: number; max?: number } };
  }> = [];
  const ctorSpy = vi.fn();
  return { instances, ctorSpy };
});

vi.mock("uplot", async () => {
  const actual = await vi.importActual<typeof import("uplot")>("uplot");
  const MockUPlot = vi.fn(function (this: any, opts: any, data: any, container: HTMLElement) {
    uPlotMocks.ctorSpy(opts, data, container);
    const root = document.createElement("div");
    // uPlot shows all of new data.
    const scaleToData = (next: any) => {
      inst.scales.x = { min: next[0][0], max: next[0][next[0].length - 1] };
    };
    const inst: any = {
      opts,
      data,
      root,
      series: opts.series ?? [],
      setData: vi.fn((next: any) => {
        inst.data = next;
        scaleToData(next);
      }),
      setSize: vi.fn(),
      destroy: vi.fn(),
      setSeries: vi.fn(),
      select: { left: 0, width: 0 },
      // A plot 100 px wide.
      posToVal: (px: number) =>
        inst.scales.x.min + (px / 100) * (inst.scales.x.max - inst.scales.x.min),
      scales: { x: { min: undefined, max: undefined } },
      batch: (fn: () => void) => fn(),
      setScale: vi.fn((_key: string, range: { min: number; max: number }) => {
        // uPlot writes to what it is given.
        range.min = Number(range.min);
        inst.scales.x = range;
      }),
    };
    scaleToData(data);
    uPlotMocks.instances.push(inst);
    return inst;
  }) as any;
  MockUPlot.rangeNum = actual.default.rangeNum;
  return { default: MockUPlot };
});

import {
  buildMultiSeriesConfig,
  computeLegendIsolation,
  float64NanToNull,
  type MultiSeriesData,
  safeYRange,
  TimeSeriesChart,
  withLinesAtEdges,
} from "./TimeSeriesChart.js";

const mockU = {} as any;

describe("safeYRange", () => {
  it("pads then delegates for constant data", () => {
    const [min, max] = safeYRange(mockU, 400, 400, "y");
    expect(min).toBeLessThan(400);
    expect(max).toBeGreaterThan(400);
    expect(max - min).toBeGreaterThan(0);
  });

  it("pads then delegates for near-constant data", () => {
    const [min, max] = safeYRange(mockU, 400.0, 400.001, "y");
    expect(min).toBeLessThan(400);
    expect(max).toBeGreaterThan(400.001);
  });

  it("handles zero constant values", () => {
    const [min, max] = safeYRange(mockU, 0, 0, "y");
    expect(min).toBeLessThan(0);
    expect(max).toBeGreaterThan(0);
  });

  it("handles negative near-constant values", () => {
    const [min, max] = safeYRange(mockU, -30.456, -30.456, "y");
    expect(min).toBeLessThan(-30.456);
    expect(max).toBeGreaterThan(-30.456);
  });

  it("delegates to uPlot.rangeNum for normal data ranges", () => {
    const [min, max] = safeYRange(mockU, 0, 100, "y");
    expect(min).toBeLessThanOrEqual(0);
    expect(max).toBeGreaterThanOrEqual(100);
  });

  it("delegates to uPlot.rangeNum for moderate variation", () => {
    const [min, max] = safeYRange(mockU, 400, 450, "y");
    expect(min).toBeLessThan(400);
    expect(max).toBeGreaterThan(450);
  });

  it("no soft-zero: axis doesn't pull to 0 for positive data", () => {
    const [min, max] = safeYRange(mockU, 395, 405, "y");
    // Without soft-zero, min should stay near 395, not go to 0
    expect(min).toBeGreaterThan(390);
    expect(max).toBeLessThan(410);
  });
});

describe("buildMultiSeriesConfig", () => {
  it("returns just x-axis entry for zero series", () => {
    const result = buildMultiSeriesConfig([]);
    expect(result).toHaveLength(1);
    expect(result[0]).toEqual({});
  });

  it("returns x-axis + one y-series for single series", () => {
    const result = buildMultiSeriesConfig([{ label: "SSO", color: "#f00" }]);
    expect(result).toHaveLength(2);
    expect(result[0]).toEqual({});
    expect(result[1]).toEqual({
      label: "SSO",
      stroke: "#f00",
      width: 1.5,
      spanGaps: true,
    });
  });

  // A gap means "no sample landed here" for aligned satellites, and the line
  // stays continuous across it. A caller whose gaps mean "no value exists
  // here" asks for the line to break instead.
  it("breaks the line at gaps when the caller asks", () => {
    const result = buildMultiSeriesConfig([{ label: "x", color: "#f00" }], false);
    expect(result[1].spanGaps).toBe(false);
  });

  it("returns correct config for three series", () => {
    const result = buildMultiSeriesConfig([
      { label: "A", color: "#f00" },
      { label: "B", color: "#0f0" },
      { label: "C", color: "#00f" },
    ]);
    expect(result).toHaveLength(4);
    expect(result[0]).toEqual({});
    expect(result[1].label).toBe("A");
    expect(result[1].stroke).toBe("#f00");
    expect(result[1].spanGaps).toBe(true);
    expect(result[2].label).toBe("B");
    expect(result[2].stroke).toBe("#0f0");
    expect(result[2].spanGaps).toBe(true);
    expect(result[3].label).toBe("C");
    expect(result[3].stroke).toBe("#00f");
    expect(result[3].spanGaps).toBe(true);
  });

  it("preserves color and label exactly", () => {
    const result = buildMultiSeriesConfig([{ label: "ISS (ZARYA)", color: "rgba(255,0,0,0.8)" }]);
    expect(result[1].label).toBe("ISS (ZARYA)");
    expect(result[1].stroke).toBe("rgba(255,0,0,0.8)");
  });
});

describe("float64NanToNull", () => {
  it("converts NaN to null for uPlot compatibility", () => {
    const input = new Float64Array([0.1, NaN, 0.3, NaN, 0.5]);
    const result = float64NanToNull(input);
    expect(result).toEqual([0.1, null, 0.3, null, 0.5]);
  });

  it("preserves all values when no NaN present", () => {
    const input = new Float64Array([1.0, 2.0, 3.0]);
    const result = float64NanToNull(input);
    expect(result).toEqual([1.0, 2.0, 3.0]);
  });

  it("handles empty array", () => {
    const input = new Float64Array([]);
    const result = float64NanToNull(input);
    expect(result).toEqual([]);
  });

  it("handles all-NaN array", () => {
    const input = new Float64Array([NaN, NaN, NaN]);
    const result = float64NanToNull(input);
    expect(result).toEqual([null, null, null]);
  });

  it("passes Infinity through unchanged", () => {
    const input = new Float64Array([1.0, Infinity, -Infinity, NaN]);
    const result = float64NanToNull(input);
    expect(result).toEqual([1.0, Infinity, -Infinity, null]);
  });
});

describe("withLinesAtEdges", () => {
  const t = [0, 1000, 2000];
  const chart = (ys: (number | null)[][], series: object = {}) =>
    ({ data: [t, ...ys], series: [{}, ...ys.map(() => series)] }) as any;
  const edges = (min: number, max: number) => ({ min, max });

  it("takes in the line between two samples, with only the nearest one given", () => {
    expect(withLinesAtEdges(chart([[400, 600, 0]]), edges(200, 400), 400, 400)).toEqual([400, 480]);
  });

  it("takes in every line shown, and none beyond the samples", () => {
    const two = chart([
      [0, 100, 100],
      [0, -100, -100],
    ]);
    expect(withLinesAtEdges(two, edges(500, 1500), 100, 100)).toEqual([-100, 100]);
    two.series[2] = { show: false };
    expect(withLinesAtEdges(two, edges(500, 1500), 100, 100)).toEqual([50, 100]);
    expect(withLinesAtEdges(two, edges(-500, 2500), 7, 8)).toEqual([7, 8]);
  });

  it("follows a line over a gap only where it is drawn", () => {
    const ys = [[0, null, 100]];
    expect(withLinesAtEdges(chart(ys), edges(500, 1500), 50, 50)).toEqual([50, 50]);
    expect(withLinesAtEdges(chart(ys, { spanGaps: true }), edges(500, 1500), 50, 50)).toEqual([
      25, 75,
    ]);
  });

  it("changes nothing when all the data is shown", () => {
    expect(withLinesAtEdges(chart([[400, 600, 0]]), null, 1, 2)).toEqual([1, 2]);
  });
});

describe("computeLegendIsolation", () => {
  // currentShow is indexed like uPlot series: [0]=x-axis (always true), [1..N]=y-series

  it("isolates clicked series when all are visible", () => {
    // 3 y-series, all visible, click series 2
    const result = computeLegendIsolation(2, [true, true, true, true]);
    expect(result).toEqual([true, false, true, false]);
  });

  it("shows all when clicking the already-isolated series", () => {
    // Only series 2 visible → click series 2 → un-isolate (show all)
    const result = computeLegendIsolation(2, [true, false, true, false]);
    expect(result).toEqual([true, true, true, true]);
  });

  it("isolates clicked series when some others are hidden", () => {
    // Series 3 hidden, click series 1 → isolate series 1
    const result = computeLegendIsolation(1, [true, true, true, false]);
    expect(result).toEqual([true, true, false, false]);
  });

  it("isolates a currently-hidden series when clicked", () => {
    // Series 2 hidden, click series 2 → isolate it (show only series 2)
    const result = computeLegendIsolation(2, [true, true, false, true]);
    expect(result).toEqual([true, false, true, false]);
  });

  it("toggles back to all visible for single y-series", () => {
    // 1 y-series, it's already the only one → click → show all (no change)
    const result = computeLegendIsolation(1, [true, true]);
    expect(result).toEqual([true, true]);
  });

  it("isolates with two y-series", () => {
    const result = computeLegendIsolation(1, [true, true, true]);
    expect(result).toEqual([true, true, false]);
  });

  it("un-isolates with two y-series", () => {
    const result = computeLegendIsolation(1, [true, true, false]);
    expect(result).toEqual([true, true, true]);
  });

  it("returns unchanged for out-of-range index", () => {
    const input = [true, true, true];
    expect(computeLegendIsolation(0, input)).toEqual(input);
    expect(computeLegendIsolation(3, input)).toEqual(input);
    expect(computeLegendIsolation(-1, input)).toEqual(input);
  });
});

describe("TimeSeriesChart lifecycle", () => {
  let host: HTMLDivElement;
  let observeCalls: number;
  let disconnectCalls: number;
  const origResizeObserver = globalThis.ResizeObserver;
  const origRaf = globalThis.requestAnimationFrame;

  beforeEach(() => {
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    uPlotMocks.instances.length = 0;
    uPlotMocks.ctorSpy.mockClear();
    observeCalls = 0;
    disconnectCalls = 0;
    host = document.createElement("div");
    document.body.appendChild(host);
    globalThis.ResizeObserver = class {
      observe() {
        observeCalls++;
      }
      unobserve() {}
      disconnect() {
        disconnectCalls++;
      }
    } as any;
    globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) => {
      cb(0);
      return 0;
    }) as any;
  });

  afterEach(() => {
    host.remove();
    globalThis.ResizeObserver = origResizeObserver;
    globalThis.requestAnimationFrame = origRaf;
  });

  it("updates streaming single-series data via setData without recreating uPlot or ResizeObserver", () => {
    const root = createRoot(host);
    const d0: [Float64Array, Float64Array] = [new Float64Array([0, 1]), new Float64Array([10, 11])];

    act(() => {
      root.render(React.createElement(TimeSeriesChart, { title: "Alt", yLabel: "km", data: d0 }));
    });

    expect(uPlotMocks.ctorSpy).toHaveBeenCalledTimes(1);
    const inst = uPlotMocks.instances[0];
    // Initial mount passes data to constructor; no redundant immediate setData.
    expect(inst.setData).toHaveBeenCalledTimes(0);
    expect(observeCalls).toBe(1);
    expect(disconnectCalls).toBe(0);

    for (let tick = 1; tick <= 5; tick++) {
      const next: [Float64Array, Float64Array] = [
        new Float64Array([0, 1, tick + 1]),
        new Float64Array([10, 11, 10 + tick]),
      ];
      act(() => {
        root.render(
          React.createElement(TimeSeriesChart, { title: "Alt", yLabel: "km", data: next }),
        );
      });
    }

    expect(uPlotMocks.ctorSpy).toHaveBeenCalledTimes(1);
    expect(inst.destroy).toHaveBeenCalledTimes(0);
    expect(inst.setData).toHaveBeenCalledTimes(5);
    expect(observeCalls).toBe(1);
    expect(disconnectCalls).toBe(0);

    // Structural-only prop change (same data ref) recreates chart, and the very
    // next data update must still be applied (not dropped).
    const sameData: [Float64Array, Float64Array] = [
      new Float64Array([0, 1, 6]),
      new Float64Array([10, 11, 15]),
    ];
    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, {
          title: "Alt",
          yLabel: "km",
          color: "#0f0",
          data: sameData,
        }),
      );
    });
    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, {
          title: "Alt",
          yLabel: "km",
          color: "#ff0",
          data: sameData,
        }),
      );
    });
    expect(uPlotMocks.ctorSpy).toHaveBeenCalledTimes(2);
    const inst2 = uPlotMocks.instances[1];
    expect(inst2.setData).toHaveBeenCalledTimes(0);

    const afterColor: [Float64Array, Float64Array] = [
      new Float64Array([0, 1, 6, 7]),
      new Float64Array([10, 11, 15, 16]),
    ];
    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, {
          title: "Alt",
          yLabel: "km",
          color: "#ff0",
          data: afterColor,
        }),
      );
    });
    expect(inst2.setData).toHaveBeenCalledTimes(1);
    expect(inst2.data).toBe(afterColor);

    // Leading NaN in single-series data is converted to null so uPlot still charts later values.
    const withLeadingNan: [Float64Array, Float64Array] = [
      new Float64Array([0, 1, 2]),
      new Float64Array([NaN, 11, 12]),
    ];
    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, {
          title: "Alt",
          yLabel: "km",
          color: "#ff0",
          data: withLeadingNan,
        }),
      );
    });
    expect(inst2.setData).toHaveBeenCalledTimes(2);
    expect(inst2.data[1]).toEqual([null, 11, 12]);

    act(() => {
      root.unmount();
    });
    expect(inst2.destroy).toHaveBeenCalledTimes(1);
    expect(disconnectCalls).toBe(1);
  });

  it("reuses uPlot for multiData updates, passes NaN-free Float64Array zero-copy, and recreates only on series structure change", () => {
    const root = createRoot(host);
    const series2 = [
      { label: "SAT-A", color: "#f00" },
      { label: "SAT-B", color: "#0f0" },
    ];
    const cleanVals = new Float64Array([1, 2, 3]);
    const gappedVals = new Float64Array([4, NaN, 6]);
    const m0: MultiSeriesData = {
      t: new Float64Array([0, 1, 2]),
      values: [cleanVals, gappedVals],
      series: series2,
    };

    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, { title: "Multi", yLabel: "km", multiData: m0 }),
      );
    });

    expect(uPlotMocks.ctorSpy).toHaveBeenCalledTimes(1);
    const inst0 = uPlotMocks.instances[0];
    // Clean series passed zero-copy as the original Float64Array; NaN series converted to null[].
    expect(inst0.data[1]).toBe(cleanVals);
    expect(inst0.data[2]).toEqual([4, null, 6]);

    // Streaming update with same series structure -> setData only, no recreate.
    const nextClean = new Float64Array([1, 2, 3, 4]);
    const m1: MultiSeriesData = {
      t: new Float64Array([0, 1, 2, 3]),
      values: [nextClean, new Float64Array([4, 5, 6, 7])],
      series: [
        { label: "SAT-A", color: "#f00" },
        { label: "SAT-B", color: "#0f0" },
      ],
    };
    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, { title: "Multi", yLabel: "km", multiData: m1 }),
      );
    });

    expect(uPlotMocks.ctorSpy).toHaveBeenCalledTimes(1);
    expect(inst0.destroy).toHaveBeenCalledTimes(0);
    expect(inst0.setData).toHaveBeenCalledTimes(1);
    expect(inst0.data[1]).toBe(nextClean);

    // Adding a 3rd series -> must destroy & recreate uPlot.
    const m2: MultiSeriesData = {
      t: new Float64Array([0, 1, 2, 3]),
      values: [nextClean, new Float64Array([4, 5, 6, 7]), new Float64Array([8, 9, 10, 11])],
      series: [...series2, { label: "SAT-C", color: "#00f" }],
    };
    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, { title: "Multi", yLabel: "km", multiData: m2 }),
      );
    });

    expect(uPlotMocks.ctorSpy).toHaveBeenCalledTimes(2);
    expect(inst0.destroy).toHaveBeenCalledTimes(1);

    // Clearing to <2 points pushes empty arrays matching series count (no stale data left on screen).
    const inst1 = uPlotMocks.instances[1];
    const emptyMulti: MultiSeriesData = {
      t: new Float64Array([]),
      values: [new Float64Array([]), new Float64Array([]), new Float64Array([])],
      series: [...series2, { label: "SAT-C", color: "#00f" }],
    };
    act(() => {
      root.render(
        React.createElement(TimeSeriesChart, {
          title: "Multi",
          yLabel: "km",
          data: [new Float64Array([0, 1]), new Float64Array([10, 11])],
          multiData: emptyMulti,
        }),
      );
    });
    expect(inst1.setData).toHaveBeenCalledTimes(1);
    expect(inst1.data).toHaveLength(4);
    expect(inst1.data[0]).toHaveLength(0);

    act(() => {
      root.unmount();
    });
  });

  describe("dragged over", () => {
    let root: ReturnType<typeof createRoot>;
    const onZoom = vi.fn();
    const render = (last: number | null) =>
      act(() => {
        const data: [Float64Array, Float64Array] | null =
          last === null ? null : [new Float64Array([0, last]), new Float64Array([1, 2])];
        root.render(
          React.createElement(TimeSeriesChart, { title: "Alt", yLabel: "km", data, onZoom }),
        );
      });
    const chart = () => uPlotMocks.instances[0];
    const fire = (type: "mousedown" | "mouseup", button = 0) => {
      const event = { button, target: chart().root };
      chart().opts.cursor.bind[type](chart(), chart().root, () => null)(event);
    };
    const release = (left: number, width: number) => {
      chart().select = { left, width };
      fire("mouseup");
      chart().select = { left: 0, width: 0 };
    };
    beforeEach(() => {
      onZoom.mockClear();
      root = createRoot(host);
    });
    afterEach(() => act(() => root.unmount()));

    it("does not zoom into all of an axis whose end is rounded in the selection", () => {
      render(100);
      chart().scales.x = { min: 0.2, max: 0.9 };
      expect(chart().posToVal(100)).toBeLessThan(0.9);
      fire("mousedown");
      release(0, 100);
      expect(onZoom).not.toHaveBeenCalled();
    });

    it("rests its x axis from the press on, and draws the new data", () => {
      render(100);
      fire("mousedown");
      render(200);
      expect(chart().data[0][1]).toBe(200);
      expect(chart().scales.x).toEqual({ min: 0, max: 100 });
      release(20, 40);
      expect(onZoom.mock.calls).toEqual([[20, 60]]);
      // The caller has yet to answer to the zoom, which a click does not undo.
      chart().scales.x = { min: 20, max: 60 };
      fire("mousedown");
      release(0, 0);
      expect(chart().scales.x).toEqual({ min: 20, max: 60 });
      render(300);
      expect(chart().scales.x).toEqual({ min: 0, max: 300 });
    });

    it("scales the y axis to the line in a range zoomed to between two samples", () => {
      render(100);
      fire("mousedown");
      release(20, 40);
      // uPlot gives the values of the nearest sample only.
      const [min, max] = chart().opts.scales.y.range(chart(), 1, 1, "y");
      expect(min).toBeLessThanOrEqual(1.2);
      expect(max).toBeGreaterThanOrEqual(1.6);
    });

    it("catches up with the data on a release that zooms into nothing", () => {
      for (const [left, width] of [
        [20, 0],
        [0, 100],
      ]) {
        render(100);
        fire("mousedown");
        render(200);
        release(left, width);
        expect(chart().scales.x).toEqual({ min: 0, max: 200 });
      }
      expect(onZoom).not.toHaveBeenCalled();
    });

    it("reports nothing for a chart that was built again since the press", () => {
      render(100);
      fire("mousedown");
      act(() => {
        root.render(
          React.createElement(TimeSeriesChart, { title: "Alt", yLabel: "m", data: null, onZoom }),
        );
      });
      expect(uPlotMocks.instances).toHaveLength(2);
      release(20, 40);
      expect(onZoom).not.toHaveBeenCalled();
    });

    it("goes on when another button is released", () => {
      render(100);
      fire("mousedown");
      fire("mouseup", 2);
      render(200);
      expect(chart().scales.x).toEqual({ min: 0, max: 100 });
    });

    it("reports nothing without data, nor when new data scales the axis", () => {
      render(null);
      fire("mousedown");
      release(20, 40);
      render(100);
      fire("mousedown");
      render(null);
      // uPlot keeps the axis it had when the data goes.
      chart().scales.x = { min: 0, max: 100 };
      release(20, 40);
      render(100);
      render(200);
      expect(onZoom).not.toHaveBeenCalled();
    });
  });

  describe("given the range to show", () => {
    const upTo = (last: number): [Float64Array, Float64Array] => [
      new Float64Array([0, last]),
      new Float64Array([1, 2]),
    ];
    const zoom = { xRange: Object.freeze({ min: 20, max: 60 }) };
    let root: ReturnType<typeof createRoot>;
    const render = (props: Partial<React.ComponentProps<typeof TimeSeriesChart>>) =>
      act(() => {
        root.render(React.createElement(TimeSeriesChart, { title: "Alt", yLabel: "km", ...props }));
      });
    beforeEach(() => {
      root = createRoot(host);
    });
    afterEach(() => act(() => root.unmount()));

    it("shows it from the start, as new data arrives, and on a chart built again", () => {
      render({ data: upTo(100), ...zoom });
      expect(uPlotMocks.instances[0].scales.x).toEqual(zoom.xRange);
      render({ data: upTo(200), xRange: { ...zoom.xRange } });
      expect(uPlotMocks.instances[0].data[0][1]).toBe(200);
      expect(uPlotMocks.instances[0].scales.x).toEqual(zoom.xRange);
      render({ data: upTo(200), ...zoom, yLabel: "m" });
      expect(uPlotMocks.instances[1].scales.x).toEqual(zoom.xRange);
    });

    it("follows it without new data, and shows all the data without it", () => {
      const data = upTo(100);
      render({ data });
      const inst = uPlotMocks.instances[0];
      render({ data, ...zoom });
      expect(inst.scales.x).toEqual(zoom.xRange);
      const { length } = inst.setData.mock.calls;
      render({ data, xRange: { ...zoom.xRange } });
      expect(inst.setData).toHaveBeenCalledTimes(length);
      render({ data, xRange: null });
      expect(inst.scales.x).toEqual({ min: 0, max: 100 });
    });

    it("reports a double click after uPlot has shown all the data", () => {
      const calls: string[] = [];
      render({ data: upTo(100), ...zoom, onZoomReset: () => calls.push("reset") });
      const inst = uPlotMocks.instances[0];
      const showAll = () => calls.push("all");
      inst.opts.cursor.bind.dblclick(inst, null, showAll)(new MouseEvent("dblclick"));
      expect(calls).toEqual(["all", "reset"]);
    });

    it("shows a range that came during a drag once nothing is zoomed into", () => {
      const data = upTo(100);
      render({ data });
      const inst = uPlotMocks.instances[0];
      const fire = (type: "mousedown" | "mouseup") =>
        inst.opts.cursor.bind[type](inst, inst.root, () => null)({ button: 0, target: inst.root });
      fire("mousedown");
      render({ data, ...zoom });
      expect(inst.scales.x).toEqual({ min: 0, max: 100 });
      fire("mouseup");
      expect(inst.scales.x).toEqual(zoom.xRange);
    });
  });
});
