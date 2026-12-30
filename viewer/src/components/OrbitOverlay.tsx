import type { DirectionVectorKind, DirectionVectorOptions } from "../directionVectors.js";
import type { SatelliteInfo } from "../hooks/useWebSocket.js";
import type { OverlayPanelId } from "../panelState.js";
import type { JointState } from "../protocol/generated/JointState.js";
import type { MechanismState } from "../protocol/generated/MechanismState.js";
import type { FrameOrientation, ReferenceFrame } from "../referenceFrame.js";
import type { MarkerShape } from "../satelliteShapes.js";
import { DirectionVectorControls, NADIR_NEEDS_LENGTH } from "./DirectionVectorControls.js";
import { FrameSelector, orientationLabel } from "./FrameSelector.js";
import { JointReadout } from "./JointReadout.js";
import { MarkerShapeSelector } from "./MarkerShapeSelector.js";
import { type ModelOverride, ModelSelector, type ModelSubject } from "./ModelSelector.js";
import { type OverlayPanel, OverlayPanels } from "./OverlayPanels.js";

export interface OrbitOverlayProps {
  referenceFrame: ReferenceFrame;
  onReferenceFrameChange: (frame: ReferenceFrame) => void;
  /** Satellites available for the frame selector (from simInfo or replay). */
  satellites: SatelliteInfo[] | undefined;
  /** Recorded celestial bodies the view can be centred on. */
  bodies: { id: string; name: string }[];
  centralBody: string;
  /** The central bodies to choose from, while no source has one of its own. */
  centralBodyOptions?: { id: string; name: string }[];
  onCentralBodyChange?: (id: string) => void;
  epochJd: number | undefined;
  /** The name of what the view is centred on. */
  centreName: string;
  openPanel: OverlayPanelId | null;
  onTogglePanel: (id: OverlayPanelId) => void;
  /** The run's conditions, once a source has said what they are. */
  runPanel: OverlayPanel | null;
  /** Global default marker shape (null = automatic). */
  defaultMarkerShape: MarkerShape | null;
  onDefaultMarkerShapeChange: (shape: MarkerShape | null) => void;
  /** Per-satellite marker shape overrides. */
  markerShapeOverrides: Map<string, MarkerShape>;
  onMarkerShapeOverride: (satId: string, shape: MarkerShape | null) => void;
  /** The spacecraft drawn, with what each gets when no model is picked for it. */
  modelSubjects: readonly ModelSubject[];
  modelOverrides: ReadonlyMap<string, ModelOverride>;
  onModelOverride: (satId: string, model: ModelOverride | null) => void;
  /**
   * Reference-direction arrows. The same setting the attitude view uses, offered
   * here too so a change made in one view is visible in the other rather than
   * taking effect invisibly.
   */
  directionVectors: DirectionVectorOptions;
  onDirectionVectorsChange: (value: DirectionVectorOptions) => void;
  /** The centred satellite, or null in a central-body view (no arrows there). */
  centredSatelliteId: string | null;
  /**
   * Which arrows the scene could draw for that satellite, as its own resolver
   * answers. Not "does it have a position": a position that is present but zero
   * or non-finite yields no nadir, and a control offering an arrow the scene then
   * drops is lying.
   */
  drawableVectorKinds: readonly DirectionVectorKind[];
  /**
   * Whether the scene can place the centred spacecraft at all (default true).
   *
   * False takes the whole scene with it — no arrow is drawn at an unplaceable
   * centre, the Sun included — so both toggles then give that one reason. Comes
   * from the app because only it holds the centred spacecraft's position.
   */
  centreIsPlaceable?: boolean;
  /** The orientation the scene draws in, when it differs from the request. */
  drawnOrientation?: FrameOrientation;
  /** Why the orbit frame is unavailable for this centre, when it is. */
  lvlhUnavailable?: string;
  /** Why the central body's rotating frame cannot be drawn, or undefined when it can. */
  bodyFixedUnavailable?: string;
  /**
   * Whether the centre is a spacecraft rather than a celestial body (default
   * true). The scene draws no direction arrows at a body.
   */
  centreIsSpacecraft?: boolean;
  /**
   * Why the Sun is unavailable, when it is. The app owns the wording because it
   * knows which of the two reasons applies — no epoch, or a central body arika
   * cannot place.
   */
  sunUnavailable?: string;
  /** Where the joints of the spacecraft the view is centred on are, when it has any. */
  joints?: readonly JointState[];
  mechanisms?: readonly MechanismState[];
}

