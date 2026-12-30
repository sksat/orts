import type { DirectionVectorOptions } from "../directionVectors.js";
import type { AttitudeFrame } from "../lib/types.js";
import type { OverlayPanelId } from "../panelState.js";
import type { JointState } from "../protocol/generated/JointState.js";
import type { MechanismState } from "../protocol/generated/MechanismState.js";
import {
  type ForceKind,
  type LargestForces,
  panelForcesAreMissing,
  type SurfaceForce,
  type SurfaceForceOptions,
} from "../surfaceForces.js";
import { DirectionVectorControls } from "./DirectionVectorControls.js";
import { ForceControls } from "./ForceControls.js";
import { ForceReadout } from "./ForceReadout.js";
import selectorStyles from "./FrameSelector.module.css";
import { JointReadout } from "./JointReadout.js";
import { type ModelOverride, ModelSelector, type ModelSubject } from "./ModelSelector.js";
import { type OverlayPanel, OverlayPanels } from "./OverlayPanels.js";
import styles from "./OverlayPanels.module.css";
import { SceneLegend } from "./SceneLegend.js";
import { type SegmentedOption, SegmentedToggle } from "./SegmentedToggle.js";

/** A spacecraft this view can show. */
export interface AttitudeSubject {
  id: string;
  name?: string;
}

export interface AttitudeOverlayProps {
  /**
   * Spacecraft this view can show — the ones actually being rendered, not the
   * ones the simulation declared. Offering a spacecraft whose state has not
   * arrived would leave the select with no matching option.
   */
  satellites: readonly AttitudeSubject[];
  selectedSatelliteId: string | null;
  onSelectedSatelliteChange: (id: string) => void;
  orientation: AttitudeFrame;
  onOrientationChange: (orientation: AttitudeFrame) => void;
  /**
   * Why an option cannot be used right now, or undefined when it can. The reasons
   * come from the app rather than being re-derived here: whether the scene can
   * actually build a local-orbital basis, or draw a nadir arrow, is a question for
   * the same code the scene resolves with — a control that offers what the scene
   * then drops is lying.
   */
  localOrbitalUnavailable?: string;
  bodyFixedUnavailable?: string;
  sunUnavailable?: string;
  nadirUnavailable?: string;
  openPanel: OverlayPanelId | null;
  onTogglePanel: (id: OverlayPanelId) => void;
  /** The run's conditions, once a source has said what they are. */
  runPanel: OverlayPanel | null;
  directionVectors: DirectionVectorOptions;
  onDirectionVectorsChange: (value: DirectionVectorOptions) => void;
  /** The spacecraft drawn, with what each gets when no model is picked for it. */
  modelSubjects: readonly ModelSubject[];
  modelOverrides: ReadonlyMap<string, ModelOverride>;
  onModelOverride: (satId: string, model: ModelOverride | null) => void;
  /**
   * Whether a spacecraft is being drawn at all. Without one the scene is empty,
   * so the legend would name lines that are not there.
   */
  hasBody: boolean;
  /**
   * Whether the scene draws the body axes, which needs an attitude it can use
   * (default true). A spacecraft whose quaternion names no rotation is drawn
   * without them.
   */
  bodyAxesDrawn?: boolean;
  forceOptions: SurfaceForceOptions;
  onForceOptionsChange: (value: SurfaceForceOptions) => void;
  /** The forces on the spacecraft shown, when the source reports them. */
  forces?: readonly SurfaceForce[];
  /** Where the joints of the spacecraft shown are, when it has any. */
  joints?: readonly JointState[];
  mechanisms?: readonly MechanismState[];
  /** The force an arrow of full length stands for. */
  forceScale: LargestForces;
  /** Whether the simulation says which panels the spacecraft is made of. */
  hasPanels: boolean;
  /** Whether the scene draws them. */
  panelsDrawn: boolean;
}

/**
 * The attitude view's overlay controls: which spacecraft, which display
 * orientation, which reference-direction arrows, and what the colours mean.
 *
 * Panels, like the orbit view's: the app owns which of them is open.
 *
 * Every option whose input the current data lacks is disabled with the reason
 * rather than left selectable — the scene falls back safely, but a control that
 * says "LVLH" while showing inertial axes would be lying.
 */
