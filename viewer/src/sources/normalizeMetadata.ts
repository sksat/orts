/**
 * Convert CSV metadata into a SimInfo-compatible object.
 *
 * CSV files don't carry the full SimInfo structure that a WebSocket server
 * provides, so we fill in sensible defaults for missing fields.
 */

import { isSatellite } from "../entityKind.js";
import type { CSVMetadata } from "../orbit.js";
import type { RrdMetadata } from "../wasm/rrdWasmInit.js";
import type { CentralBody } from "./centralBody.js";
import { recordedPanels } from "./recordedForces.js";
import type { SatelliteInfo, SimInfo } from "./types.js";

/** A satellite a file names; the orbit figures are the server's to compute. */
function fileSatellite(id: string, name: string, altitude = 0, period = 0): SatelliteInfo {
  // A recording has no acceleration columns, so it reports no perturbation
  // models: the torques it does carry are reported through `torqueModels`.
  return { id, name, altitude, period, perturbations: [], shape: null };
}

/** What to call a satellite: its path below `/world/sat/`, or the id as it is. */
function satelliteDisplayName(id: string): string {
  return id.replace(/^\/world\/sat\//, "");
}

/**
 * Build a SimInfo from CSV metadata.
 *
 * @param metadata - Parsed CSV comment headers
 * @param fileName - Original file name (used as satellite display name)
 * @param dt - Estimated time step between data points [s]
 */
export function csvMetadataToSimInfo(
  metadata: CSVMetadata,
  fileName: string,
  dt: number,
  centralBody: CentralBody,
  /** Models whose torque the file carries, per satellite id. A CSV has no
   * acceleration columns, so these are reported here rather than as
   * `perturbations`, which would turn on acceleration charts with no values. */
  torqueModels?: Record<string, string[]>,
  /** Every entity the rows name. The satellites are picked out of them; the
   * bodies and bare trajectories are drawn from their rows alone. */
  entityPaths: readonly string[] = [],
): SimInfo {
  // Rows of an older file name no entity path: its satellites are the ones the
  // `# satellites` header lists, or the single unnamed one.
  const ids = entityPaths.length > 0 ? entityPaths : (metadata.satellites ?? []);
  const panels = recordedPanels(metadata.panels);
  const satellites =
    ids.length > 0
      ? ids.filter(isSatellite).map((id) => ({
          ...fileSatellite(id, satelliteDisplayName(id)),
          panels: panels.get(id),
        }))
      : [fileSatellite("default", metadata.satelliteName ?? fileName)];

  return {
    mu: centralBody.mu,
    dt,
    output_interval: dt,
    stream_interval: dt,
    central_body: centralBody.bodyId,
    central_body_radius: centralBody.bodyRadius,
    epoch_jd: metadata.epochJd,
    satellites,
    torqueModels,
  };
}

/**
 * Build a SimInfo from RRD metadata.
 *
 * @param metadata - Decoded RRD metadata from WASM
 * @param fileName - Original file name
 * @param dt - Estimated time step between data points [s]
 * @param entityPaths - Distinct entity paths found in the RRD data
 */
export function rrdMetadataToSimInfo(
  metadata: RrdMetadata,
  fileName: string,
  dt: number,
  entityPaths: string[],
  centralBody: CentralBody,
  /** Models whose torque was decoded, per entity — see `torqueModelsOf`. */
  torqueModels?: ReadonlyMap<string, ReadonlySet<string>>,
): SimInfo {
  const panels = recordedPanels(metadata.panels);
  const satellites =
    entityPaths.length > 0
      ? entityPaths.filter(isSatellite).map((path) => ({
          ...fileSatellite(
            path,
            satelliteDisplayName(path),
            metadata.altitude ?? 0,
            metadata.period ?? 0,
          ),
          panels: panels.get(path),
        }))
      : [fileSatellite("default", fileName)];

  return {
    mu: centralBody.mu,
    dt,
    output_interval: dt,
    stream_interval: dt,
    central_body: centralBody.bodyId,
    central_body_radius: centralBody.bodyRadius,
    epoch_jd: metadata.epoch_jd ?? null,
    satellites,
    torqueModels: torqueModels
      ? Object.fromEntries([...torqueModels].map(([id, models]) => [id, [...models]]))
      : undefined,
  };
}
