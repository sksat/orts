import { quantizeChartTime } from "@sksat/uneri";

/** The playback state that decides where a chart's data ends. */
export interface ChartPlayback {
  isLive: boolean;
  isPlaying: boolean;
  currentTime: number;
}

/**
 * The time a chart's data is cut at, or undefined to follow the newest sample.
 *
 * While playing, the time is rounded to 0.5 s so the chart is not rebuilt every
 * frame. At rest it is exact: rounding down would cut the samples just before
 * it, such as the last one of a loaded file, which rests at its own end.
 */
export function chartCursorTime(playback: ChartPlayback): number | undefined {
  if (playback.isLive) return undefined;
  return playback.isPlaying ? quantizeChartTime(playback.currentTime) : playback.currentTime;
}
