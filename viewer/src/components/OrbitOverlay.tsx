import styles from "../App.module.css";
import type { DirectionVectorKind, DirectionVectorOptions } from "../directionVectors.js";
import type { SatelliteInfo, SimInfo } from "../hooks/useWebSocket.js";
import type { FrameOrientation, ReferenceFrame } from "../referenceFrame.js";
import type { MarkerShape } from "../satelliteShapes.js";
import { DirectionVectorControls, NADIR_NEEDS_LENGTH } from "./DirectionVectorControls.js";
import { FrameSelector } from "./FrameSelector.js";
import { MarkerShapeSelector } from "./MarkerShapeSelector.js";
import { SimInfoBar } from "./SimInfoBar.js";

export interface OrbitOverlayProps {
  referenceFrame: ReferenceFrame;
  onReferenceFrameChange: (frame: ReferenceFrame) => void;
  /** Satellites available for the frame selector (from simInfo or replay). */
  satellites: SatelliteInfo[] | undefined;
  /** Recorded celestial bodies the view can be centred on. */
  bodies: { id: string; name: string }[];
  centralBody: string;
  epochJd: number | undefined;
  /** File-source orbit summary line; empty string when no file is loaded. */
  orbitInfo: string;
  /** Said once a loaded file is large; null otherwise. */
  fileSizeWarning: string | null;
  /** Live simulation metadata; null hides the info bar. */
  simInfo: SimInfo | null;
  totalPoints: number;
  activePerturbations: string[];
  /** Global default marker shape (null = automatic). */
  defaultMarkerShape: MarkerShape | null;
  onDefaultMarkerShapeChange: (shape: MarkerShape | null) => void;
  /** Per-satellite marker shape overrides. */
  markerShapeOverrides: Map<string, MarkerShape>;
  onMarkerShapeOverride: (satId: string, shape: MarkerShape | null) => void;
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
}

/**
 * The orbit view's overlay controls: frame selector, marker shapes, the optional
 * file-orbit summary and the simulation info bar.
 *
 * A fragment, not a positioned container: the app owns the overlay area so the
 * view switch — which must outlive either view — sits alongside this rather than
 * inside it.
 */
export function OrbitOverlay({
  referenceFrame,
  onReferenceFrameChange,
  satellites,
  bodies,
  centralBody,
  epochJd,
  orbitInfo,
  fileSizeWarning,
  simInfo,
  totalPoints,
  activePerturbations,
  defaultMarkerShape,
  onDefaultMarkerShapeChange,
  markerShapeOverrides,
  onMarkerShapeOverride,
  directionVectors,
  onDirectionVectorsChange,
  centredSatelliteId,
  drawableVectorKinds,
  sunUnavailable,
  centreIsPlaceable = true,
  drawnOrientation,
  lvlhUnavailable,
  centreIsSpacecraft = true,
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
    <>
      <FrameSelector
        referenceFrame={referenceFrame}
        onChange={onReferenceFrameChange}
        satellites={satellites}
        bodies={bodies}
        hasEpoch={epochJd != null}
        drawnOrientation={drawnOrientation}
        lvlhUnavailable={lvlhUnavailable}
        centralBody={centralBody}
      />
      <MarkerShapeSelector
        defaultShape={defaultMarkerShape}
        onDefaultChange={onDefaultMarkerShapeChange}
        satellites={satellites}
        overrides={markerShapeOverrides}
        onOverrideChange={onMarkerShapeOverride}
      />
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
      {orbitInfo && (
        <div className={styles.orbitInfo} data-testid="orbit-info-file">
          {orbitInfo}
        </div>
      )}
      {fileSizeWarning && (
        <div className={styles.orbitInfo} data-testid="file-size-warning" role="status">
          {fileSizeWarning}
        </div>
      )}
      {simInfo && (
        <SimInfoBar
          simInfo={simInfo}
          totalPoints={totalPoints}
          epochJd={epochJd}
          activePerturbations={activePerturbations}
        />
      )}
    </>
  );
}
