import { beforeEach, describe, expect, it, vi } from "vitest";
import { MultiChartDataWorkerClient } from "./multiChartDataWorkerClient.js";
import type { MultiWorkerToMainMessage } from "./protocol.js";

/** The Worker the client constructed, to send messages from. */
let worker: { onmessage: ((e: { data: MultiWorkerToMainMessage }) => void) | null };

beforeEach(() => {
  vi.stubGlobal(
    "Worker",
    class {
      onmessage = null;
      constructor() {
        worker = this;
      }
      postMessage() {}
      terminate() {}
    },
  );
  return () => {
    vi.unstubAllGlobals();
  };
});

function broadcast(...t: number[]) {
  worker.onmessage?.({
    data: {
      type: "multi-chart-data",
      metrics: [
        {
          metricName: "altitude",
          seriesLabels: ["A"],
          seriesColors: ["#fff"],
          buffers: [Float64Array.from(t).buffer, Float64Array.from(t).buffer],
        },
      ],
    },
  });
}

describe("MultiChartDataWorkerClient onData", () => {
  // The Worker does not repeat a broadcast while the data stays the same.
  it("hands the latest data to a callback registered after it arrived", () => {
    const client = new MultiChartDataWorkerClient();
    broadcast(0, 1);
    broadcast(0, 1, 2);

    const seen: number[][] = [];
    client.onData((data) => seen.push(Array.from(data.altitude?.t ?? [])));
    expect(seen).toEqual([[0, 1, 2]]);
    broadcast(3);
    expect(seen).toEqual([[0, 1, 2], [3]]);
  });

  it("does not call back before there is any data", () => {
    const client = new MultiChartDataWorkerClient();
    const onData = vi.fn();
    client.onData(onData);
    expect(onData).not.toHaveBeenCalled();
  });
});
