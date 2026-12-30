import { Fragment } from "react";
import { BUILT_IN_MODEL_LABELS, type BuiltInModelName } from "../satelliteModels.js";
import styles from "./MarkerShapeSelector.module.css";

/** What a reader can pick for one satellite. */
export type ModelOverride = BuiltInModelName | "marker";

export interface ModelSubject {
  id: string;
  name?: string | undefined;
  /** What is drawn when nothing is picked, e.g. `"ISS"` or `"marker"`. */
  automatic: string;
  /** Whether the model it should be drawn with could not be loaded. */
  failed: boolean;
}

interface ModelSelectorProps {
  satellites: readonly ModelSubject[];
  /** The picks by satellite id; an absent one follows `automatic`. */
  overrides: ReadonlyMap<string, ModelOverride>;
  onOverrideChange: (satId: string, model: ModelOverride | null) => void;
}

const AUTO = "__auto__";

/**
 * Which 3D model each satellite is drawn with. Display only: it changes nothing in
 * the simulation. Collapsed like the marker shapes it sits next to.
 */
export function ModelSelector({ satellites, overrides, onOverrideChange }: ModelSelectorProps) {
  if (satellites.length === 0) return null;
  return (
    <details className={styles.shapeSelector} data-testid="model-selector">
      <summary className={styles.summary}>3D models</summary>
      {satellites.map((sat) => (
        <Fragment key={sat.id}>
          <label className={styles.row}>
            <span className={styles.label} title={sat.id}>
              {sat.name ?? sat.id}
            </span>
            <select
              className={styles.select}
              data-testid={`model-select-${sat.id}`}
              value={overrides.get(sat.id) ?? AUTO}
              onChange={({ target: { value } }) =>
                onOverrideChange(sat.id, value === AUTO ? null : (value as ModelOverride))
              }
            >
              <option value={AUTO}>Auto ({sat.automatic})</option>
              <option value="marker">Marker</option>
              {Object.entries(BUILT_IN_MODEL_LABELS).map(([name, label]) => (
                <option key={name} value={name}>
                  {label}
                </option>
              ))}
            </select>
          </label>
          {sat.failed && (
            <div role="status" data-testid={`model-failed-${sat.id}`}>
              Could not load this model; the marker is drawn.
            </div>
          )}
        </Fragment>
      ))}
    </details>
  );
}
