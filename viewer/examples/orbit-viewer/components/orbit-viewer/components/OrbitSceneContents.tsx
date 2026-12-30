import { OrbitControls, type OrbitControlsProps } from "@react-three/drei";
import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import { type AttitudeState, resolveAttitude } from "../attitude.js";
import { type BodyDefinitions, DEFAULT_BODIES, getBodyRadius } from "../bodies.js";
import { type CameraFrom, cameraDirectionFrom, trackedCameraDirectionFrom } from "../cameraFrom.js";
import { type DirectionVectorOptions, resolveDirectionVectors } from "../directionVectors.js";
import { displayPosition, displayRotation, resolveDisplayFrame } from "../displayFrame.js";
import {
  cameraFarPlane,
  computeSceneAmplification,
  type DisplayScaleProfile,
  getDisplayScaleProfile,
} from "../displayScale.js";
import { celestialBodyId, entityKind, isSatellite } from "../entityKind.js";
import { IS_DEV } from "../env.js";
import { resolveSceneFrame } from "../frameResolve.js";
import type { ModelClipProgress } from "../modelClips.js";
import type { OrbitPoint } from "../orbit.js";
import {
  DEFAULT_FRAME,
  encodeCenterKey,
  isLegacyEcef,
  type ReferenceFrame,
} from "../referenceFrame.js";
import {
  getSatelliteModelConfig,
  type SatelliteModelConfig,
  useSatelliteModelFailures,
} from "../satelliteModels.js";
import { type MarkerShape, resolveMarkerShape } from "../satelliteShapes.js";
import { computeCameraUp, computeLvlhAxes, type LvlhAxes, SCENE_UP } from "../sceneFrame.js";
import {
  defaultMarkerSize,
  markerBoundingRadius,
  modelBoundingRadius,
  resolveVisualSpan,
} from "../spacecraftScale.js";
import { finiteOrNull } from "../utils/finite.js";
import type { TrailBufferLike } from "../utils/TrailBuffer.js";
import { body_orientation, earth_rotation_angle } from "../wasm/arikaInit.js";
import { CelestialBody } from "./CelestialBody.js";
import { DirectionArrows } from "./DirectionArrows.js";
import { OrbitTrail } from "./OrbitTrail.js";
import { bodySources, buildRenderEntries, paletteIndices } from "./renderEntries.js";
import { Satellite } from "./Satellite.js";
import { AMBIENT_INTENSITY, SunLighting, useSunLighting } from "./SunLighting.js";

/** The centred satellite sits exactly at the world origin. */
const ORIGIN: [number, number, number] = [0, 0, 0];

/** Color palette for multiple satellites. */
const SATELLITE_COLORS = [0x00ff88, 0xff4488, 0x44aaff, 0xffaa44, 0xaa44ff];

/**
 * Smoothing speed for exponential-decay tracking (both orientation and position).
 * Higher = faster response (less smooth), lower = smoother (more lag).
 * Uses frame-rate-independent exponential decay: alpha = 1 - e^(-speed * dt).
 * At 60fps (dt≈0.017s) with speed=6: alpha≈0.10 per frame.
 */
const SMOOTHING_SPEED = 6;

/**
 * Tracks the LVLH frame and co-rotates the camera so that user-set
 * orientation (e.g. "Earth below, velocity right") is maintained as
 * the satellite orbits.
 *
 * The raw LVLH quaternion is smoothed via slerp to avoid jitter from
 * discrete velocity updates and perturbation oscillations.
 *
 * Runs at useFrame priority -1 (before OrbitControls at priority 0).
 * Each frame:
 *   1. Compute target LVLH quaternion from position + velocity
 *   2. Slerp smoothed quaternion toward target (exponential decay)
 *   3. Compute delta from previous smoothed quaternion
 *   4. Apply delta to camera.position (rotate around origin)
 *   5. Set camera.up to smoothed radial direction
 *
 * OrbitControls re-derives its spherical state from camera.position
 * each frame, so user drags are always relative to the current LVLH frame.
 *
 * Falls back to radial-only tracking when velocity is unavailable.
 */
function CameraLvlhTracker({
  originPosition,
  originVelocity,
  lvlhActive,
}: {
  originPosition: [number, number, number] | null;
  originVelocity: [number, number, number] | null;
  /** When true, LVLH rotation is handled by the coordinate data, not the camera. */
  lvlhActive: boolean;
}) {
  const { camera } = useThree();
  const prevQuatRef = useRef<THREE.Quaternion | null>(null);

  useFrame((_state, delta) => {
    // Non-satellite-centered or LVLH body-frame mode: Z=radial is natural up
    if (originPosition == null || lvlhActive) {
      camera.up.set(...SCENE_UP);
      prevQuatRef.current = null;
      return;
    }

    const axes = computeLvlhAxes(originPosition, originVelocity);

    if (!axes) {
      // Fallback: radial-only tracking (no velocity available)
      const up = computeCameraUp(originPosition);
      camera.up.set(up[0], up[1], up[2]);
      prevQuatRef.current = null;
      return;
    }

    // LVLH basis: columns = [inTrack, crossTrack, radial] maps LVLH→ECI
    const basisMat = new THREE.Matrix4().makeBasis(
      new THREE.Vector3(...axes.inTrack),
      new THREE.Vector3(...axes.crossTrack),
      new THREE.Vector3(...axes.radial),
    );
    const targetQuat = new THREE.Quaternion().setFromRotationMatrix(basisMat);

    // Frame-rate-independent smoothing: slerp toward target
    const alpha = 1 - Math.exp(-SMOOTHING_SPEED * delta);
    const prevQuat = prevQuatRef.current;
    let smoothedQuat: THREE.Quaternion;

    if (prevQuat) {
      smoothedQuat = prevQuat.clone().slerp(targetQuat, alpha);
      // Delta: rotation from previous smoothed to current smoothed
      const deltaQuat = smoothedQuat.clone().multiply(prevQuat.clone().invert());
      camera.position.applyQuaternion(deltaQuat);
    } else {
      smoothedQuat = targetQuat;
    }

    // Extract smoothed radial direction (3rd column of smoothed rotation matrix)
    const m = new THREE.Matrix4().makeRotationFromQuaternion(smoothedQuat);
    const e = m.elements;
    camera.up.set(e[8], e[9], e[10]);

    prevQuatRef.current = smoothedQuat;
  }, -1); // Priority -1: run before OrbitControls (priority 0)

  return null;
}

