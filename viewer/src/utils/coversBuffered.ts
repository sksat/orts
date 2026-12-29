/** Share of the interval a downsampled answer may stop short of at either end. */
const EDGE_TOLERANCE = 0.01;

/**
 * Whether the times DuckDB answered with (`queried`) reach as far as those the
 * live buffer holds (`buffered`), both cut to the interval a chart shows and in
 * ascending order.
 *
 * They fall short while DuckDB still answers for the interval shown before a
 * seek, or has not ingested every row yet.
 */
export function coversBuffered(queried: ArrayLike<number>, buffered: ArrayLike<number>): boolean {
  if (buffered.length === 0) return true;
  if (queried.length === 0) return false;
  const first = buffered[0];
  const last = buffered[buffered.length - 1];
  // Downsampling keeps the first row of each bucket, so its last row before the
  // playback time can be a bucket earlier than the buffer's.
  const tolerance = (last - first) * EDGE_TOLERANCE;
  return queried[0] <= first + tolerance && queried[queried.length - 1] >= last - tolerance;
}
