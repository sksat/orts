import {
  FORCE_COLORS,
  FORCE_LABELS,
  formatForce,
  type LargestForces,
  magnitude,
  type SurfaceForce,
} from "../surfaceForces.js";
import styles from "./ForceReadout.module.css";
import { labelColorCss } from "./labelTexture.js";

/**
 * How large each drawn force is, and what the length of its arrows stands for.
 *
 * The bar is the arrow for the whole force: full where that arrow is at full
 * length. Each force has a scale of its own, since drag and radiation pressure
 * can be orders of magnitude apart, so the scale is stated with it.
 */
export function ForceReadout({
  forces,
  fullScale,
  panelForcesMissing = false,
}: {
  forces: readonly SurfaceForce[];
  fullScale: LargestForces;
  /** The spacecraft has panels, and the source does not say the force on each. */
  panelForcesMissing?: boolean;
}) {
  return (
    <ul className={styles.readout} aria-label="Forces" data-testid="forces">
      {forces.map(({ kind, force }) => {
        const newtons = magnitude(force);
        const full = fullScale[kind];
        const fraction = full ? Math.min(1, newtons / full) : 0;
        return (
          <li key={kind} className={styles.row} data-testid={`force-readout-${kind}`}>
            <span className={styles.name} style={{ color: labelColorCss(FORCE_COLORS[kind]) }}>
              {FORCE_LABELS[kind]}
            </span>
            <span className={styles.value}>{formatForce(newtons)}</span>
            <span className={styles.scale} title="The length of a full arrow">
              <span className={styles.track} aria-hidden="true">
                <span
                  className={styles.fill}
                  style={{
                    width: `${fraction * 100}%`,
                    background: labelColorCss(FORCE_COLORS[kind]),
                  }}
                />
              </span>
              {full ? `full arrow ${formatForce(full, 1)}` : "no force yet"}
            </span>
          </li>
        );
      })}
      {panelForcesMissing && (
        <li
          className={styles.note}
          data-testid="panel-forces-missing"
          title="Set record_panel_forces = true in the config of orts run to record it"
        >
          Force on each panel not recorded
        </li>
      )}
    </ul>
  );
}
