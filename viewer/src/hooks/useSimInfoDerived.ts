import { useMemo } from "react";
import type { CentralBodyChoice } from "../bodies.js";
import { type DerivedSimInfo, deriveSimInfo } from "../simInfoDerived.js";
import type { SimInfo } from "./useWebSocket.js";

/**
 * Memoised {@link deriveSimInfo}. Recomputes only when `simInfo` or `idleBody`
 * changes identity, so the returned `satelliteNames` map stays referentially
 * stable for the scene between renders.
 */
export function useSimInfoDerived(
  simInfo: SimInfo | null,
  idleBody: CentralBodyChoice,
): DerivedSimInfo {
  return useMemo(() => deriveSimInfo(simInfo, idleBody), [simInfo, idleBody]);
}
