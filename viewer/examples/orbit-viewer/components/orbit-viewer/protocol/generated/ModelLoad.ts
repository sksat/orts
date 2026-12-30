import type { PanelLoad } from "./PanelLoad";

/**
 * What one model does to a satellite with an attitude, in its body frame.
 *
 * A list rather than a map keyed by name, because
 * [`Model::name`](orts::model::Model::name) is not unique: two models of one
 * spacecraft can answer the same name, and a map would keep whichever came
 * last. The order is the order the models are evaluated in.
 */
export type ModelLoad = { 
/**
 * The model's own name, as `Model::name` gives it.
 *
 * Which model produced a load is the thing a reader of a torque is
 * checking; `force` is the name the physical force goes by.
 */
model: string, 
/**
 * The force this model computes, by the name `accelerations` has it under:
 * `"drag"` for `panel_drag`.
 */
force: string, 
/**
 * Force on the satellite [N].
 */
force_body_n: [number, number, number], 
/**
 * Torque about the centre of mass [N·m].
 */
torque_body_nm: [number, number, number], 
/**
 * The force on each panel that has one, for a model that sums over the
 * satellite's panels. They add up to `force_body_n`. Omitted from the wire
 * when there are none.
 */
panels?: Array<PanelLoad>, };
