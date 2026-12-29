/** Share of an interval by which DuckDB may fall short and still be drawn. */
const TOLERANCE = 0.01;

function span(t: ArrayLike<number>): number {
  return t.length === 0 ? 0 : t[t.length - 1] - t[0];
}

/**
 * Whether the live buffer holds a longer stretch of the interval a chart shows
 * than DuckDB has answered with. Both are times in ascending order, cut to that
 * interval.
 *
 * It does while DuckDB still answers for the interval shown before a seek, or
 * has not ingested every row yet. It does not once the buffer has dropped the
 * older points of a long run, whose DuckDB answer is the longer one.
 *
 * It stays true early in a long file charted as a whole, where a bucket is a
 * large share of the interval up to the playback time: the buffer then holds
 * every row up to that time, and DuckDB a few of them.
 */
export function bufferSpansMore(buffered: ArrayLike<number>, queried: ArrayLike<number>): boolean {
  // Downsampling keeps the first row of each bucket, so the last row DuckDB has
  // before the playback time can be a bucket earlier than the buffer's.
  return span(buffered) * (1 - TOLERANCE) > span(queried);
}
