import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { OrbitPoint } from "../orbit.js";
import { useSourceRuntime } from "./useSourceRuntime.js";

// uneri's bundle constructs its Workers from `Worker`, which happy-dom lacks.
vi.hoisted(() => vi.stubGlobal("Worker", class {}));

beforeEach(() => vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true));
afterEach(() => vi.unstubAllGlobals());

// The chart Worker of the source being replaced drains the map it was rendered
// with until React renders again, so the next source's rows must not be in it.
it("puts a new source's points in ingest buffers the last render did not hand out", () => {
  let runtime!: ReturnType<typeof useSourceRuntime>;
  const Host = () => {
    runtime = useSourceRuntime();
    return null;
  };
  const root = createRoot(document.createElement("div"));
  act(() => root.render(createElement(Host)));
  const handedOut = runtime.ingestBuffers;

  act(() => {
    runtime.resetBuffers();
    runtime.setActiveSourceId("csv-0", "file");
    runtime.handleEvent("csv-0", {
      kind: "history-chunk",
      points: [{ t: 0, x: 7000, y: 0, z: 0, vx: 0, vy: 7.5, vz: 0 } as OrbitPoint],
      done: false,
    });
    expect(handedOut.size).toBe(0);
  });

  expect(runtime.ingestBuffers.get("default")?.latestT).toBe(0);
  act(() => root.unmount());
});