/**
 * Wraps scene content in a group whose position smoothly tracks a target.
 *
 * Used for satellite-centered view: instead of subtracting the satellite's
 * position from every trail point / satellite / central body each frame,
 * the children render in central-body-relative coordinates and this group
 * smoothly translates them by -originPosition/scaleRadius.
 *
 * Snaps instantly when the target jumps by more than 1 scene unit (e.g.,
 * switching from central-body to satellite-centered mode).
 */
function SmoothOriginGroup({
  children,
  targetPosition,
}: {
  children: React.ReactNode;
  targetPosition: [number, number, number];
}) {
  const groupRef = useRef<THREE.Group>(null);

  useFrame((_state, delta) => {
    const group = groupRef.current;
    if (!group) return;

    const [tx, ty, tz] = targetPosition;
    const dx = tx - group.position.x;
    const dy = ty - group.position.y;
    const dz = tz - group.position.z;
    const dist2 = dx * dx + dy * dy + dz * dz;

    // Snap for large jumps (mode switch); smooth for small updates (server data)
    if (dist2 > 1.0) {
      group.position.set(tx, ty, tz);
      return;
    }

    const alpha = 1 - Math.exp(-SMOOTHING_SPEED * delta);
    group.position.x += dx * alpha;
    group.position.y += dy * alpha;
    group.position.z += dz * alpha;
  });

  return <group ref={groupRef}>{children}</group>;
}

/**
 * Dynamically updates camera near/far planes based on the active display scale profile.
 * Must be rendered inside the Canvas tree.
 */
function CameraConfigurator({
  profile,
  amplification,
}: {
  profile: DisplayScaleProfile;
  /** How many times larger than body-centred the environment is drawn. */
  amplification: number;
}) {
  const { camera } = useThree();
  const far = cameraFarPlane(profile, amplification);

  useEffect(() => {
    if (camera instanceof THREE.PerspectiveCamera) {
      camera.near = profile.cameraNear;
      camera.far = far;
      camera.updateProjectionMatrix();
    }
  }, [camera, profile.cameraNear, far]);

  return null;
}

type OrbitControlsHandle = React.ComponentRef<typeof OrbitControls>;

/**
 * A direction the camera is placed along when a frame is entered, in place of
 * the profile's default. `key` names the frame it was resolved in: the camera is
 * placed again when the key changes, and not when only `direction` does.
 */
interface CameraAim {
  key: string;
  direction: [number, number, number];
}

/** Update the controls without `onChange` hearing of it. */
function updateUnreported(controls: OrbitControlsHandle): void {
  const { dispatchEvent } = controls;
  controls.dispatchEvent = () => {};
  controls.update();
  controls.dispatchEvent = dispatchEvent;
}

/**
 * Drop the motion a drag left for damping to play out, which would carry a
 * camera placed now away again. The controls clear it in an undamped update,
 * which also moves the camera and its target by that motion, and the camera to
 * within their distance limits. That pose is never drawn, so it is put back and
 * not reported to `onChange`.
 */
function stopDamping(controls: OrbitControlsHandle): void {
  const { enableDamping, object: camera } = controls;
  const position = camera.position.clone();
  const target = controls.target.clone();
  controls.enableDamping = false;
  updateUnreported(controls);
  controls.enableDamping = enableDamping;
  camera.position.copy(position);
  controls.target.copy(target);
}

/**
 * Snaps camera position when transitioning between display scale profiles.
 * Uses the aim if one is given, else the profile's default direction if
 * specified, otherwise keeps current direction. An aim also snaps when it first
 * arrives and whenever its key changes.
 * Runs at useFrame priority -2 (before CameraLvlhTracker at -1).
 */
