import { describe, expect, it } from "vitest";
import { type AutoConnectInput, shouldAutoConnect } from "./autoConnect.js";
import type { WsConnection } from "./hooks/wsConnection.js";

const URL_A = "ws://localhost:9001/ws";

const base: AutoConnectInput = {
  connection: { status: "idle" },
  fileSourceActive: false,
  manuallyDisconnected: false,
  autoConnectDisabled: false,
};

const withConnection = (connection: WsConnection): AutoConnectInput => ({ ...base, connection });

describe("shouldAutoConnect", () => {
  it("dials a viewer that has not tried to connect yet", () => {
    expect(shouldAutoConnect(base)).toBe(true);
  });

  it("redials a connection that was lost after it opened", () => {
    expect(
      shouldAutoConnect(withConnection({ status: "closed", url: URL_A, reason: "lost" })),
    ).toBe(true);
  });

  it("does not redial a server whose message the viewer refused", () => {
    // The same server sends the same message again, so a redial is refused
    // the same way: auto-connect would loop.
    expect(
      shouldAutoConnect(withConnection({ status: "closed", url: URL_A, reason: "rejected" })),
    ).toBe(false);
  });

  it("does not redial a server that closed the socket right after it opened", () => {
    expect(
      shouldAutoConnect(withConnection({ status: "closed", url: URL_A, reason: "dropped" })),
    ).toBe(false);
  });

  it("does not redial a connection that never opened", () => {
    expect(
      shouldAutoConnect(withConnection({ status: "closed", url: URL_A, reason: "failed" })),
    ).toBe(false);
  });

  it("does not dial while a socket is connecting or open", () => {
    expect(shouldAutoConnect(withConnection({ status: "connecting", url: URL_A }))).toBe(false);
    expect(shouldAutoConnect(withConnection({ status: "open", url: URL_A, openedAt: 0 }))).toBe(
      false,
    );
  });

  it("does not dial while a file is the source, after a disconnect, or with ?noAutoConnect", () => {
    expect(shouldAutoConnect({ ...base, fileSourceActive: true })).toBe(false);
    expect(shouldAutoConnect({ ...base, manuallyDisconnected: true })).toBe(false);
    expect(shouldAutoConnect({ ...base, autoConnectDisabled: true })).toBe(false);
  });
});
