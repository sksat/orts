export type EntityKind =
  | { type: "satellite" }
  | { type: "celestialBody"; bodyId: string }
  | { type: "trajectory" };

export function entityKind(id: string): EntityKind {
  const [root, world, group, name] = id.split("/");
  if (root !== "" || world !== "world") return { type: "satellite" };
  if (group === "sat" && name) return { type: "satellite" };
  if (group === "celestial_body" && name) return { type: "celestialBody", bodyId: name };
  return { type: "trajectory" };
}

export function isSatellite(id: string): boolean {
  return entityKind(id).type === "satellite";
}

/** The body an entity is, or null when it is not a celestial body. */
export function celestialBodyId(id: string): string | null {
  const kind = entityKind(id);
  return kind.type === "celestialBody" ? kind.bodyId : null;
}
