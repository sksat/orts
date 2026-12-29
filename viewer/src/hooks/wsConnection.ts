/**
 * The viewer's WebSocket connection, as the viewer can tell it apart.
 *
 * `idle` covers both "not dialled yet" and "the viewer disconnected": the two
 * look and behave alike to the user.
 *
 * `redials` counts the dials of the same URL since a connection to it last
 * stayed open: 0 for a first dial.
 */
export type WsConnection =
  | { status: "idle" }
  | { status: "connecting"; url: string; redials: number }
  | { status: "open"; url: string; redials: number; openedAt: number }
  | { status: "closed"; url: string; redials: number; reason: WsCloseReason };

/**
 * Why a socket the viewer did not close itself is closed.
 *
 * - `failed`: it closed before it opened (unreachable server, bad URL, …).
 * - `dropped`: it closed within `MIN_OPEN_MS` of opening.
 * - `lost`: it closed after it had stayed open for longer.
 * - `rejected`: the viewer closed it because it could not read a message the
 *   server sent (see `DispatchOutcome`).
 */
export type WsCloseReason = "failed" | "dropped" | "lost" | "rejected";

/**
 * How long a socket has to stay open for its close to count as a lost
 * connection [ms]. A server that closes a socket as soon as it opens may close
 * the next one the same way, so that one is not dialled at once.
 */
export const MIN_OPEN_MS = 1000;

/**
 * What happened to the active socket. Events from a socket that is no longer
 * the active one are the caller's to drop before they get here. `at` is the
 * event's time on one monotonic clock [ms].
 */
export type WsConnectionEvent =
  | { type: "connect"; url: string }
  | { type: "open"; at: number }
  | { type: "close"; at: number }
  | { type: "reject" }
  | { type: "disconnect" };

export function nextWsConnection(state: WsConnection, event: WsConnectionEvent): WsConnection {
  switch (event.type) {
    case "connect":
      return { status: "connecting", url: event.url, redials: redialsOf(state, event.url) };
    case "disconnect":
      return { status: "idle" };
    case "open":
      return state.status === "connecting"
        ? { status: "open", url: state.url, redials: state.redials, openedAt: event.at }
        : state;
    case "close":
      if (state.status === "connecting") {
        return { status: "closed", url: state.url, redials: state.redials, reason: "failed" };
      }
      if (state.status === "open") {
        return event.at - state.openedAt < MIN_OPEN_MS
          ? { status: "closed", url: state.url, redials: state.redials, reason: "dropped" }
          : { status: "closed", url: state.url, redials: 0, reason: "lost" };
      }
      return state;
    case "reject":
      return state.status === "connecting" || state.status === "open"
        ? { status: "closed", url: state.url, redials: state.redials, reason: "rejected" }
        : state;
  }
}

/**
 * Whether the server was reached before this close, so that dialling it again is
 * a reconnection rather than another first try.
 */
export function wasConnected(closed: Extract<WsConnection, { status: "closed" }>): boolean {
  return closed.reason === "lost" || closed.reason === "dropped" || closed.redials > 0;
}

function redialsOf(state: WsConnection, url: string): number {
  if (state.status === "idle" || state.url !== url) return 0;
  // Connect pressed during a redial replaces it, and is still a redial.
  if (state.status === "connecting") return state.redials > 0 ? state.redials + 1 : 0;
  return state.status === "closed" && wasConnected(state) ? state.redials + 1 : 0;
}
