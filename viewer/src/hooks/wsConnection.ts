/**
 * The viewer's WebSocket connection, as the viewer can tell it apart.
 *
 * `idle` covers both "not dialled yet" and "the viewer disconnected": the two
 * look and behave alike to the user.
 */
export type WsConnection =
  | { status: "idle" }
  | { status: "connecting"; url: string }
  | { status: "open"; url: string; openedAt: number }
  | { status: "closed"; url: string; reason: WsCloseReason };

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
 * connection [ms]. A server that closes a socket as soon as it opens would
 * close the next one the same way.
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
      return { status: "connecting", url: event.url };
    case "disconnect":
      return { status: "idle" };
    case "open":
      return state.status === "connecting"
        ? { status: "open", url: state.url, openedAt: event.at }
        : state;
    case "close":
      if (state.status === "connecting") {
        return { status: "closed", url: state.url, reason: "failed" };
      }
      if (state.status === "open") {
        const reason = event.at - state.openedAt < MIN_OPEN_MS ? "dropped" : "lost";
        return { status: "closed", url: state.url, reason };
      }
      return state;
    case "reject":
      return state.status === "connecting" || state.status === "open"
        ? { status: "closed", url: state.url, reason: "rejected" }
        : state;
  }
}
