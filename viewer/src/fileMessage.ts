const MAX_NAME_LENGTH = 40;

/** A file's name, with the middle of a long one left out: both ends tell files apart. */
export function shortFileName(name: string): string {
  const chars = [...name];
  if (chars.length <= MAX_NAME_LENGTH) return name;
  const tail = 15;
  const head = MAX_NAME_LENGTH - tail - 1;
  return `${chars.slice(0, head).join("")}…${chars.slice(-tail).join("")}`;
}

/** Why a file did not load, naming the file once: some of the reasons start with its name. */
export function loadFailureMessage(name: string, reason: string): string {
  const own = `${name}: `;
  const rest = reason.startsWith(own) ? reason.slice(own.length) : reason;
  const short = shortFileName(name);
  return `Failed to load ${short}: ${rest.split(name).join(short)}`;
}
