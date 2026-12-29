import type { Pacing } from "../protocol/generated/Pacing.js";

/**
 * The PlaybackBar mode indicator's text. Live follows the server, so it names
 * the server's pace; the replay speed only applies once the view leaves Live.
 * While no server is connected there is nothing to follow (`isOffline`).
 */
export function playbackModeLabel(
  isRealtimeMode: boolean,
  isLive: boolean | undefined,
  isPlaying: boolean,
  serverPacing: Pacing | undefined,
  isOffline = false,
): string {
  if (!isRealtimeMode) return "Replay";
  if (isLive && isOffline) return "Offline";
  if (isLive) return serverPacing === undefined ? "Live" : `Live · ${serverPacing}`;
  return isPlaying ? "Playing" : "Paused";
}
