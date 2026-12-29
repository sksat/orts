import { describe, expect, it } from "vitest";
import { coversBuffered } from "./coversBuffered.js";

describe("coversBuffered", () => {
  it("is false before DuckDB has any row of the interval", () => {
    expect(coversBuffered([], [0, 10, 20])).toBe(false);
  });

  it("is false while DuckDB answers for the interval before a seek", () => {
    // 700..1000 s was shown; the chart now shows 400..700 s.
    expect(coversBuffered([700], [400, 500, 600, 700])).toBe(false);
    // 400..700 s was shown; the chart now shows 500..800 s.
    expect(coversBuffered([500, 600, 700], [500, 600, 700, 800])).toBe(false);
  });

  it("is true once both ends are reached, with fewer points between", () => {
    expect(coversBuffered([400, 700], [400, 500, 600, 700])).toBe(true);
    expect(coversBuffered([0, 1000], [0, 500, 1000])).toBe(true);
  });

  it("is true when the buffer holds only the newest part", () => {
    expect(coversBuffered([0, 500, 1000], [900, 950, 1000])).toBe(true);
    expect(coversBuffered([0, 500], [])).toBe(true);
  });

  it("allows a downsampled answer to end one bucket early", () => {
    expect(coversBuffered([0, 500, 995], [0, 500, 1000])).toBe(true);
    expect(coversBuffered([0, 500, 980], [0, 500, 1000])).toBe(false);
  });
});
