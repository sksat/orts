/**
 * The joints and the mechanisms of a recording, as `orts run` writes them to a CSV or
 * an `.rrd`: the angle of each joint in a column named `joint.<name>.rotation_rad`, and
 * whether each mechanism has failed in `mechanism.<name>.faulted`.
 */

/**
 * The name the configuration gives, from the `<name>` of a column: the recorder writes
 * a byte that is not a letter, a digit or `_` as `_x` and two hexadecimal digits, and
 * an empty name as `_`
 * (`encoded` in `orts/src/record/components.rs`).
 */
export function recordedName(column: string): string {
  if (column === "_") return "";
  try {
    return decodeURIComponent(column.replace(/_x([0-9A-F]{2})/g, "%$1"));
  } catch {
    // Not one that the recorder wrote.
    return column;
  }
}
