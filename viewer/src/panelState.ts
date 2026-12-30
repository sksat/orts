/** The panels opened by the buttons at the left of the scene, one at a time. */
export type OverlayPanelId = "frame" | "display" | "run";

/** Which panels the reader has open. */
export interface PanelState {
  overlay: OverlayPanelId | null;
  charts: boolean;
}

/**
 * The window width, in CSS px, up to which one panel is shown at a time: with
 * both columns side by side, the charts would reach the middle of the scene,
 * where the camera looks. The narrow layout in `Hud.module.css` starts at the
 * same width.
 */
export const NARROW_MAX_WIDTH = 900;

/** What the window has to show the panels with. */
export interface PanelRoom {
  /** One panel is shown at a time. */
  narrow: boolean;
  /** A source has said what the run's conditions are. Without them there is no run panel. */
  hasRun: boolean;
}

/**
 * The panels on screen. A window narrowed with both open has room for one, and
 * the overlay panel stays. A run panel whose source went away gives its room back.
 */
export function visiblePanels(state: PanelState, { narrow, hasRun }: PanelRoom): PanelState {
  const overlay = state.overlay === "run" && !hasRun ? null : state.overlay;
  return { overlay, charts: state.charts && !(narrow && overlay != null) };
}

export function toggleOverlay(state: PanelState, id: OverlayPanelId, room: PanelRoom): PanelState {
  const shown = visiblePanels(state, room);
  return visiblePanels({ ...shown, overlay: shown.overlay === id ? null : id }, room);
}

export function toggleCharts(state: PanelState, room: PanelRoom): PanelState {
  const shown = visiblePanels(state, room);
  const charts = !shown.charts;
  return { overlay: room.narrow && charts ? null : shown.overlay, charts };
}
