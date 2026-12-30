import { describe, expect, it } from "vitest";
import type { OrbitPoint } from "../orbit.js";
import { TrailBuffer } from "../utils/TrailBuffer.js";
import {
  bufferRevision,
  computeLiveSyncTime,
  computePlaybackTimeline,
  computeTrailDrawStarts,
  newestTime,
  oldestTime,
  playStartTime,
  shouldSyncFrame,
  stepPlayback,
  timeAtFraction,
} from "./useRealtimePlayback.js";

function makePoint(t: number, entityPath?: string): OrbitPoint {
  return {
    t,
    entityPath,
    x: 6778 + t,
    y: t * 0.1,
    z: 0,
    vx: 0,
    vy: 7.669,
    vz: 0,
    a: 6778,
    e: 0,
    inc: 0.9,
    raan: 0,
    omega: 0,
    nu: 0,
  };
}

describe("computeLiveSyncTime", () => {
  it("returns min of all satellites when none terminated", () => {
    const buffers = new Map<string, TrailBuffer>();
    const bufA = new TrailBuffer(1000);
    const bufB = new TrailBuffer(1000);

    for (let t = 0; t <= 100; t += 10) bufA.push(makePoint(t, "sat-a"));
    for (let t = 0; t <= 200; t += 10) bufB.push(makePoint(t, "sat-b"));

    buffers.set("sat-a", bufA);
    buffers.set("sat-b", bufB);

    const syncTime = computeLiveSyncTime(buffers, new Set());
    expect(syncTime).toBe(100);
  });

  it("excludes terminated satellite from sync time", () => {
    const buffers = new Map<string, TrailBuffer>();
    const bufA = new TrailBuffer(1000);
    const bufB = new TrailBuffer(1000);

    // sat-a stopped at t=100, sat-b continued to t=200
    for (let t = 0; t <= 100; t += 10) bufA.push(makePoint(t, "sat-a"));
    for (let t = 0; t <= 200; t += 10) bufB.push(makePoint(t, "sat-b"));

    buffers.set("sat-a", bufA);
    buffers.set("sat-b", bufB);

    const terminated = new Set(["sat-a"]);
    const syncTime = computeLiveSyncTime(buffers, terminated);
    expect(syncTime).toBe(200);
  });

  const recorded = (spans: Record<string, number>) =>
    new Map(
      Object.entries(spans).map(([id, end]) => {
        const buf = new TrailBuffer(1000);
        for (let t = 0; t <= end; t += 10) buf.push(makePoint(t, id));
        return [id, buf];
      }),
    );

  it("is not held back by a body or a trajectory recorded for less time", () => {
    const buffers = recorded({
      "/world/celestial_body/moon": 0,
      "/world/ref/a": 50,
      "/world/sat/a": 100,
    });

    expect(computeLiveSyncTime(buffers, new Set())).toBe(100);
  });

  it("follows the bodies of a recording that has no satellite", () => {
    const buffers = recorded({ "/world/celestial_body/moon": 80, "/world/ref/a": 50 });

    expect(computeLiveSyncTime(buffers, new Set())).toBe(50);
  });

  it("returns Infinity when all satellites are terminated", () => {
    const buffers = new Map<string, TrailBuffer>();
    const bufA = new TrailBuffer(1000);
    bufA.push(makePoint(100, "sat-a"));
    buffers.set("sat-a", bufA);

    const terminated = new Set(["sat-a"]);
    const syncTime = computeLiveSyncTime(buffers, terminated);
    expect(syncTime).toBe(Infinity);
  });

  it("returns Infinity for empty buffers", () => {
    const buffers = new Map<string, TrailBuffer>();
    const syncTime = computeLiveSyncTime(buffers, new Set());
    expect(syncTime).toBe(Infinity);
  });

  it("skips buffers with no data", () => {
    const buffers = new Map<string, TrailBuffer>();
    const bufA = new TrailBuffer(1000);
    const bufB = new TrailBuffer(1000);

    bufA.push(makePoint(50, "sat-a"));
    // bufB is empty

    buffers.set("sat-a", bufA);
    buffers.set("sat-b", bufB);

    const syncTime = computeLiveSyncTime(buffers, new Set());
    expect(syncTime).toBe(50);
  });
});

