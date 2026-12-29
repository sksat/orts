import { describe, expect, it } from "vitest";
import {
  MIN_OPEN_MS,
  nextWsConnection,
  type WsConnection,
  type WsConnectionEvent,
} from "./wsConnection.js";

const URL_A = "ws://localhost:9001/ws";
const URL_B = "ws://example.test:9001/ws";

const idle: WsConnection = { status: "idle" };
const connecting: WsConnection = { status: "connecting", url: URL_A, redials: 0 };
const open: WsConnection = { status: "open", url: URL_A, redials: 0, openedAt: 100 };

describe("nextWsConnection", () => {
  it("dials the URL it is given, from any state", () => {
    for (const from of [idle, connecting, open]) {
      expect(nextWsConnection(from, { type: "connect", url: URL_B })).toEqual({
        status: "connecting",
        url: URL_B,
        redials: 0,
      });
    }
  });

  it("opens the socket it is dialling, keeping the URL it dialled", () => {
    expect(nextWsConnection(connecting, { type: "open", at: 100 })).toEqual(open);
  });

  it("calls a close before the socket opened a failure", () => {
    expect(nextWsConnection(connecting, { type: "close", at: 100 })).toEqual({
      status: "closed",
      url: URL_A,
      redials: 0,
      reason: "failed",
    });
  });

  it("calls a close after the socket stayed open a lost connection", () => {
    expect(nextWsConnection(open, { type: "close", at: 100 + MIN_OPEN_MS })).toEqual({
      status: "closed",
      url: URL_A,
      redials: 0,
      reason: "lost",
    });
  });

  it("calls a close right after the socket opened a dropped connection", () => {
    expect(nextWsConnection(open, { type: "close", at: 99 + MIN_OPEN_MS })).toEqual({
      status: "closed",
      url: URL_A,
      redials: 0,
      reason: "dropped",
    });
  });

  it("calls a socket closed over a refused message rejected, not lost", () => {
    expect(nextWsConnection(open, { type: "reject" })).toEqual({
      status: "closed",
      url: URL_A,
      redials: 0,
      reason: "rejected",
    });
  });

  it("returns to idle when the viewer disconnects, from any state", () => {
    const closed: WsConnection = { status: "closed", url: URL_A, redials: 0, reason: "lost" };
    for (const from of [idle, connecting, open, closed]) {
      expect(nextWsConnection(from, { type: "disconnect" })).toEqual(idle);
    }
  });

  it("keeps the state on a socket event that has no socket to apply to", () => {
    const closed: WsConnection = { status: "closed", url: URL_A, redials: 0, reason: "rejected" };
    for (const from of [idle, closed]) {
      for (const type of ["open", "close", "reject"] as const) {
        expect(nextWsConnection(from, { type, at: 5000 })).toBe(from);
      }
    }
    // An open socket cannot open again.
    expect(nextWsConnection(open, { type: "open", at: 5000 })).toBe(open);
  });

  describe("redials", () => {
    const run = (from: WsConnection, ...events: WsConnectionEvent[]) =>
      events.reduce(nextWsConnection, from);
    const dial: WsConnectionEvent = { type: "connect", url: URL_A };
    const failedDial: WsConnectionEvent[] = [dial, { type: "close", at: 0 }];
    const droppedDial: WsConnectionEvent[] = [
      dial,
      { type: "open", at: 0 },
      { type: "close", at: 1 },
    ];

    it("count the dials since the connection was lost, failed or dropped alike", () => {
      const lost = nextWsConnection(open, { type: "close", at: 100 + MIN_OPEN_MS });
      expect(run(lost, ...failedDial)).toMatchObject({ reason: "failed", redials: 1 });
      expect(run(lost, ...failedDial, ...droppedDial)).toMatchObject({
        reason: "dropped",
        redials: 2,
      });
    });

    it("go on when Connect replaces a redial that is under way", () => {
      const lost = nextWsConnection(open, { type: "close", at: 100 + MIN_OPEN_MS });
      expect(run(lost, dial, ...failedDial)).toMatchObject({ reason: "failed", redials: 2 });
      // A first dial replaced the same way still has reached no server.
      expect(run(idle, dial, ...failedDial)).toMatchObject({ reason: "failed", redials: 0 });
    });

    it("start over once a connection stays open", () => {
      const state = run(connecting, { type: "open", at: 0 }, { type: "close", at: 1 });
      expect(
        run(state, dial, { type: "open", at: 0 }, { type: "close", at: MIN_OPEN_MS }),
      ).toMatchObject({ reason: "lost", redials: 0 });
    });

    it("stay 0 for a server that was never reached", () => {
      expect(run(idle, ...failedDial, ...failedDial)).toMatchObject({
        reason: "failed",
        redials: 0,
      });
    });

    it("start over for another URL", () => {
      const state = run(idle, ...droppedDial, ...droppedDial);
      expect(state).toMatchObject({ redials: 1 });
      expect(run(state, { type: "connect", url: URL_B })).toMatchObject({ redials: 0 });
    });
  });
});
