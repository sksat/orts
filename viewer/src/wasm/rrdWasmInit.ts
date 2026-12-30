/**
 * RRD WASM module loader.
 *
 * Lazily loads the rrd-wasm WASM module and exposes a typed parse function.
 * Follows the same pattern as arikaInit.ts.
 */

import type { PanelForce } from "../surfaceForces.js";

export interface RrdMetadata {
  epoch_jd: number | null;
  mu: number | null;
  body_radius: number | null;
  body_name: string | null;
  altitude: number | null;
  period: number | null;
  /** The inertial frame of the states; `null` for a recording written before
   * it was recorded (`simple-eci`). The wasm decoder refuses any other frame,
   * so a decoded recording is always one the viewer can draw. */
  frame?: string | null;
  /** The satellites' panels, in the JSON the recorder wrote. */
  panels?: string | null;
}

/** The force of one model at one sample [N], in body axes. */
export interface RrdModelForce {
  /** The model's name as its columns spell it. */
  model: string;
  force: [number, number, number];
  /** The force on each panel that has one, where the recording has them. */
  panels: PanelForce[];
}

/** The angle of one joint at one sample. */
export interface RrdJoint {
  /** The joint's name as its column spells it. */
  column: string;
  rotation_rad: number;
}

/** Whether one mechanism has failed at one sample. */
export interface RrdMechanism {
  /** The mechanism's name as its column spells it. */
  column: string;
  faulted: boolean;
}

export interface RrdRow {
  t: number;
  x: number;
  y: number;
  z: number;
  vx: number;
  vy: number;
  vz: number;
  entity_path: string | null;
  quaternion: [number, number, number, number] | null;
  angular_velocity: [number, number, number] | null;
  /** Body-frame disturbance torque per model [N·m], for the models the charts
   * know. One triple or nothing: the decoder reports a torque only where all
   * three axes were logged. */
  torque_gravity_gradient: [number, number, number] | null;
  torque_panel_srp: [number, number, number] | null;
  torque_panel_drag: [number, number, number] | null;
  /** The models with all three axes at this sample. */
  forces: RrdModelForce[];
  /** The joints and the mechanisms that have a value at this sample. */
  joints: RrdJoint[];
  mechanisms: RrdMechanism[];
}

export interface ParsedRrd {
  metadata: RrdMetadata;
  rows: RrdRow[];
}

type ParseRrdFn = (bytes: Uint8Array) => ParsedRrd;

let initialized = false;
let initPromise: Promise<void> | undefined;
let wasmParseRrd: ParseRrdFn | undefined;

/** Initialize the rrd-wasm WASM module. Safe to call multiple times. */
export function initRrdWasm(): Promise<void> {
  if (initialized) return Promise.resolve();
  if (initPromise) return initPromise;

  const p: Promise<void> = import("./rrd-wasm/rrd_wasm.js").then(async (mod) => {
    await mod.default();
    wasmParseRrd = mod.parse_rrd as ParseRrdFn;
    initialized = true;
  });
  initPromise = p;
  return p;
}

/** Whether the WASM module is loaded and ready. */
export function isRrdWasmReady(): boolean {
  return initialized;
}

/** Parse an RRD file from bytes. Must call initRrdWasm() first. */
export function parseRrd(bytes: Uint8Array): ParsedRrd {
  return wasmParseRrd!(bytes);
}
