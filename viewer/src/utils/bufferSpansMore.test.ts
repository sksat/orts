import { describe, expect, it } from "vitest";
import { bufferSpansMore } from "./bufferSpansMore.js";

describe("bufferSpansMore", () => {
  it("is true before DuckDB has any row of the interval", () => {
    expect(bufferSpansMore([0, 10, 20], [])).toBe(true);
  });

  it("is true while DuckDB answers for the interval before a seek", () => {
    // 700..1000 s was shown; the chart now shows 400..700 s.
    expect(bufferSpansMore([400, 500, 600, 700], [700])).toBe(true);
    // 400..700 s was shown; the chart now shows 500..800 s.
    expect(bufferSpansMore([500, 600, 700, 800], [500, 600, 700])).toBe(true);
  });

  it("is false once DuckDB spans the same, with fewer points or one bucket less", () => {
    expect(bufferSpansMore([400, 500, 600, 700], [400, 700])).toBe(false);
    expect(bufferSpansMore([0, 500, 1000], [0, 500, 995])).toBe(false);
  });

  it("stays true where the buffer has every row and DuckDB's last bucket ends early", () => {
    // 50,000 rows of 1 s, cut at 2299 s: DuckDB's last row there is at 2275 s.
    expect(bufferSpansMore([0, 1, 2298, 2299], [0, 25, 2275])).toBe(true);
  });

  it("is false when the buffer holds only the newest part of a long run", () => {
    // 80,101 rows of 10 s, cut at 62.5%: DuckDB's buckets are 400 s wide, so its
    // last row is 390 s before the buffer's, more than half of what that holds.
    expect(bufferSpansMore([500_000, 500_620], [0, 250_000, 500_230])).toBe(false);
  });

  it("is false when the buffer holds nothing to draw a line with", () => {
    expect(bufferSpansMore([], [])).toBe(false);
    expect(bufferSpansMore([700], [])).toBe(false);
    expect(bufferSpansMore([700], [500, 600])).toBe(false);
  });
});