/**
 * The orbit view's panels: the frame it is drawn in, what it draws at the
 * spacecraft, and the run's conditions. The app owns which of them is open, so a
 * change of view keeps it.
 */
export function OrbitOverlay({
  referenceFrame,
  onReferenceFrameChange,
  satellites,
  bodies,
  centralBody,
  centralBodyOptions,
  onCentralBodyChange,
  epochJd,
  centreName,
  openPanel,
  onTogglePanel,
  runPanel,
  defaultMarkerShape,
  onDefaultMarkerShapeChange,
  markerShapeOverrides,
  onMarkerShapeOverride,
  modelSubjects,
  modelOverrides,
  onModelOverride,
  directionVectors,
  onDirectionVectorsChange,
  centredSatelliteId,
  drawableVectorKinds,
  sunUnavailable,
  centreIsPlaceable = true,
  drawnOrientation,
  lvlhUnavailable,
  bodyFixedUnavailable,
  centreIsSpacecraft = true,
  joints,
  mechanisms,
}: OrbitOverlayProps) {
  // Three states, all of which draw nothing, and each with its own reason. The
  // frame may name no satellite at all; it may name one the viewer holds no sample
  // for, before the first arrives or after a source change took it away; or the
  // sample it holds may be one the frame cannot use.
  const noCentre =
    referenceFrame.center.type === "satellite" ? undefined : "Centre on a satellite to draw it";
  const awaitingCentre =
    noCentre == null && centredSatelliteId == null
      ? "Waiting for this spacecraft's data"
      : undefined;
  /**
   * Why nothing can be drawn at the centre, when that is the reason.
   *
   * A centre the frame cannot place takes the whole scene with it: no arrow is
   * drawn there, the Sun included, though it needs no position of its own. So
   * both toggles give this reason and neither is left enabled over a scene that
   * draws nothing. Asked of the frame's own predicate, which refuses a non-finite
   * position and accepts every other, the coordinate origin among them.
   */
  const unplaceableCentre = centreIsPlaceable ? undefined : "Requires a finite position";
  // Nadir's own condition, which the scene draws everything else at: the frame
  // accepts the coordinate origin and the spacecraft is drawn there, and it is the
  // bearing alone that cannot be taken.
  const noBearing = NADIR_NEEDS_LENGTH;
  /**
   * A centred celestial body draws no arrows at all, so neither toggle has
   * anything to offer and the reason is about the centre rather than about either
   * direction. Stated before the per-direction conditions, which would otherwise
   * describe a position that is perfectly good.
   */
  const bodyCentre = centreIsSpacecraft ? undefined : "Arrows are drawn at a spacecraft";
  return (
    <OverlayPanels
      open={openPanel}
      onToggle={onTogglePanel}
      panels={[
        {
          id: "frame",
          name: "Frame",
          summary: {
            centre: centreName,
            axes: orientationLabel(drawnOrientation ?? referenceFrame.orientation, centralBody),
          },
          content: (
            <FrameSelector
              referenceFrame={referenceFrame}
              onChange={onReferenceFrameChange}
              satellites={satellites}
              bodies={bodies}
              bodyFixedUnavailable={bodyFixedUnavailable}
              drawnOrientation={drawnOrientation}
              lvlhUnavailable={lvlhUnavailable}
              centralBody={centralBody}
              centralBodyOptions={centralBodyOptions}
              onCentralBodyChange={onCentralBodyChange}
            />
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
                unavailable={{
                  sun:
                    noCentre ??
                    awaitingCentre ??
                    bodyCentre ??
                    unplaceableCentre ??
                    (drawableVectorKinds.includes("sun") ? undefined : sunUnavailable),
                  nadir:
                    noCentre ??
                    awaitingCentre ??
                    bodyCentre ??
                    unplaceableCentre ??
                    (drawableVectorKinds.includes("nadir") ? undefined : noBearing),
                }}
              />
              <MarkerShapeSelector
                defaultShape={defaultMarkerShape}
                onDefaultChange={onDefaultMarkerShapeChange}
                satellites={satellites}
                overrides={markerShapeOverrides}
                onOverrideChange={onMarkerShapeOverride}
              />
              <ModelSelector
                satellites={modelSubjects}
                overrides={modelOverrides}
                onOverrideChange={onModelOverride}
              />
            </>
          ),
        },
        ...(runPanel ? [runPanel] : []),
      ]}
    >
      <JointReadout joints={joints} mechanisms={mechanisms} />
    </OverlayPanels>
  );
}
