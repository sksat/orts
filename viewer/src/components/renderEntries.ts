import { celestialBodyId, isSatellite } from "../entityKind.js";
import type { OrbitPoint } from "../orbit.js";
import type { TrailBufferLike } from "../utils/TrailBuffer.js";

/** A satellite to render: its trail buffer (if any) and current position (if any). */
export interface RenderEntry {
  satId: string;
  buf: TrailBufferLike | undefined;
  pos: OrbitPoint | null | undefined;
}

/**
 * The satellites to render: the union of those with a non-empty trail and those
 * with a current position.
 *
 * Markers are driven by position and trails by the buffer, so a satellite given
 * only a position (no trail history) still shows a marker — the streaming app
 * always has both, but an embedder may just want to drop a point somewhere.
 *
 * Order: trail-having satellites first (in insertion order), then position-only
 * ones. This is stable while each satellite's trail-status is stable; a satellite
 * that gains or loses a trail moves between the two groups, which can shift the
 * default colour {@link paletteIndices} gives later satellites. Colours are cosmetic
 * and such transitions are rare — pass an explicit `color` if you need guaranteed
 * stability.
 */
export function buildRenderEntries(
  trailBuffers: Map<string, TrailBufferLike> | undefined,
  satellitePositions: Map<string, OrbitPoint | null> | undefined,
): RenderEntry[] {
  const ids: string[] = [];
  const seen = new Set<string>();

  if (trailBuffers) {
    for (const [id, buf] of trailBuffers) {
      if (buf.length > 0 && !seen.has(id)) {
        seen.add(id);
        ids.push(id);
      }
    }
  }
  if (satellitePositions) {
    for (const [id, pos] of satellitePositions) {
      if (pos && !seen.has(id)) {
        seen.add(id);
        ids.push(id);
      }
    }
  }

  return ids.map((satId) => ({
    satId,
    buf: trailBuffers?.get(satId),
    pos: satellitePositions?.get(satId),
  }));
}

/**
 * Where each entity's default colour sits in the palette.
 *
 * The satellites are counted first and among themselves, as the charts count
 * them, so a satellite has one colour in the scene and in the charts whatever is
 * recorded beside it. The other entities take the places after.
 */
export function paletteIndices(entries: readonly RenderEntry[]): Map<string, number> {
  const ids = entries.map(({ satId }) => satId);
  const ordered = [...ids.filter(isSatellite), ...ids.filter((id) => !isSatellite(id))];
  return new Map(ordered.map((id, index) => [id, index]));
}

/**
 * The entity to draw each celestial body from, by body id.
 *
 * A body recorded in pieces — `/world/celestial_body/moon/outbound`, then
 * `/return` — has a position from every piece at any time, clamped to the ends of
 * the ones that do not cover it, and drawing them all would show several Moons.
 * The piece whose sample is nearest `time` is the one that covers it. A centred
 * piece is already drawn at the origin, so its body is drawn from that.
 */
export function bodySources(
  entries: readonly RenderEntry[],
  time: number,
  centredId: string | null,
): Map<string, string> {
  const sources = new Map<string, { satId: string; distance: number }>();
  for (const { satId, pos } of entries) {
    const bodyId = celestialBodyId(satId);
    if (bodyId == null || !pos) continue;
    const offset = Math.abs(pos.t - time);
    // A sample with no time of its own covers nothing in particular.
    const distance = satId === centredId ? -1 : Number.isNaN(offset) ? Infinity : offset;
    const best = sources.get(bodyId);
    if (!best || distance < best.distance) sources.set(bodyId, { satId, distance });
  }
  return new Map([...sources].map(([bodyId, { satId }]) => [bodyId, satId]));
}
