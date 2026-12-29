import { describe, expect, it, vi } from "vitest";
import {
  commonEnd,
  dataForZoom,
  fullestInRange,
  hasWholeRange,
  samplesAround,
} from "./zoomData.js";

// uneri's bundle constructs its Workers from `Worker`, which happy-dom lacks.
vi.hoisted(() => vi.stubGlobal("Worker", class {}));

/** Samples from `first` to `last`, `step` apart. */
const samples = (first: number, last: number, step: number) =>
  Float64Array.from({ length: Math.floor((last - first) / step) + 1 }, (_, i) => first + i * step);
const pick = (range: [number, number], ...candidates: (Float64Array | null)[]) =>
  fullestInRange(candidates, (t) => t, { tMin: range[0], tMax: range[1] });

describe("fullestInRange", () => {
  it("prefers the finer of two that span the range", () => {
    const coarse = samples(0, 1000, 100);
    const fine = samples(400, 600, 10);
    expect(pick([400, 600], coarse, fine)).toBe(fine);
    expect(pick([400, 600], fine, coarse)).toBe(fine);
  });

  it("prefers the one that spans more, however fine the other is", () => {
    const newest = samples(590, 1000, 0.5);
    const coarse = samples(400, 600, 20);
    expect(pick([400, 600], newest, coarse)).toBe(coarse);
    expect(pick([400, 600], coarse, newest)).toBe(coarse);
    expect(pick([400, 600], coarse, samples(0, 410, 0.5))).toBe(coarse);
  });

  it("prefers a line over the whole range to more samples in the middle", () => {
    const whole = Float64Array.of(0, 100);
    expect(pick([10, 90], whole, samples(30, 70, 5))).toBe(whole);
    expect(pick([10, 90], samples(30, 70, 5), whole)).toBe(whole);
  });

  it("prefers one that draws a line between two samples over one that does not", () => {
    const stale = samples(0, 400, 100);
    const buffered = samples(300, 500, 100);
    const single = Float64Array.of(450);
    expect(pick([410, 490], stale, single, buffered)).toBe(buffered);
    expect(pick([410, 490], buffered, single)).toBe(buffered);
    const later = samples(450, 500, 10);
    expect(pick([410, 490], stale, later)).toBe(later);
    // Both hold the sample at 400, but only one goes on from there.
    expect(pick([390, 490], stale, buffered)).toBe(buffered);
  });

  it("keeps the earliest of equals, also where none has a line", () => {
    const whole = samples(0, 1000, 100);
    expect(pick([400, 600], whole, samples(0, 1000, 100))).toBe(whole);
    expect(pick([2000, 3000], whole, new Float64Array())).toBe(whole);
  });

  it("skips what is not there", () => {
    const only = samples(0, 100, 10);
    expect(pick([0, 100], null, only)).toBe(only);
    expect(pick([0, 100], null)).toBeNull();
  });
});

describe("dataForZoom", () => {
  const range = { tMin: 400, tMax: 600 };
  const from = (answer: Float64Array | null, held: (Float64Array | null)[], asked = range) =>
    dataForZoom(range, answer && { range: asked, data: answer }, held, (t) => t);

  it("draws the answer for the range, whatever else is held", () => {
    const answer = samples(390, 550, 80);
    expect(from(answer, [samples(0, 1000, 10)])).toBe(answer);
  });

  it("draws the fullest of what is held until the range is answered", () => {
    const coarse = samples(0, 1000, 100);
    const fine = samples(400, 600, 10);
    expect(from(null, [coarse, fine])).toBe(fine);
    expect(from(samples(300, 700, 150), [coarse, fine], { tMin: 300, tMax: 700 })).toBe(fine);
  });

  it("draws the closest samples around a range that holds none", () => {
    const around = Float64Array.of(390, 610);
    expect(from(around, [Float64Array.of(0, 1000)])).toBe(around);
  });

  it("draws what is held if the answer has no sample of the range but that does", () => {
    const loaded = samples(400, 600, 10);
    expect(from(Float64Array.of(390, 610), [loaded])).toBe(loaded);
    expect(from(new Float64Array(), [loaded])).toBe(loaded);
  });
});

describe("hasWholeRange", () => {
  const isWhole = (answer: Float64Array | null) =>
    hasWholeRange(
      answer && { range: { tMin: 400, tMax: 600 }, data: answer },
      (t) => t.at(-1) ?? -Infinity,
    );

  it("takes an answer for whole once it has a sample past the range", () => {
    expect(isWhole(samples(390, 610, 10))).toBe(true);
    expect(isWhole(Float64Array.of(610))).toBe(true);
  });

  it("takes one that ends within the range for one that may lack rows", () => {
    expect(isWhole(samples(390, 580, 10))).toBe(false);
    // Another row at the very end of the range may follow.
    expect(isWhole(samples(390, 600, 10))).toBe(false);
    expect(isWhole(new Float64Array())).toBe(false);
    expect(isWhole(null)).toBe(false);
  });
});

describe("commonEnd", () => {
  const range = { tMin: 585, tMax: 605 };
  const endOf = (...values: number[][]) =>
    commonEnd(
      {
        t: Float64Array.of(580, 590, 600, 610),
        values: values.map((series) => Float64Array.from(series)),
        series: values.map((_, i) => ({ label: `sat${i}`, color: "#fff" })),
      },
      2,
      range,
    );

  it("is where the satellite whose rows came last ends", () => {
    expect(endOf([1, 1, 1, 1], [2, 2, NaN, NaN])).toBe(590);
    expect(endOf([1, NaN, 1, NaN], [2, 2, 2, 2])).toBe(600);
    expect(endOf([1, NaN, 1, 1], [2, 2, NaN, 2])).toBe(610);
  });

  it("is before any time while a satellite has no sample of the range", () => {
    // Those next to the range do not tell that the server has none in it.
    expect(endOf([1, 1, 1, 1], [2, NaN, NaN, 2])).toBe(-Infinity);
    expect(endOf([1, 1, 1, 1], [NaN, NaN, NaN, NaN])).toBe(-Infinity);
    expect(endOf([1, 1, 1, 1])).toBe(-Infinity);
  });
});

describe("samplesAround", () => {
  const data = { t: samples(0, 100, 10), altitude: samples(400, 500, 10) };
  const around = (tMin: number, tMax: number) => {
    const { t, altitude } = samplesAround(data, { tMin, tMax });
    expect(Array.from(altitude)).toEqual(Array.from(t, (time) => time + 400));
    return Array.from(t);
  };

  it("adds the next sample on each side of the range", () => {
    expect(around(25, 45)).toEqual([20, 30, 40, 50]);
    expect(around(30, 40)).toEqual([20, 30, 40, 50]);
    expect(around(32, 38)).toEqual([30, 40]);
  });

  it("adds none where the data ends", () => {
    expect(around(0, 5)).toEqual([0, 10]);
    expect(around(95, 100)).toEqual([90, 100]);
  });
});
