export type PanelLoad = { 
/**
 * The panel, counted from 0 in the order the simulation holds them. A
 * two-sided `[[satellites.panels]]` entry is two of them, front then back.
 */
panel: number, 
/**
 * Where the force acts, from the centre of mass [m]: the centroid of the
 * exposed part of the panel.
 */
point_body_m: [number, number, number], 
/**
 * Force on the satellite [N].
 */
force_body_n: [number, number, number], };
