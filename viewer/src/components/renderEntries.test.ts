import { describe, expect, it } from "vitest";
import type { OrbitPoint } from "../orbit.js";
import type { TrailBuffer } from "../utils/TrailBuffer.js";
import { bodySources, buildRenderEntries, paletteIndices } from "./renderEntries.js";

const buf = (length: number) => ({ length }) as TrailBuffer;
const pt = () => ({}) as OrbitPoint;

describe("paletteIndices", () => {
  it("counts the satellites first, as the charts do", () => {
    const ids = ["/world/celestial_body/moon", "/world/ref/a", "/world/sat/a", "/world/sat/b"];
    const indices = paletteIndices(
      buildRenderEntries(new Map(ids.map((id) => [id, buf(1)])), undefined),
    );

    expect(indices.get("/world/sat/a")).toBe(0);
    expect(indices.get("/world/sat/b")).toBe(1);
    expect(indices.get("/world/celestial_body/moon")).toBe(2);
    expect(indices.get("/world/ref/a")).toBe(3);
  });
});

describe("buildRenderEntries", () => {
  it("renders a satellite that has a position but no trail", () => {
    const entries = buildRenderEntries(new Map(), new Map([["a", pt()]]));
    expect(entries.map((e) => e.satId)).toEqual(["a"]);
    expect(entries[0].buf).toBeUndefined();
    expect(entries[0].pos).toBeDefined();
  });

  it("includes trail-having satellites and skips empty trails", () => {
    const tb = new Map([
      ["a", buf(5)],
      ["b", buf(0)], // empty trail, no position → not rendered
    ]);
    expect(buildRenderEntries(tb, undefined).map((e) => e.satId)).toEqual(["a"]);
  });

  it("unions trails and positions (trail-having first, no duplicates)", () => {
    const tb = new Map([["a", buf(3)]]);
    const sp = new Map<string, OrbitPoint | null>([
      ["a", pt()],
      ["b", pt()],
    ]);
    expect(buildRenderEntries(tb, sp).map((e) => e.satId)).toEqual(["a", "b"]);
  });

  it("excludes null positions", () => {
    const sp = new Map<string, OrbitPoint | null>([["a", null]]);
    expect(buildRenderEntries(new Map(), sp)).toEqual([]);
  });

  it("exposes both the buffer and the position for a satellite that has both", () => {
    const tb = new Map([["a", buf(2)]]);
    const sp = new Map<string, OrbitPoint | null>([["a", pt()]]);
    const [entry] = buildRenderEntries(tb, sp);
    expect(entry.buf?.length).toBe(2);
    expect(entry.pos).toBeDefined();
  });
});

describe("bodySources", () => {
  const OUTBOUND = "/world/celestial_body/moon/outbound";
  const RETURN = "/world/celestial_body/moon/return";
  const at = (satId: string, t: number) => ({ satId, buf: undefined, pos: { t } as OrbitPoint });

  // Outside its span a piece's position is clamped to its end: outbound covers
  // 0..100 and return 200..300.
  it("draws a body recorded in pieces from the piece that covers the time", () => {
    expect(bodySources([at(OUTBOUND, 50), at(RETURN, 200)], 50, null).get("moon")).toBe(OUTBOUND);
    expect(bodySources([at(OUTBOUND, 100), at(RETURN, 250)], 250, null).get("moon")).toBe(RETURN);
  });

  it("draws the body from the centred piece", () => {
    const entries = [at(OUTBOUND, 100), at(RETURN, 250)];
    expect(bodySources(entries, 250, OUTBOUND).get("moon")).toBe(OUTBOUND);
  });

  it("keeps different bodies apart and leaves satellites out", () => {
    const sources = bodySources(
      [at("/world/celestial_body/sun", 0), at(RETURN, 0), at("/world/sat/a", 0)],
      0,
      null,
    );
    expect([...sources]).toEqual([
      ["sun", "/world/celestial_body/sun"],
      ["moon", RETURN],
    ]);
  });

  it("still draws a body whose sample has no time", () => {
    expect(bodySources([at(RETURN, Number.NaN)], 0, null).get("moon")).toBe(RETURN);
  });
});
