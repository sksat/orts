import { formatAngle } from "../joints.js";
import type { JointState } from "../protocol/generated/JointState.js";
import type { MechanismState } from "../protocol/generated/MechanismState.js";
import styles from "./JointReadout.module.css";

/**
 * The angle of each joint of the spacecraft in view, and the mechanisms that have
 * failed. The model shows a joint too, but only one it has a clip for, and a joint
 * that got stuck looks like one still moving. Nothing without either.
 */
export function JointReadout({
  joints = [],
  mechanisms = [],
}: {
  joints?: readonly JointState[];
  mechanisms?: readonly MechanismState[];
}) {
  const failed = mechanisms.filter(({ faulted }) => faulted);
  if (joints.length === 0 && failed.length === 0) return null;
  return (
    <ul className={styles.readout} aria-label="Joints" data-testid="joints">
      {joints.map(({ name, rotation_rad }) => (
        <li key={`joint ${name}`} className={styles.row} data-testid={`joint-${name}`}>
          <span className={styles.name} title={name}>
            {name}
          </span>
          <span className={styles.angle}>{formatAngle(rotation_rad)}</span>
        </li>
      ))}
      {failed.map(({ name }) => (
        <li
          key={`mechanism ${name}`}
          className={`${styles.row} ${styles.failed}`}
          data-testid={`mechanism-${name}`}
          title={`The mechanism ${name} has failed in the simulation`}
        >
          <span className={styles.name}>
            <span aria-hidden="true">⚠ </span>
            {name}
          </span>
          <span className={styles.outcome}>Failed</span>
        </li>
      ))}
    </ul>
  );
}
