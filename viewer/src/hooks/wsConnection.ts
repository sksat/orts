/**
 * The viewer's WebSocket connection, as the viewer can tell it apart.
 *
 * `idle` covers both "not dialled yet" and "the viewer disconnected": the two
 * look and behave alike to the user.
 */
export type WsConnection =
  | { status: "idle" }
  | { status: "connecting"; url: string }
  | { status: "open"; url: string }
  | { status: "closed"; url: string; reason: WsCloseReason };

/**
 * Why a socket the viewer did not close itself is closed.
 *
 * - `failed`: it closed before it opened (unreachable server, bad URL, …).
 * - `lost`: it closed after it opened.
 * - `rejected`: the viewer closed it because it could not read a message the
 *   server sent (see `DispatchOutcome`).
 */
export type WsCloseReason = "failed" | "lost" | "rejected";

/**
 * What happened to the active socket. Events from a socket that is no longer
 * the active one are the caller's to drop before they get here.
 */
export type WsConnectionEvent =
  | { type: "connect"; url: string }
  | { type: "open" }
  | { type: "close" }
  | { type: "reject" }
  | { type: "disconnect" };

export function nextWsConnection(state: WsConnection, event: WsConnectionEvent): WsConnection {
  switch (event.type) {
    case "connect":
      return { status: "connecting", url: event.url };
    case "disconnect":
      return { status: "idle" };
    case "open":
      return state.status === "connecting" ? { status: "open", url: state.url } : state;
    case "close":
      if (state.status === "connecting") {
        return { status: "closed", url: state.url, reason: "failed" };
      }
      if (state.status === "open") {
        return { status: "closed", url: state.url, reason: "lost" };
      }
      return state;
    case "reject":
      return state.status === "connecting" || state.status === "open"
        ? { status: "closed", url: state.url, reason: "rejected" }
        : state;
  }
}