function CameraDistanceTransition({
  profile,
  overrideDistance,
  aim,
  controlsRef,
  keepTarget,
}: {
  profile: DisplayScaleProfile;
  overrideDistance?: number;
  aim?: CameraAim | null;
  /** The controls to still, and point back at the scene centre. */
  controlsRef: React.RefObject<OrbitControlsHandle | null>;
  /** Leave the point the controls look at alone: the caller chose it. */
  keepTarget: boolean;
}) {
  const { camera } = useThree();
  // Empty sentinel so the first frame also snaps to the active profile's default
  // placement — not only when switching profiles. This matters when the viewer
  // *starts* in a non-default frame (e.g. an embedder mounting satellite-centred):
  // otherwise the camera keeps the generic initial position instead of the
  // profile's framing. (Body-centred uses defaultCameraDirection=null, so the
  // initial snap only normalises distance and leaves the app's view unchanged.)
  const prevKeyRef = useRef("");
  // The key of the aim last placed along, so an aim snaps once per frame entered
  // rather than every time the Sun direction it follows is recomputed. Cleared
  // while there is no aim, so an aim that returns (a source that lost its epoch
  // or the centre's position and got it back) places the camera again.
  const prevAimKeyRef = useRef<string | null>(null);

  useFrame(() => {
    const key = `${profile.name}:${overrideDistance ?? ""}`;
    const aimKey = aim?.key ?? null;
    if (aimKey == null) prevAimKeyRef.current = null;
    if (key !== prevKeyRef.current || (aim != null && aimKey !== prevAimKeyRef.current)) {
      prevKeyRef.current = key;
      prevAimKeyRef.current = aimKey;
      const d = overrideDistance ?? profile.defaultCameraDistance;
      const controls = controlsRef.current;
      if (controls) {
        stopDamping(controls);
        // A pan moved the point the controls look at, by an offset in the frame
        // that is being left; the camera is placed around the centre of this one.
        if (!keepTarget) controls.target.set(0, 0, 0);
      }
      const direction = aim?.direction ?? profile.defaultCameraDirection;
      if (direction) {
        const [dx, dy, dz] = direction;
        camera.position.set(dx * d, dy * d, dz * d);
      } else {
        const dir = camera.position.clone().normalize();
        if (dir.length() > 0) {
          camera.position.copy(dir.multiplyScalar(d));
        }
      }
      if (controls) {
        // Enabled controls hold the camera to their distance limits before it is
        // drawn, so do that first and report the pose that is drawn. Disabled ones
        // never update, and the limits do not apply to them.
        if (controls.enabled) updateUnreported(controls);
        else camera.lookAt(controls.target);
        controls.dispatchEvent({ type: "change", target: controls });
      }
    }
  }, -2);

  return null;
}

/**
 * Renders a secondary celestial body (e.g., Moon) at the correct position
 * with a textured sphere scaled to its physical radius.
 */
function SecondaryBody({
  bodyId,
  position,
  scaleRadius,
  sunDirection,
  referenceFrame = DEFAULT_FRAME,
  epochJd,
  sceneTime,
  originPosition = null,
  lvlhAxes = null,
  textureRevision,
  textureBaseUrl,
  bodyDefinitions,
}: {
  bodyId: string;
  position: OrbitPoint;
  scaleRadius: number;
  sunDirection?: THREE.Vector3;
  referenceFrame?: ReferenceFrame;
  epochJd?: number | null;
  /** The scene's elapsed time, used when this body's sample carries none. */
  sceneTime?: number;
  originPosition?: [number, number, number] | null;
  lvlhAxes?: LvlhAxes | null;
  textureRevision?: number | string;
  textureBaseUrl?: string;
  bodyDefinitions: BodyDefinitions;
}) {
  const bodyRadiusKm = getBodyRadius(bodyId, bodyDefinitions);
  const radius = bodyRadiusKm != null ? bodyRadiusKm / scaleRadius : 0.01;

  // This body's own sample time when it has one, else the scene's — the same rule
  // the satellites follow, so one bad sample cannot leave this body in a basis of
  // its own.
  const sampleTime = finiteOrNull(position.t) ?? finiteOrNull(sceneTime) ?? 0;

  // Position and orientation share one display frame (see displayFrame.ts), so
  // the mesh can never be placed in one basis and oriented in another.
  const era =
    isLegacyEcef(referenceFrame) && epochJd != null
      ? earth_rotation_angle(epochJd, sampleTime)
      : null;
  const frame = resolveDisplayFrame(referenceFrame, { era, originPosition, lvlhAxes });
  const scenePos = displayPosition(frame, position.x, position.y, position.z, scaleRadius);

  // Body-fixed → inertial orientation via the IAU rotation model (arika WASM),
  // including the Three.js +Y-pole → IAU +Z-pole alignment.
  const bodyToInertial = useMemo(() => {
    // The same time the position used. A `NaN` would come back as a quaternion of
    // NaNs, and the group carrying it renders nothing at all.
    if (epochJd == null) return undefined;
    const q = body_orientation(bodyId, epochJd, sampleTime);
    if (!q) return undefined;
    // IAU body-fixed → ECI: q = [w, x, y, z]; THREE uses (x, y, z, w)
    const iauQuat = new THREE.Quaternion(q[1], q[2], q[3], q[0]);
    const poleAlign = new THREE.Quaternion().setFromEuler(new THREE.Euler(Math.PI / 2, 0, 0));
    return iauQuat.multiply(poleAlign);
  }, [bodyId, epochJd, sampleTime]);

  const orientation = bodyToInertial ? displayRotation(frame).multiply(bodyToInertial) : undefined;

  return (
    <group position={scenePos} quaternion={orientation ?? undefined}>
      <CelestialBody
        bodyId={bodyId}
        radius={radius}
        sunDirection={sunDirection}
        textureRevision={textureRevision}
        textureBaseUrl={textureBaseUrl}
        bodyDefinitions={bodyDefinitions}
      />
    </group>
  );
}