export function AttitudeOverlay({
  satellites,
  selectedSatelliteId,
  onSelectedSatelliteChange,
  orientation,
  onOrientationChange,
  localOrbitalUnavailable,
  bodyFixedUnavailable,
  sunUnavailable,
  nadirUnavailable,
  openPanel,
  onTogglePanel,
  runPanel,
  directionVectors,
  onDirectionVectorsChange,
  modelSubjects,
  modelOverrides,
  onModelOverride,
  hasBody,
  bodyAxesDrawn = true,
  forceOptions,
  onForceOptionsChange,
  forces,
  joints,
  mechanisms,
  forceScale,
  hasPanels,
  panelsDrawn,
}: AttitudeOverlayProps) {
  const orientationOptions: SegmentedOption<AttitudeFrame>[] = [
    { value: "inertial", label: "Inertial", testId: "attitude-orientation-inertial" },
    {
      value: "localOrbital",
      label: "LVLH",
      testId: "attitude-orientation-lvlh",
      disabled: localOrbitalUnavailable != null,
      title: localOrbitalUnavailable,
    },
    {
      value: "bodyFixed",
      label: "Body-Fixed",
      testId: "attitude-orientation-body-fixed",
      disabled: bodyFixedUnavailable != null,
      title: bodyFixedUnavailable,
    },
  ];

  /**
   * Why no direction can be drawn, when the view is drawing no spacecraft.
   *
   * The arrows are drawn at the spacecraft, so an absent one takes both with it,
   * whatever the epoch says about the Sun. Two states reach here and the
   * placeholder in the scene names the same two: no spacecraft has arrived, or the
   * one selected carries no attitude.
   */
  const noBody = hasBody
    ? undefined
    : satellites.length === 0
      ? "Waiting for spacecraft data"
      : "This spacecraft has no attitude";

  // An arrow needs the body's axes, so a refused attitude takes these with it too.
  const noAxes = noBody ?? (bodyAxesDrawn ? undefined : "This spacecraft has no usable attitude");
  const noForces = noAxes ?? (forces == null ? "This source does not report forces" : undefined);
  const forceUnavailable = (kind: ForceKind) =>
    noForces ??
    (forces?.some((f) => f.kind === kind) ? undefined : "This spacecraft is simulated without it");
  const drawnForces = noForces == null ? forces?.filter(({ kind }) => forceOptions[kind]) : [];

  const subject = satellites.find((sat) => sat.id === selectedSatelliteId);
  const orientationText = orientationOptions.find((o) => o.value === orientation)?.label ?? "";

  return (
    <OverlayPanels
      open={openPanel}
      onToggle={onTogglePanel}
      panels={[
        {
          id: "frame",
          name: "Frame",
          summary: {
            centre: subject && (subject.name ?? subject.id),
            axes: orientationText,
          },
          content: (
            <div className={selectorStyles.frameSelector}>
              <div className={selectorStyles.row}>
                <label className={selectorStyles.label} htmlFor="attitude-spacecraft">
                  Spacecraft
                </label>
                <select
                  id="attitude-spacecraft"
                  className={selectorStyles.select}
                  data-testid="attitude-spacecraft-select"
                  value={selectedSatelliteId ?? ""}
                  onChange={(e) => onSelectedSatelliteChange(e.target.value)}
                >
                  {satellites.map((sat) => (
                    <option key={sat.id} value={sat.id}>
                      {sat.name ?? sat.id}
                    </option>
                  ))}
                </select>
              </div>
              <SegmentedToggle
                value={orientation}
                options={orientationOptions}
                onChange={onOrientationChange}
              />
            </div>
          ),
        },
        {
          id: "display",
          name: "Display",
          content: (
            <>
              <DirectionVectorControls
                value={directionVectors}
                onChange={onDirectionVectorsChange}
                unavailable={{ sun: noBody ?? sunUnavailable, nadir: noBody ?? nadirUnavailable }}
              />
              <ModelSelector
                satellites={modelSubjects}
                overrides={modelOverrides}
                onOverrideChange={onModelOverride}
              />
              <ForceControls
                value={forceOptions}
                onChange={onForceOptionsChange}
                panelsDrawn={panelsDrawn}
                unavailable={{
                  drag: forceUnavailable("drag"),
                  srp: forceUnavailable("srp"),
                  panels: hasPanels ? noAxes : "This source does not say what panels it has",
                }}
              />
            </>
          ),
        },
        ...(runPanel ? [runPanel] : []),
      ]}
    >
      {hasBody && <SceneLegend showBodyAxes={bodyAxesDrawn} />}
      {drawnForces != null && drawnForces.length > 0 && (
        <ForceReadout
          forces={drawnForces}
          fullScale={forceScale}
          panelForcesMissing={panelForcesAreMissing(hasPanels, drawnForces)}
        />
      )}
      <JointReadout joints={joints} mechanisms={mechanisms} />
      <div className={styles.notice} data-testid="attitude-info">
        Attitude view — no central body or trails
      </div>
    </OverlayPanels>
  );
}