describe("computeTrailDrawStarts", () => {
  it("returns all zeros when timeRange is null", () => {
    const buffers = new Map<string, TrailBuffer>();
    const buf = new TrailBuffer(1000);
    for (let t = 0; t <= 100; t += 10) buf.push(makePoint(t));
    buffers.set("sat-a", buf);

    const starts = computeTrailDrawStarts(buffers, 100, null);
    expect(starts.get("sat-a")).toBe(0);
  });

  it("returns 0 when timeRange covers entire buffer", () => {
    const buffers = new Map<string, TrailBuffer>();
    const buf = new TrailBuffer(1000);
    for (let t = 0; t <= 100; t += 10) buf.push(makePoint(t));
    buffers.set("sat-a", buf);

    // timeRange=200 > total duration 100
    const starts = computeTrailDrawStarts(buffers, 100, 200);
    expect(starts.get("sat-a")).toBe(0);
  });

  it("clips start for timeRange shorter than buffer duration", () => {
    const buffers = new Map<string, TrailBuffer>();
    const buf = new TrailBuffer(1000);
    // Points at t=0,10,20,...,100
    for (let t = 0; t <= 100; t += 10) buf.push(makePoint(t));
    buffers.set("sat-a", buf);

    // currentTime=100, timeRange=30 → startT=70 → indexBefore(70)=7
    const starts = computeTrailDrawStarts(buffers, 100, 30);
    expect(starts.get("sat-a")).toBe(7); // point at t=70
  });

  it("clips start when paused in the middle", () => {
    const buffers = new Map<string, TrailBuffer>();
    const buf = new TrailBuffer(1000);
    for (let t = 0; t <= 100; t += 10) buf.push(makePoint(t));
    buffers.set("sat-a", buf);

    // Paused at currentTime=50, timeRange=20 → startT=30 → indexBefore(30)=3
    const starts = computeTrailDrawStarts(buffers, 50, 20);
    expect(starts.get("sat-a")).toBe(3); // point at t=30
  });

  it("handles multiple satellites independently", () => {
    const buffers = new Map<string, TrailBuffer>();
    const bufA = new TrailBuffer(1000);
    const bufB = new TrailBuffer(1000);

    // sat-a: t=0,10,...,100
    for (let t = 0; t <= 100; t += 10) bufA.push(makePoint(t, "sat-a"));
    // sat-b: t=50,60,...,100
    for (let t = 50; t <= 100; t += 10) bufB.push(makePoint(t, "sat-b"));

    buffers.set("sat-a", bufA);
    buffers.set("sat-b", bufB);

    // currentTime=100, timeRange=30 → startT=70
    const starts = computeTrailDrawStarts(buffers, 100, 30);
    // sat-a: indexBefore(70)=7 (t=70)
    expect(starts.get("sat-a")).toBe(7);
    // sat-b: has [50,60,70,80,90,100], indexBefore(70)=2 (t=70)
    expect(starts.get("sat-b")).toBe(2);
  });

  it("returns 0 for empty buffers", () => {
    const buffers = new Map<string, TrailBuffer>();
    const buf = new TrailBuffer(1000);
    buffers.set("sat-a", buf);

    const starts = computeTrailDrawStarts(buffers, 100, 30);
    expect(starts.get("sat-a")).toBe(0);
  });

  it("returns 0 when startT is before all points", () => {
    const buffers = new Map<string, TrailBuffer>();
    const buf = new TrailBuffer(1000);
    for (let t = 50; t <= 100; t += 10) buf.push(makePoint(t));
    buffers.set("sat-a", buf);

    // currentTime=60, timeRange=30 → startT=30, which is before t=50
    const starts = computeTrailDrawStarts(buffers, 60, 30);
    expect(starts.get("sat-a")).toBe(0);
  });
});