export interface OrbitSceneContentsProps {
  /** Per-satellite trail buffers (all source types). */
  trailBuffers?: Map<string, TrailBufferLike>;
  /** Per-satellite positions. */
  satellitePositions?: Map<string, OrbitPoint | null>;
  /**
   * What each satellite says about its orientation, resolved by the caller.
   *
   * Supplied by the public scene, which is where a caller's "claimed but
   * unusable" reaches the viewer — an `OrbitPoint` cannot carry that. Absent
   * for a satellite this map has no entry for, and then the point's own
   * quaternion components are read instead.
   */
  satelliteAttitudes?: Map<string, AttitudeState>;
  /**
   * The scene's elapsed seconds since the epoch — `OrbitSceneDataProps.time`.
   *
   * Where the view has no instant of its own, this is it: the lighting, the
   * central body's rotation, and any entity whose own sample carries no usable
   * time are all drawn here.
   *
   * Centring on a satellite gives the view an instant of its own — that
   * satellite's timestamp — and everything without a time of its own follows it
   * rather than this, including a secondary body whose sample time is unusable.
   * The alternative reads better in isolation and worse on screen: the Sun would
   * be placed at the centred satellite's instant while the Moon beside it was
   * oriented for the scene's, so one view would show two moments. One instant per
   * view is the rule, and a sample that names its own time still wins over both.
   */
  time?: number;
  /** Per-satellite visible counts (when not live). */
  trailVisibleCounts?: Map<string, number>;
  /** Per-satellite draw start indices for time-range clipping. */
  trailDrawStarts?: Map<string, number>;
  centralBody: string;
  centralBodyRadius: number;
  /** Body definitions (render info + radii) for the central body and any secondary bodies. */
  bodyDefinitions?: BodyDefinitions;
  /** Julian Date of the simulation epoch, or null if not set. */
  epochJd?: number | null;
  /** Reference frame for display (default: central-body inertial). */
  referenceFrame?: ReferenceFrame;
  /** Per-satellite metadata for model lookup. */
  satelliteNames?: Map<string, string | null>;
  /** Models the caller supplied, by satellite id. */
  satelliteModels?: Map<string, SatelliteModelConfig>;
  /** Where each satellite's model is in its animation clips. */
  satelliteClipProgress?: Map<string, ModelClipProgress>;
  /** Per-satellite marker/trail colour override (0xRRGGBB); falls back to the palette. */
  satelliteColors?: Map<string, number | undefined>;
  /** Per-satellite marker shape override; falls back to {@link defaultMarkerShape} then auto. */
  satelliteShapes?: Map<string, MarkerShape>;
  /** Sim-declared per-satellite marker shapes (from SatelliteInfo); below override, above default. */
  satelliteSimShapes?: Map<string, MarkerShape>;
  /** Global default marker shape (null/undefined = automatic per attitude). */
  defaultMarkerShape?: MarkerShape | null;
  /** When true, atmosphere uses physical scale. Default: auto (true for satellite-centered). */
  physicalScale?: boolean;
  /** Bumped when server notifies high-res textures are available. */
  textureRevision?: number | string;
  /** Base URL for fetching high-res textures (e.g., "http://localhost:9001/textures/"). */
  textureBaseUrl?: string;
  /**
   * Default orbit camera package: OrbitControls plus the frame-aware camera rig
   * (near/far configurator, distance transitions, LVLH tracking). `true`
   * (default) renders it; `false` hands the camera entirely to the caller; an
   * object enables it and is spread onto OrbitControls. Disabling it means the
   * caller is responsible for camera placement, near/far, and `camera.up`.
   */
  controls?: boolean | Partial<OrbitControlsProps>;
  /** Where the camera starts; see `OrbitSceneProps.cameraFrom`. Omitted keeps the profile's default. */
  cameraFrom?: CameraFrom;
  /** Render the reference axes helper. Default `true`. */
  axes?: boolean;
  /**
   * Reference-direction arrows to draw at the centred satellite. Omitted draws
   * none; a central-body view draws none either way.
   */
  directionVectors?: DirectionVectorOptions;
}

/**
 * The contents of the Three.js scene: camera rig, controls, lights, central
 * body, orbit trail(s), and satellite(s). Rendered inside a @react-three/fiber
 * Canvas — both the app's {@link Scene} and the embeddable OrbitViewer mount
 * this same graph, so frame/lighting logic lives in exactly one place.
 */
/** The state a caller supplied for this satellite, or the sample's own.
 *
 * A caller that knows its attitude was refused can only say so through the
 * map: the sample carries loose quaternion components and has no spelling for
 * a refusal.
 */
function attitudeOf(
  satId: string,
  sample: OrbitPoint | null | undefined,
  supplied: Map<string, AttitudeState> | undefined,
): AttitudeState {
  const state = supplied?.get(satId);
  if (state) return state;
  return sample ? resolveAttitude(sample) : { kind: "absent" };
}

