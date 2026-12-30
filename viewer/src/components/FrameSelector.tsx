import type { SatelliteInfo } from "../hooks/useWebSocket.js";
import {
  encodeCenterKey,
  type FrameCenter,
  type FrameOrientation,
  frameWithCenter,
  type ReferenceFrame,
} from "../referenceFrame.js";
import styles from "./FrameSelector.module.css";
import { type SegmentedOption, SegmentedToggle } from "./SegmentedToggle.js";

interface FrameSelectorProps {
  referenceFrame: ReferenceFrame;
  onChange: (frame: ReferenceFrame) => void;
  /** Available satellites (from simInfo or replay metadata). */
  satellites?: SatelliteInfo[];
  /** Recorded celestial bodies the view can be centred on. */
  bodies?: { id: string; name: string }[];
  /** Whether epoch is available (needed for body-fixed frame). */
  hasEpoch?: boolean;
  /**
   * The orientation the scene is drawing in, when it differs from the request.
   *
   * `OrbitScene` falls back to inertial for a body-fixed frame it cannot resolve
   * a rotation angle for, so without this the toggle reports Body-Fixed as
   * pressed over an inertial picture — reachable by choosing it and then loading a
   * source with no epoch. The request stays in `referenceFrame`, which is what a
   * centre change is computed from, so a momentary gap does not discard it.
   */
  drawnOrientation?: FrameOrientation;
  /**
   * Why the orbit frame cannot be drawn for this centre, when it cannot.
   *
   * The scene needs a position and a velocity that span an orbit plane, and keeps
   * a centred body in its IAU orientation whatever is asked. Without this the
   * option stays selectable while {@link drawnOrientation} keeps reporting
   * inertial, so the click looks lost.
   */
  lvlhUnavailable?: string;
  /** Central body identifier (e.g. "earth"). Used for display labels. */
  centralBody?: string;
  /** The central bodies to choose from, while no source has one of its own. */
  centralBodyOptions?: { id: string; name: string }[];
  onCentralBodyChange?: (id: string) => void;
}

/** Body-specific orientation labels. Falls back to generic Inertial / Body-Fixed. */
const ORIENTATION_LABELS: Record<string, { inertial: string; body_fixed: string }> = {
  earth: { inertial: "ECI", body_fixed: "ECEF" },
};

function orientationLabels(centralBody: string | undefined) {
  return (
    (centralBody ? ORIENTATION_LABELS[centralBody] : undefined) ?? {
      inertial: "Inertial",
      body_fixed: "Body-Fixed",
    }
  );
}

/** What this selector calls an orientation, for the button that opens it. */
export function orientationLabel(orientation: FrameOrientation, centralBody?: string): string {
  return orientation === "local_orbital" ? "LVLH" : orientationLabels(centralBody)[orientation];
}

/** Decode a select key back to a FrameCenter. */
function decodeCenterKey(key: string): FrameCenter {
  if (key.startsWith("satellite:")) {
    return { type: "satellite", id: key.slice("satellite:".length) };
  }
  return { type: key } as FrameCenter;
}

/**
 * Frame selection controls: center dropdown + orientation toggle.
 */
export function FrameSelector({
  referenceFrame,
  onChange,
  satellites = [],
  bodies = [],
  hasEpoch = false,
  drawnOrientation,
  lvlhUnavailable,
  centralBody,
  centralBodyOptions,
  onCentralBodyChange,
}: FrameSelectorProps) {
  const centerKey = encodeCenterKey(referenceFrame.center);
  const isSatCentered = referenceFrame.center.type === "satellite";
  const labels = orientationLabels(centralBody);

  function handleCenterChange(e: React.ChangeEvent<HTMLSelectElement>) {
    onChange(frameWithCenter(referenceFrame, decodeCenterKey(e.target.value)));
  }

  function handleOrientationChange(orientation: FrameOrientation) {
    onChange({ center: referenceFrame.center, orientation });
  }

  // Which orientations this centre offers: a satellite centre offers the orbit
  // frame, a central-body centre the body's rotating frame (which needs an
  // epoch to know the rotation angle).
  const orientationOptions: SegmentedOption<FrameOrientation>[] = [
    { value: "inertial", label: labels.inertial, testId: "frame-orientation-inertial" },
    isSatCentered
      ? {
          value: "local_orbital",
          label: "LVLH",
          testId: "frame-orientation-lvlh",
          disabled: lvlhUnavailable != null,
          title: lvlhUnavailable,
        }
      : {
          value: "body_fixed",
          label: labels.body_fixed,
          testId: "frame-orientation-body-fixed",
          disabled: !hasEpoch,
          title: !hasEpoch ? "Requires epoch" : undefined,
        },
  ];

  return (
    <div className={styles.frameSelector}>
      {centralBodyOptions && (
        <div className={styles.row}>
          <label className={styles.label} htmlFor="frame-body">
            Body
          </label>
          <select
            id="frame-body"
            className={styles.select}
            data-testid="central-body-select"
            value={centralBody}
            onChange={(e) => onCentralBodyChange?.(e.target.value)}
          >
            {centralBodyOptions.map((body) => (
              <option key={body.id} value={body.id}>
                {body.name}
              </option>
            ))}
          </select>
        </div>
      )}
      <div className={styles.row}>
        <label className={styles.label} htmlFor="frame-center">
          Center
        </label>
        <select
          id="frame-center"
          className={styles.select}
          data-testid="frame-selector-select"
          value={centerKey}
          onChange={handleCenterChange}
        >
          <option value="central_body">Central Body</option>
          {satellites.map((sat) => (
            <option key={sat.id} value={`satellite:${sat.id}`}>
              {sat.name ?? sat.id}
            </option>
          ))}
          {bodies.map((body) => (
            <option key={body.id} value={`satellite:${body.id}`}>
              {body.name}
            </option>
          ))}
        </select>
      </div>

      <SegmentedToggle
        value={drawnOrientation ?? referenceFrame.orientation}
        options={orientationOptions}
        onChange={handleOrientationChange}
      />
    </div>
  );
}