describe("computePlaybackTimeline", () => {
  it("spans the whole received history while Live", () => {
    // Live has no frozen end: the slider follows the newest state.
    const tl = computePlaybackTimeline(0, 200, 200, null);
    expect(tl).toEqual({ start: 0, end: 200, fraction: 1 });
  });

  it("keeps a paused thumb where it is while newer states arrive", () => {
    // Paused at t = 100 out of [0, 100]. The server runs on to t = 200; the
    // slider used to measure against that growing end, so the thumb slid
    // back to the middle without anyone touching it.
    const frozenEnd = 100;
    for (const tMax of [100, 150, 200]) {
      const tl = computePlaybackTimeline(0, tMax, 100, frozenEnd);
      expect(tl.end).toBe(100);
      expect(tl.fraction).toBe(1);
    }
  });

  it("never moves a playing thumb backwards while the server outruns it", () => {
    // dt = 0.1 s runs about 9 sim s per wall s; replay at 1x advances the
    // view 1 sim s per wall s. Measured against the growing end, the thumb
    // fell back on every step even though Play moves time forward.
    let currentTime = 50;
    let tMax = 100;
    let frozenEnd = 100;
    let previous = computePlaybackTimeline(0, tMax, currentTime, frozenEnd).fraction;
    for (let step = 0; step < 100; step++) {
      currentTime += 1;
      tMax += 9;
      frozenEnd = Math.max(frozenEnd, currentTime);
      const { fraction } = computePlaybackTimeline(0, tMax, currentTime, frozenEnd);
      expect(fraction).toBeGreaterThanOrEqual(previous);
      previous = fraction;
    }
  });

  it("stretches a frozen end that playback has passed, up to the newest state", () => {
    expect(computePlaybackTimeline(0, 300, 250, 200).end).toBe(250);
    // A frozen end beyond what the buffers still hold (rebuilt from a range
    // response) is clamped to what is there.
    expect(computePlaybackTimeline(0, 150, 120, 200).end).toBe(150);
  });

  it("lets go of a frozen end the trail buffer has dropped", () => {
    // Paused at t = 100 while the buffer keeps filling: once it drops its old
    // points, the oldest one kept (2500) is past the frozen end. Kept as it
    // was, the span ran backwards (start 2500, end 100), and dragging the
    // thumb right moved the view back into points no longer there.
    const tl = computePlaybackTimeline(2500, 10000, 100, 100);
    expect(tl.end).toBeGreaterThanOrEqual(tl.start);
    expect(tl).toEqual({ start: 2500, end: 10000, fraction: 0 });
  });

  it("puts the thumb at the end of an empty span", () => {
    expect(computePlaybackTimeline(10, 10, 10, null).fraction).toBe(1);
  });
});

describe("stepPlayback", () => {
  it("advances a playing view by the elapsed time times the speed", () => {
    const next = stepPlayback(
      { mode: "playing", currentTime: 100, frozenEnd: 500 },
      2,
      5,
      1000,
      true,
    );
    expect(next).toEqual({ mode: "playing", currentTime: 110, frozenEnd: 500 });
  });

  it("ratchets the frozen end that playback passes", () => {
    const next = stepPlayback(
      { mode: "playing", currentTime: 495, frozenEnd: 500 },
      1,
      10,
      1000,
      true,
    );
    expect(next).toEqual({ mode: "playing", currentTime: 505, frozenEnd: 505 });
  });

  it("goes live when playback reaches the newest point of a stream", () => {
    const next = stepPlayback(
      { mode: "playing", currentTime: 995, frozenEnd: 1000 },
      1,
      10,
      1000,
      true,
    );
    expect(next).toEqual({ mode: "live", currentTime: 1000, frozenEnd: null });
  });

  // A loaded file has nothing newer to follow: playback stops at its end,
  // with the span frozen there.
  it("pauses at the end of a recording it cannot follow live", () => {
    const next = stepPlayback(
      { mode: "playing", currentTime: 995, frozenEnd: 1000 },
      1,
      10,
      1000,
      false,
    );
    expect(next).toEqual({ mode: "paused", currentTime: 1000, frozenEnd: 1000 });
  });

  it("leaves a paused or live view where it is", () => {
    const paused = { mode: "paused", currentTime: 100, frozenEnd: 500 } as const;
    const live = { mode: "live", currentTime: 100, frozenEnd: null } as const;
    expect(stepPlayback(paused, 1, 10, 1000, false)).toEqual(paused);
    expect(stepPlayback(live, 1, 10, 1000, true)).toEqual(live);
  });
});

describe("timeAtFraction", () => {
  it("is the time that far along the span", () => {
    expect(timeAtFraction(100, 300, 0)).toBe(100);
    expect(timeAtFraction(100, 300, 0.25)).toBe(150);
  });

  // -20 + (0.2 - -20) rounds to 0.1999…, from where Play would not start over.
  it("is the end itself at the slider's right end", () => {
    const end = timeAtFraction(-20, 0.2, 1);
    expect(end).toBe(0.2);
    expect(playStartTime(end, -20, 0.2, false)).toBe(-20);
  });
});

