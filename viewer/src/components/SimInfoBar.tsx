import type { SimInfo } from "../hooks/useWebSocket.js";
import { jd_to_utc_string } from "../wasm/arikaInit.js";
import styles from "./SimInfoBar.module.css";

interface SimInfoBarProps {
  simInfo: SimInfo;
  totalPoints: number;
  epochJd?: number;
  activePerturbations: string[];
}

/** The conditions the run was started with, and how much of it has arrived. */
export function SimInfoBar({
  simInfo,
  totalPoints,
  epochJd,
  activePerturbations,
}: SimInfoBarProps) {
  const satNames = simInfo.satellites.map((sat) => sat.name ?? sat.id).join(", ");

  return (
    <dl className={styles.info} data-testid="orbit-info-sim">
      {satNames && (
        <>
          <dt>Satellites</dt>
          <dd>{satNames}</dd>
        </>
      )}
      {epochJd != null && (
        <>
          <dt>Epoch</dt>
          <dd>{jd_to_utc_string(epochJd, 0)}</dd>
        </>
      )}
      <dt>μ</dt>
      <dd data-testid="run-info-mu">{simInfo.mu.toFixed(2)} km³/s²</dd>
      <dt>Step</dt>
      <dd data-testid="run-info-dt">{simInfo.dt.toFixed(1)} s</dd>
      <dt>Stream interval</dt>
      <dd>{simInfo.stream_interval.toFixed(1)} s</dd>
      {activePerturbations.length > 0 && (
        <>
          <dt>Perturbations</dt>
          <dd>{activePerturbations.join(", ")}</dd>
        </>
      )}
      {totalPoints > 0 && (
        <>
          <dt>Received</dt>
          <dd data-testid="orbit-info-points">{totalPoints} points</dd>
        </>
      )}
    </dl>
  );
}
