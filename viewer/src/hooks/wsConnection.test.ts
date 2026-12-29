import { describe, expect, it } from "vitest";
import { MIN_OPEN_MS, nextWsConnection, type WsConnection } from "./wsConnection.js";

const URL_A = "ws://localhost:9001/ws";
const URL_B = "ws://example.test:9001/ws";

const idle: WsConnection = { status: "idle" };
const connecting: WsConnection = { status: "connecting", url: URL_A };
const open: WsConnection = { status: "open", url: URL_A, openedAt: 100 };

describe("nextWsConnection", () => {
  it("dials the URL it is given, from any state", () => {
    for (const from of [idle, connecting, open]) {
      expect(nextWsConnection(from, { type: "connect", url: URL_B })).toEqual({
        status: "connecting",
        url: URL_B,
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
      reason: "failed",
    });
  });

  it("calls a close after the socket stayed open a lost connection", () => {
    expect(nextWsConnection(open, { type: "close", at: 100 + MIN_OPEN_MS })).toEqual({
      status: "closed",
      url: URL_A,
      reason: "lost",
    });
  });

  it("calls a close right after the socket opened a dropped connection", () => {
    expect(nextWsConnection(open, { type: "close", at: 99 + MIN_OPEN_MS })).toEqual({
      status: "closed",
      url: URL_A,
      reason: "dropped",
    });
  });

  it("calls a socket closed over a refused message rejected, not lost", () => {
    expect(nextWsConnection(open, { type: "reject" })).toEqual({
      status: "closed",
      url: URL_A,
      reason: "rejected",
    });
  });

  it("returns to idle when the viewer disconnects, from any state", () => {
    const closed: WsConnection = { status: "closed", url: URL_A, reason: "lost" };
    for (const from of [idle, connecting, open, closed]) {
      expect(nextWsConnection(from, { type: "disconnect" })).toEqual(idle);
    }
  });

  it("keeps the state on a socket event that has no socket to apply to", () => {
    const closed: WsConnection = { status: "closed", url: URL_A, reason: "rejected" };
    for (const from of [idle, closed]) {
      for (const type of ["open", "close", "reject"] as const) {
        expect(nextWsConnection(from, { type, at: 5000 })).toBe(from);
      }
    }
    // An open socket cannot open again.
    expect(nextWsConnection(open, { type: "open", at: 5000 })).toBe(open);
  });
});
