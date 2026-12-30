export type PanelGeometry = { 
/**
 * Centre of pressure when the whole panel is exposed [m].
 */
center_m: [number, number, number], 
/**
 * Outward unit normal.
 */
normal: [number, number, number], area_m2: number, 
/**
 * The corners in order around the edge [m]. Absent for a panel given by its
 * area alone, whose outline nobody stated.
 */
corners_m?: Array<[number, number, number]>, };