export function OrbitSceneContents({
  trailBuffers,
  satellitePositions,
  satelliteAttitudes,
  time = 0,
  trailVisibleCounts,
  trailDrawStarts,
  centralBody,
  centralBodyRadius,
  bodyDefinitions = DEFAULT_BODIES,
  epochJd,
  referenceFrame = DEFAULT_FRAME,
  satelliteNames,
  satelliteModels,
  satelliteClipProgress,
  satelliteColors,
  satelliteShapes,
  satelliteSimShapes,
  defaultMarkerShape,
  physicalScale,
  textureRevision,
  textureBaseUrl,
  controls = true,
  cameraFrom,
  axes = true,
  directionVectors,
}: OrbitSceneContentsProps) {
  // Default camera package (controls + frame-aware rig). `false` opts out
  // entirely; an object enables it and is spread onto OrbitControls.
  const controlsEnabled = controls !== false;
  const controlsProps = typeof controls === "object" ? controls : undefined;

  const isEcef = isLegacyEcef(referenceFrame);
  const isSatCentered = referenceFrame.center.type === "satellite";
  const centeredSatId =
    referenceFrame.center.type === "satellite" ? referenceFrame.center.id : null;

  // Detect if centered entity is a celestial body
  const centeredBodyId = centeredSatId != null ? celestialBodyId(centeredSatId) : null;

  const controlsRef = useRef<OrbitControlsHandle>(null);

  // Display scale profile for the current view center
  const displayProfile = useMemo(
    () => getDisplayScaleProfile(referenceFrame.center),
    [referenceFrame.center],
  );

  // Override camera distance when centering on a known body
  const cameraDistanceOverride = useMemo(() => {
    if (centeredBodyId == null) return undefined;
    const bodyRadiusKm = getBodyRadius(centeredBodyId, bodyDefinitions);
    if (bodyRadiusKm == null) return undefined;
    // Camera at ~3x body radius in scene units
    return (bodyRadiusKm / centralBodyRadius) * 3;
  }, [centeredBodyId, centralBodyRadius, bodyDefinitions]);

  // Whether the centred satellite's own sample claimed an orientation that could
  // not be used. Read here as well as where the spacecraft is drawn, because the
  // environment's scale depends on which of the model and the marker is on
  // screen. A boolean, so the memo below re-runs when the answer changes rather
  // than on every sample.
  const centredAttitudeRefused =
    isSatCentered && centeredSatId != null
      ? (() => {
          const sample = satellitePositions?.get(centeredSatId);
          return attitudeOf(centeredSatId, sample, satelliteAttitudes).kind === "refused";
        })()
      : false;

  // A model that fails to load is looked up as absent from then on, which changes
  // the amplification below and the arrows' sizes; this renders again when one does.
  const modelFailures = useSatelliteModelFailures();

  // Scene amplification: scale up environment to show correct proportions
  // relative to the satellite's exaggerated model at origin.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `modelFailures` is not read, but a failure changes what `getSatelliteModelConfig` answers.
  const sceneAmplification = useMemo(() => {
    if (!isSatCentered || centeredSatId == null) return 1;
    // Body entities (Moon, Sun, etc.) don't need satellite amplification
    if (centeredBodyId != null) return 1;
    // Sized for what is drawn: a refused attitude leaves the marker standing in,
    // and `computeSceneAmplification` amplifies by the marker's ratio rather than
    // the model's. Amplifying for an absent model puts Earth and the trails at
    // proportions belonging to a spacecraft that is not on screen.
    const modelConfig = centredAttitudeRefused
      ? null
      : getSatelliteModelConfig(
          centeredSatId,
          satelliteNames?.get(centeredSatId),
          satelliteModels?.get(centeredSatId),
        );
    return computeSceneAmplification(modelConfig, centralBodyRadius);
  }, [
    isSatCentered,
    centeredSatId,
    centeredBodyId,
    satelliteNames,
    satelliteModels,
    centralBodyRadius,
    centredAttitudeRefused,
    modelFailures,
  ]);

  // Effective scale radius: smaller when amplified, so positions appear larger
  const effectiveScaleRadius = centralBodyRadius / sceneAmplification;

  // Resolve the frame semantics (origin, LVLH axes, camera behaviour) through
  // the shared kernel — the one place that honours `orientation` (#90).
  const { originPosition, originVelocity, lvlhAxes, lvlhActive, cameraTracking } = useMemo(
    () =>
      resolveSceneFrame(
        referenceFrame,
        (id) => {
          const p = satellitePositions?.get(id);
          return p ? { position: [p.x, p.y, p.z], velocity: [p.vx, p.vy, p.vz] } : null;
        },
        (id) => celestialBodyId(id) != null,
      ),
    [referenceFrame, satellitePositions, bodyDefinitions],
  );

  // Dev/E2E-only: expose the resolved frame semantics so tests can assert
  // inertial vs local-orbital behaviour without reading pixels.
  useEffect(() => {
    if (!IS_DEV) return;
    const w = window as unknown as Record<string, unknown>;
    w.__debug_scene_frame = {
      orientation: referenceFrame.orientation,
      lvlhActive,
      cameraTracking,
      originPosition,
    };
    return () => {
      delete w.__debug_scene_frame;
    };
  }, [referenceFrame.orientation, lvlhActive, cameraTracking, originPosition]);

  // The epoch the Sun direction and the body rotation are evaluated at.
  //
  // The centred satellite owns it when there is one: satellites carry their own
  // times (a terminated one stays frozen), and the Sun drawn *at* that satellite
  // has to be the Sun at its time. With no satellite centred the epoch is the
  // scene's own `time`, which is what it is documented to be — reading whichever
  // satellite the position Map yielded first is the behaviour this replaced.
  //
  // Each candidate goes through a finite check because `??` falls through only on
  // null and undefined: a NaN `t` on the centred satellite would otherwise win
  // over the scene's time and reach the Earth rotation angle and the quantised
  // Sun time below, both of which are WASM calls.
  const centeredPosition = centeredSatId != null ? satellitePositions?.get(centeredSatId) : null;
  // The instant this view depicts, which every entity without a usable time of
  // its own is drawn at — see the `time` prop for why they follow the centred
  // satellite rather than the scene's declared time.
  const simTime = finiteOrNull(centeredPosition?.t) ?? finiteOrNull(time) ?? 0;
  const quantizedSimTime = Math.floor(simTime / 60) * 60;

  // Earth rotation angle (ERA) via WASM — updates every frame via simTime (not quantized)
  const era = useMemo(() => {
    if (epochJd == null) return undefined;
    return earth_rotation_angle(epochJd, simTime);
  }, [epochJd, simTime]);

  // The scene's display frame, resolved once from the frame geometry above. Every
  // direction the scene draws (the Sun below, and whatever else is added) goes
  // through this one value rather than re-deriving the rotation from era/LVLH.
  const sceneDisplayFrame = useMemo(
    () => resolveDisplayFrame(referenceFrame, { era, originPosition, lvlhAxes }),
    [referenceFrame, era, originPosition, lvlhAxes],
  );

  // Sun direction + intensity (display frame). Shared by the lights and by the
  // lit bodies below, so the scene holds them and passes them down explicitly.
  const { sunDirection, sunDirectionIsComputed, sunIntensity, lightPosition } = useSunLighting({
    centralBody,
    epochJd,
    quantizedSimTime,
    displayFrame: sceneDisplayFrame,
    sceneAmplification,
  });

  // The camera's starting direction when `cameraFrom` asks for one. Held back,
  // around a satellite, until the satellite has a position, and for the Sun side
  // until the Sun direction comes from an ephemeris: before then the display
  // frame is not the one the view settles in, or the Sun is a guess, and a
  // placement made then would be kept. The key is the centre, the central body (a
  // centre on it does not say which body it is), the orientation asked for, the
  // axes the aim is read in and what `cameraFrom` says, so the camera is placed
  // again when one changes and not when the Sun direction or the orbit frame
  // turns. `cameraFrom` counts by value: written inline, it is a new object on
  // every render.
  const hasOrigin = originPosition != null;
  // The axes the camera turns with where the scene itself is not drawn in the
  // orbit frame. Null too when no velocity gives them; the aim is then read in the
  // axes the scene is drawn in, until one does.
  const trackedAxes = useMemo(
    () => (cameraTracking ? computeLvlhAxes(originPosition, originVelocity) : null),
    [cameraTracking, originPosition, originVelocity],
  );
  const cameraAim = useMemo<CameraAim | null>(() => {
    if (cameraFrom == null) return null;
    if (cameraFrom.direction === "sun" && !sunDirectionIsComputed) return null;
    if (isSatCentered && !hasOrigin) return null;
    const sun: [number, number, number] = [sunDirection.x, sunDirection.y, sunDirection.z];
    const direction = trackedAxes
      ? trackedCameraDirectionFrom(sun, cameraFrom, trackedAxes)
      : cameraDirectionFrom(sun, cameraFrom);
    if (direction == null) return null;
    const from = [cameraFrom.direction, cameraFrom.elevationDeg ?? 0, cameraFrom.azimuthDeg ?? 0];
    return {
      key: JSON.stringify([
        encodeCenterKey(referenceFrame.center),
        centralBody,
        referenceFrame.orientation,
        trackedAxes ? "tracked" : sceneDisplayFrame.kind,
        from,
      ]),
      direction,
    };
  }, [
    cameraFrom,
    sunDirectionIsComputed,
    isSatCentered,
    hasOrigin,
    sunDirection,
    referenceFrame.center,
    centralBody,
    referenceFrame.orientation,
    trackedAxes,
    sceneDisplayFrame.kind,
  ]);

  // Earth rotation angle for the mesh: ERA in ECI, 0 in ECEF (Earth is static)
  const earthRotation = isEcef ? 0 : era;

  // Central body position and orientation in LVLH frame
  const bodyLvlhPosition = useMemo<[number, number, number] | null>(() => {
    if (!lvlhActive || originPosition == null || lvlhAxes == null) return null;
    return displayPosition(
      { kind: "localOrbital", origin: originPosition, axes: lvlhAxes },
      0,
      0,
      0,
      effectiveScaleRadius,
    );
  }, [lvlhActive, originPosition, lvlhAxes, effectiveScaleRadius]);

  const bodyLvlhQuaternion = useMemo<[number, number, number, number] | null>(() => {
    if (!lvlhActive || lvlhAxes == null || originPosition == null) return null;
    let bodyToInertialQuat: THREE.Quaternion;
    if (centralBody === "earth") {
      // Keep Earth in the same simple ERA frame as position/geodetic transforms.
      // EarthBody applies the Three.js mesh pole alignment internally.
      bodyToInertialQuat = new THREE.Quaternion().setFromEuler(new THREE.Euler(0, 0, era ?? 0));
    } else {
      const q = epochJd != null ? body_orientation(centralBody, epochJd, simTime) : undefined;
      bodyToInertialQuat = q
        ? new THREE.Quaternion(q[1], q[2], q[3], q[0])
        : new THREE.Quaternion();

      // Non-Earth bodies use TexturedBody/FallbackBody, which do not apply
      // Three.js Y-pole → body-frame Z-pole alignment internally.
      bodyToInertialQuat.multiply(
        new THREE.Quaternion().setFromEuler(new THREE.Euler(Math.PI / 2, 0, 0)),
      );
    }

    // Body orientation in the display frame: R_inertial→lvlh * R_body→inertial,
    // with the rotation taken from the same basis the positions use.
    const bodyQuat = displayRotation({
      kind: "localOrbital",
      origin: originPosition,
      axes: lvlhAxes,
    }).multiply(bodyToInertialQuat);
    return [bodyQuat.x, bodyQuat.y, bodyQuat.z, bodyQuat.w];
  }, [lvlhActive, lvlhAxes, originPosition, epochJd, centralBody, simTime, era]);

  // Target offset for SmoothOriginGroup (non-LVLH satellite-centered fallback)
  const originOffset = useMemo<[number, number, number]>(() => {
    if (originPosition == null || lvlhActive) return [0, 0, 0];
    return [
      -originPosition[0] / centralBodyRadius,
      -originPosition[1] / centralBodyRadius,
      -originPosition[2] / centralBodyRadius,
    ];
  }, [originPosition, centralBodyRadius, lvlhActive]);

  // No useMemo: the Maps' references (from refs) never change, but the scene
  // re-renders each frame, so reading inline picks up newly-added satellites.
  // Satellites are rendered from the union of trails and positions, so one given
  // only a position (no trail) still shows a marker.
  const renderEntries = buildRenderEntries(trailBuffers, satellitePositions);
  const paletteIndexOf = paletteIndices(renderEntries);
  const colorOf = (id: string): number =>
    satelliteColors?.get(id) ??
    SATELLITE_COLORS[(paletteIndexOf.get(id) ?? 0) % SATELLITE_COLORS.length];
  const bodySourceIds = bodySources(renderEntries, finiteOrNull(time) ?? simTime, centeredSatId);

  return (
    <>
      {/* Default camera package: render only when `controls` is not false, so a
          bring-your-own-Canvas caller can take over the camera entirely. */}
      {controlsEnabled && (
        <>
          <CameraConfigurator
            profile={displayProfile}
            amplification={lvlhActive ? sceneAmplification : 1}
          />
          <CameraDistanceTransition
            profile={displayProfile}
            overrideDistance={cameraDistanceOverride}
            aim={cameraAim}
            controlsRef={controlsRef}
            keepTarget={controlsProps?.target != null}
          />
          <OrbitControls
            ref={controlsRef}
            enableDamping
            dampingFactor={0.1}
            minDistance={displayProfile.minDistance}
            maxDistance={displayProfile.maxDistance}
            {...controlsProps}
          />
          {/* Camera co-rotation only when the kernel asked for it (local-orbital
              approximated by the camera); an inertial centre keeps star-fixed axes.
              Keyed by the aim: a camera just placed starts from the frame it was
              placed in, where the turn left over from the last one would move it. */}
          <CameraLvlhTracker
            key={cameraAim?.key}
            originPosition={cameraTracking ? originPosition : null}
            originVelocity={originVelocity}
            lvlhActive={lvlhActive}
          />
        </>
      )}

      <SunLighting intensity={sunIntensity} position={lightPosition} />

      {/* Centered satellite/body: always exactly at world origin (0,0,0). */}
      {centeredSatId != null &&
        (() => {
          const pos = satellitePositions?.get(centeredSatId);
          if (!pos) return null;
          const color = colorOf(centeredSatId);
          const centeredBodyId = celestialBodyId(centeredSatId);
          if (centeredBodyId != null) {
            // Render as CelestialBody at origin with physical radius + IAU orientation
            const bodyRadiusKm = getBodyRadius(centeredBodyId, bodyDefinitions);
            const bodyRadius = bodyRadiusKm != null ? bodyRadiusKm / centralBodyRadius : 0.01;
            const centredTime = finiteOrNull(pos.t) ?? simTime;
            const q =
              epochJd != null ? body_orientation(centeredBodyId, epochJd, centredTime) : undefined;
            const iauQuat = q
              ? new THREE.Quaternion(q[1], q[2], q[3], q[0]).multiply(
                  new THREE.Quaternion().setFromEuler(new THREE.Euler(Math.PI / 2, 0, 0)),
                )
              : undefined;
            return (
              <group quaternion={iauQuat ?? undefined}>
                <CelestialBody
                  bodyId={centeredBodyId}
                  radius={bodyRadius}
                  sunDirection={sunDirection}
                  textureRevision={textureRevision}
                  textureBaseUrl={textureBaseUrl}
                  bodyDefinitions={bodyDefinitions}
                />
              </group>
            );
          }
          // A bare trajectory is its trail alone, centred or not.
          if (!isSatellite(centeredSatId)) return null;
          // Resolved above, where the environment's scale reads it too.
          const attitudeRefused = centredAttitudeRefused;
          const shape = resolveMarkerShape({
            override: satelliteShapes?.get(centeredSatId),
            simShape: satelliteSimShapes?.get(centeredSatId),
            globalDefault: defaultMarkerShape,
            attitudeRefused,
            // The same judgement the rotation makes: a sample whose quaternion
            // names no rotation gets the sphere, not the cube that would show an
            // orientation nobody measured.
            hasAttitude: attitudeOf(centeredSatId, pos, satelliteAttitudes).kind === "usable",
          });
          const satName = satelliteNames?.get(centeredSatId);
          // The centred satellite is drawn exactly at the world origin, so the
          // arrows start there too. Its display frame is the scene's: a satellite
          // centre is never body-fixed, so the scene-level ERA plays no part.
          //
          // Nothing is drawn at all unless the frame found an origin for this
          // spacecraft. `resolveSceneFrame` leaves that null for a non-finite
          // position, and the marker is then absent too, so an arrow would be
          // pointing out the Sun beside a spacecraft that is not on screen. Nadir
          // already needs the position; the Sun does not, which is why it has to
          // be said here.
          //
          // A finite position is placeable, the coordinate origin included: the
          // spacecraft is drawn there and the Sun with it, and nadir alone drops
          // out for want of a bearing.
          const arrows =
            originPosition == null
              ? []
              : resolveDirectionVectors({
                  frame: sceneDisplayFrame,
                  // The direction the lights are placed along, reused rather than
                  // computed again, so the arrow and the lighting cannot
                  // disagree. The hook falls back to a fixed direction when it
                  // cannot compute one — no epoch, or a central body arika cannot
                  // place. Fine for the lights; an arrow drawn from it would
                  // claim to be a measurement.
                  sunDisplay: sunDirectionIsComputed
                    ? [sunDirection.x, sunDirection.y, sunDirection.z]
                    : null,
                  positionEci: originPosition,
                  // Here this prop is an *enable* list: the orbit view draws no
                  // arrows unless asked, so an option left out means off.
                  // `resolveDirectionVectors` reads a missing field as on, which
                  // is the attitude view's default.
                  options: {
                    sun: directionVectors?.sun === true,
                    nadir: directionVectors?.nadir === true,
                  },
                });
          // Not asked for when the attitude was refused: `Satellite` draws the
          // marker instead in that case, and arrows sized from a model that is
          // not there float outside the sphere that is — for a spacecraft the
          // size of the ISS, well outside it.
          const centredModel = attitudeRefused
            ? null
            : getSatelliteModelConfig(centeredSatId, satName, satelliteModels?.get(centeredSatId));
          const visualSpan = resolveVisualSpan({
            modelConfig: centredModel,
            markerSize: defaultMarkerSize(shape),
          });
          return (
            <>
              <Satellite
                position={pos}
                scaleRadius={centralBodyRadius}
                color={color}
                referenceFrame={referenceFrame}
                epochJd={epochJd ?? undefined}
                sceneTime={simTime}
                satId={centeredSatId}
                satName={satName}
                model={satelliteModels?.get(centeredSatId)}
                modelClipProgress={satelliteClipProgress?.get(centeredSatId)}
                originPosition={originPosition}
                lvlhAxes={lvlhAxes}
                markerShape={shape}
                attitude={attitudeOf(centeredSatId, pos, satelliteAttitudes)}
              />
              {arrows.length > 0 && (
                <DirectionArrows
                  position={ORIGIN}
                  vectors={arrows}
                  visualSpan={visualSpan}
                  // Outside whatever is actually drawn: a cube marker's corners
                  // stand further out than its faces, and a model is bounded by
                  // the envelope of the cube its largest extent fits in. The
                  // sphere's radius would leave the tail inside a model, which
                  // reaches past half its span on a diagonal.
                  startRadius={
                    centredModel
                      ? modelBoundingRadius(visualSpan)
                      : markerBoundingRadius(shape, visualSpan)
                  }
                  debugId={centeredSatId}
                />
              )}
            </>
          );
        })()}

      {/* All scene objects in a single stable tree — no ternary remounting.
          SmoothOriginGroup handles non-LVLH satellite-centered offset;
          in LVLH or body-centered mode originOffset is [0,0,0] (no-op). */}
      <SmoothOriginGroup targetPosition={originOffset}>
        <CelestialBody
          bodyId={centralBody}
          radius={lvlhActive ? sceneAmplification : 1}
          sunDirection={sunDirection}
          rotationAngle={earthRotation}
          lvlhPosition={lvlhActive ? bodyLvlhPosition : null}
          lvlhQuaternion={lvlhActive ? bodyLvlhQuaternion : null}
          ambientIntensity={AMBIENT_INTENSITY}
          sunIntensity={sunIntensity}
          physicalScale={physicalScale}
          textureRevision={textureRevision}
          textureBaseUrl={textureBaseUrl}
          bodyDefinitions={bodyDefinitions}
        />

        {/* One entry per entity that has a trail and/or a position. A celestial
            body is drawn as itself, and an entity that is neither that nor a
            satellite is its trail alone. */}
        {renderEntries.map(({ satId, buf, pos }) => {
          const color = colorOf(satId);
          const isCenteredSat = satId === centeredSatId;
          const trailScale = lvlhActive ? effectiveScaleRadius : centralBodyRadius;
          const kind = entityKind(satId);
          // Resolved once for this satellite: the marker's shape and whether a
          // refused attitude overrides it are two readings of one state.
          const attitude = attitudeOf(satId, pos, satelliteAttitudes);
          return (
            <group key={satId}>
              {/* Mount on buffer *existence*, not current length: contents may be
                  filled in a commit-phase effect after this render (#91), and an
                  empty buffer draws nothing while OrbitTrail picks up points in
                  useFrame — no re-render needed when they arrive. */}
              {buf && (
                <OrbitTrail
                  trailBuffer={buf}
                  visibleCount={trailVisibleCounts?.get(satId)}
                  drawStart={trailDrawStarts?.get(satId)}
                  scaleRadius={trailScale}
                  color={color}
                  referenceFrame={referenceFrame}
                  epochJd={epochJd}
                  originPosition={lvlhActive ? originPosition : null}
                  lvlhAxes={lvlhActive ? lvlhAxes : null}
                />
              )}
              {pos &&
                !isCenteredSat &&
                kind.type === "celestialBody" &&
                bodySourceIds.get(kind.bodyId) === satId && (
                  <SecondaryBody
                    bodyId={kind.bodyId}
                    position={pos}
                    scaleRadius={trailScale}
                    sunDirection={sunDirection}
                    referenceFrame={referenceFrame}
                    epochJd={epochJd}
                    sceneTime={simTime}
                    originPosition={lvlhActive ? originPosition : null}
                    lvlhAxes={lvlhActive ? lvlhAxes : null}
                    textureRevision={textureRevision}
                    textureBaseUrl={textureBaseUrl}
                    bodyDefinitions={bodyDefinitions}
                  />
                )}
              {pos && !isCenteredSat && kind.type === "satellite" && (
                <Satellite
                  position={pos}
                  scaleRadius={trailScale}
                  color={color}
                  referenceFrame={referenceFrame}
                  epochJd={epochJd ?? undefined}
                  sceneTime={simTime}
                  satId={satId}
                  satName={satelliteNames?.get(satId)}
                  model={satelliteModels?.get(satId)}
                  modelClipProgress={satelliteClipProgress?.get(satId)}
                  originPosition={lvlhActive ? originPosition : null}
                  lvlhAxes={lvlhActive ? lvlhAxes : null}
                  markerShape={resolveMarkerShape({
                    override: satelliteShapes?.get(satId),
                    simShape: satelliteSimShapes?.get(satId),
                    globalDefault: defaultMarkerShape,
                    // See above: the shape follows the usable attitude, and a
                    // refused one takes the sphere whatever was requested. One
                    // resolved state answers both, so they cannot disagree.
                    hasAttitude: attitude.kind === "usable",
                    attitudeRefused: attitude.kind === "refused",
                  })}
                  attitude={attitude}
                />
              )}
            </group>
          );
        })}
      </SmoothOriginGroup>

      {/* Reference axes: full ECI axes for body-centered, small LVLH reference for satellite-centered */}
      {axes && <axesHelper args={[isSatCentered ? 0.015 : 2]} />}
    </>
  );
}
