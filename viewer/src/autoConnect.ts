import type { WsConnection } from "./hooks/wsConnection.js";

export interface AutoConnectInput {
  connection: WsConnection;
  /** A loaded file is the active source. */
  fileSourceActive: boolean;
  /** The user pressed Disconnect. */
  manuallyDisconnected: boolean;
  /** The page was opened with `?noAutoConnect`. */
  autoConnectDisabled: boolean;
}

/**
 * Whether the viewer should dial the WebSocket server on its own.
 *
 * It dials once on startup and once more after an open connection is lost.
 * It does not redial a server whose message it refused, or one that closed the
 * socket right after it opened: the same server would do the same to every
 * redial.
 */
// TODO: redial a lost or failed connection with a backoff and keep the
// received data across it; today one redial is all a lost connection gets.
export function shouldAutoConnect({
  connection,
  fileSourceActive,
  manuallyDisconnected,
  autoConnectDisabled,
}: AutoConnectInput): boolean {
  if (fileSourceActive || manuallyDisconnected || autoConnectDisabled) return false;
  return (
    connection.status === "idle" || (connection.status === "closed" && connection.reason === "lost")
  );
}
