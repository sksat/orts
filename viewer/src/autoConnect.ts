import { type WsConnection, wasConnected } from "./hooks/wsConnection.js";

export interface AutoConnectInput {
  connection: WsConnection;
  /** The URL to dial. While the user edits it, the old one is not redialled. */
  url: string;
  /** A file is the active source, or is being loaded: dialling would stop it. */
  fileInUse: boolean;
  /** The user pressed Disconnect. */
  manuallyDisconnected: boolean;
  /** The page was opened with `?noAutoConnect`. */
  autoConnectDisabled: boolean;
}

/** Wait before the first redial that is not immediate [ms]. It doubles each time. */
export const REDIAL_BASE_MS = 1_000;
/** Longest wait between two redials [ms]. */
export const REDIAL_MAX_MS = 30_000;

/**
 * How long until the viewer dials the WebSocket server on its own [ms], or null
 * for not at all.
 *
 * It dials once on startup. A connection that is lost is redialled at once, and
 * then, while the server stays unreachable or closes the socket right after it
 * opened, at growing intervals. It does not redial a server whose message it
 * refused, which would send the same one again, or one it never reached.
 */
// TODO: keep the received data while redialling; dialling clears it.
export function autoConnectDelay({
  connection,
  url,
  fileInUse,
  manuallyDisconnected,
  autoConnectDisabled,
}: AutoConnectInput): number | null {
  if (fileInUse || manuallyDisconnected || autoConnectDisabled) return null;
  if (connection.status === "idle") return 0;
  if (connection.status !== "closed" || connection.reason === "rejected") return null;
  if (connection.url !== url || !wasConnected(connection)) return null;
  if (connection.reason === "lost") return 0;
  return Math.min(REDIAL_BASE_MS * 2 ** connection.redials, REDIAL_MAX_MS);
}