describe("playStartTime", () => {
  // A loaded file rests at its end, so this is what Play meets right after a
  // load: from the end, the next frame would pause it again.
  it("starts a recording over from its end", () => {
    expect(playStartTime(500, -20, 500, false)).toBe(-20);
  });

  it("plays on from where a recording is paused", () => {
    expect(playStartTime(499, -20, 500, false)).toBe(499);
  });

  it("plays a stream on from its newest point", () => {
    expect(playStartTime(500, -20, 500, true)).toBe(500);
  });
});

describe("oldestTime", () => {
  it("is the earliest first point across the buffers that hold any", () => {
    const early = new TrailBuffer(10);
    early.push(makePoint(-20));
    early.push(makePoint(30));
    const late = new TrailBuffer(10);
    late.push(makePoint(10));
    const buffers = new Map([
      ["late", late],
      ["early", early],
      ["empty", new TrailBuffer(10)],
    ]);
    expect(oldestTime(buffers)).toBe(-20);
    expect(oldestTime(new Map())).toBe(0);
  });
});

describe("shouldSyncFrame", () => {
  const at = (totalLength: number, totalGeneration = 0) => ({ totalLength, totalGeneration });

  // A loaded file rests paused, so a paused view that recomputed its snapshot
  // on every frame re-rendered the app at the display's refresh rate.
  it("leaves a paused view alone while the buffers do not change", () => {
    expect(shouldSyncFrame("paused", "paused", at(100), at(100))).toBe(false);
  });

  it("resyncs a paused or live view when points arrive", () => {
    expect(shouldSyncFrame("paused", "paused", at(101), at(100))).toBe(true);
    expect(shouldSyncFrame("live", "live", at(101), at(100))).toBe(true);
  });

  // A range response clears a trail and refills it, possibly to the same
  // length: the clear bumps the generation.
  it("resyncs when a buffer is replaced by one of the same length", () => {
    expect(shouldSyncFrame("paused", "paused", at(100, 1), at(100, 0))).toBe(true);
  });

  it("resyncs when there was no sync yet", () => {
    expect(shouldSyncFrame("paused", "paused", at(100), null)).toBe(true);
  });

  it("leaves a live view alone while no points arrive", () => {
    expect(shouldSyncFrame("live", "live", at(100), at(100))).toBe(false);
  });

  it("resyncs a playing view on every frame, since its time moves", () => {
    expect(shouldSyncFrame("playing", "playing", at(100), at(100))).toBe(true);
  });

  // The frame on which playback reaches the end changes the mode with no new
  // point: a file pauses there and a stream goes live, and the bar has to say so.
  it("resyncs on the frame that changes the mode", () => {
    expect(shouldSyncFrame("playing", "paused", at(100), at(100))).toBe(true);
    expect(shouldSyncFrame("playing", "live", at(100), at(100))).toBe(true);
  });

  it("has nothing to sync while the buffers are empty", () => {
    expect(shouldSyncFrame("playing", "playing", at(0), null)).toBe(false);
  });
});

describe("bufferRevision", () => {
  it("counts a clear and refill to the same length as a new revision", () => {
    const buf = new TrailBuffer(1000);
    buf.pushMany([makePoint(0), makePoint(10)]);
    const before = bufferRevision(new Map([["a", buf]]));
    buf.clear();
    buf.pushMany([makePoint(0), makePoint(5)]);
    const after = bufferRevision(new Map([["a", buf]]));
    expect(after.totalLength).toBe(before.totalLength);
    expect(after.totalGeneration).not.toBe(before.totalGeneration);
  });
});

describe("newestTime", () => {
  it("is the newest point any buffer holds", () => {
    const a = new TrailBuffer(1000);
    const b = new TrailBuffer(1000);
    a.push(makePoint(10));
    b.push(makePoint(30));
    expect(
      newestTime(
        new Map([
          ["a", a],
          ["b", b],
        ]),
      ),
    ).toBe(30);
  });

  // A recording whose times are all negative ends below zero; pausing at 0
  // would put the view past its end.
  it("ends a recording of negative times where it ends", () => {
    const buf = new TrailBuffer(1000);
    buf.push(makePoint(-20));
    buf.push(makePoint(-10));
    expect(newestTime(new Map([["a", buf]]))).toBe(-10);
  });

  it("is 0 while no buffer holds a point", () => {
    expect(newestTime(new Map([["a", new TrailBuffer(1000)]]))).toBe(0);
  });
});
