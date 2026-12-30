import controlStyles from "../styles/controls.module.css";
import {
  FORCE_COLORS,
  FORCE_KINDS,
  FORCE_LABELS,
  type ForceKind,
  type SurfaceForceOptions,
} from "../surfaceForces.js";
import { labelColorCss } from "./labelTexture.js";

type Toggle = ForceKind | "panels";

interface ForceControlsProps {
  value: SurfaceForceOptions;
  onChange: (value: SurfaceForceOptions) => void;
  /** Whether the scene draws the panels now, which it decides for itself until told. */
  panelsDrawn: boolean;
  /** Why something cannot be drawn, for what cannot. */
  unavailable: Partial<Record<Toggle, string | undefined>>;
}

/** On/off toggles for the forces drawn on the spacecraft, and for its panels. */
export function ForceControls({ value, onChange, panelsDrawn, unavailable }: ForceControlsProps) {
  const toggles: { id: Toggle; label: string; on: boolean; what: string; color?: number }[] = [
    ...FORCE_KINDS.map((kind) => ({
      id: kind,
      label: FORCE_LABELS[kind],
      on: value[kind] === true,
      what: `the ${FORCE_LABELS[kind]} on the spacecraft`,
      color: FORCE_COLORS[kind],
    })),
    {
      id: "panels",
      label: "Panels",
      on: panelsDrawn,
      what: "the panels the simulation computes these forces on",
    },
  ];
  return (
    <div className={controlStyles.modeToggle}>
      {toggles.map(({ id, label, on, what, color }) => {
        const reason = unavailable[id];
        return (
          <button
            key={id}
            type="button"
            className={`${controlStyles.modeToggleBtn} ${on ? controlStyles.active : ""}`}
            data-testid={`force-${id}`}
            aria-pressed={on}
            // Not `disabled`, for the reasons DirectionVectorControls gives: the
            // reason has to be reachable by pointer and by keyboard.
            aria-disabled={reason != null}
            aria-label={reason == null ? undefined : `${label}: ${reason}`}
            title={reason ?? `${on ? "Hide" : "Draw"} ${what}`}
            onClick={() => {
              if (reason == null) onChange({ ...value, [id]: !on });
            }}
          >
            {color != null && (
              <span
                aria-hidden="true"
                style={{
                  display: "inline-block",
                  width: "8px",
                  height: "8px",
                  marginRight: "6px",
                  borderRadius: "50%",
                  background: labelColorCss(color),
                }}
              />
            )}
            {label}
          </button>
        );
      })}
    </div>
  );
}
