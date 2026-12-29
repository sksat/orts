import { describe, expect, it } from "vitest";
import {
  type AutoConnectInput,
  autoConnectDelay,
  REDIAL_BASE_MS,
  REDIAL_MAX_MS,
} from "./autoConnect.js";
import type { WsCloseReason, WsConnection } from "./hooks/wsConnection.js";

const URL_A = "ws://localhost:9001/ws";
const URL_B = "ws://example.test:9001/ws";

const base: AutoConnectInput = {
  connection: { status: "idle" },
  url: URL_A,
  fileInUse: false,
  manuallyDisconnected: false,
  autoConnectDisabled: false,
};

const delayFor = (connection: WsConnection) => autoConnectDelay({ ...base, connection });
const closed = (reason: WsCloseReason, redials = 0): WsConnection => ({
  status: "closed",
  url: URL_A,
  redials,
  reason,
});

describe("autoConnectDelay", () => {
  it("dials a viewer that has not tried to connect yet", () => {
    expect(autoConnectDelay(base)).toBe(0);
  });

  it("redials a lost connection at once", () => {
    expect(delayFor(closed("lost"))).toBe(0);
  });

  it("redials a server that closes every socket at growing intervals", () => {
    const delays = Array.from({ length: 8 }, (_, redials) => delayFor(closed("dropped", redials)));
    expect(delays).toEqual([1000, 2000, 4000, 8000, 16_000, 30_000, 30_000, 30_000]);
    expect(delays[0]).toBe(REDIAL_BASE_MS);
    expect(delays.at(-1)).toBe(REDIAL_MAX_MS);
  });

  it("keeps redialling a server that went away after it was connected", () => {
    expect(delayFor(closed("failed", 1))).toBe(2000);
    expect(delayFor(closed("failed", 20))).toBe(REDIAL_MAX_MS);
  });

  it("does not redial a server it never reached", () => {
    expect(delayFor(closed("failed"))).toBeNull();
  });

  it("does not redial a server whose message the viewer refused", () => {
    // The same server sends the same message again.
    expect(delayFor(closed("rejected"))).toBeNull();
    expect(delayFor(closed("rejected", 3))).toBeNull();
  });

  it("does not redial the old URL once the user edits it", () => {
    expect(autoConnectDelay({ ...base, connection: closed("dropped"), url: URL_B })).toBeNull();
    expect(autoConnectDelay({ ...base, connection: closed("lost"), url: URL_B })).toBeNull();
  });

  it("does not dial while a socket is connecting or open", () => {
    expect(delayFor({ status: "connecting", url: URL_A, redials: 0 })).toBeNull();
    expect(delayFor({ status: "open", url: URL_A, redials: 0, openedAt: 0 })).toBeNull();
  });

  it("does not dial while a file is in use, after a disconnect, or with ?noAutoConnect", () => {
    for (const connection of [base.connection, closed("dropped")]) {
      expect(autoConnectDelay({ ...base, connection, fileInUse: true })).toBeNull();
      expect(autoConnectDelay({ ...base, connection, manuallyDisconnected: true })).toBeNull();
      expect(autoConnectDelay({ ...base, connection, autoConnectDisabled: true })).toBeNull();
    }
  });
});
