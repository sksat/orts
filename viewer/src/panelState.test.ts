import { describe, expect, it } from "vitest";
import { type PanelState, toggleCharts, toggleOverlay, visiblePanels } from "./panelState.js";

const WIDE = { narrow: false, hasRun: true };
const NARROW = { narrow: true, hasRun: true };
const both: PanelState = { overlay: "frame", charts: true };

describe("a wide window", () => {
  it("shows an overlay panel and the charts together", () => {
    expect(visiblePanels(both, WIDE)).toEqual(both);
  });

  it("keeps the charts as they are when an overlay panel opens or closes", () => {
    const opened = toggleOverlay({ overlay: null, charts: true }, "display", WIDE);
    expect(opened).toEqual({ overlay: "display", charts: true });
    expect(toggleOverlay(opened, "display", WIDE)).toEqual({ overlay: null, charts: true });
  });

  it("switches from one overlay panel to another", () => {
    expect(toggleOverlay(both, "run", WIDE)).toEqual({ overlay: "run", charts: true });
  });
});

describe("a narrow window", () => {
  it("shows one panel when it was narrowed with two open", () => {
    expect(visiblePanels(both, NARROW)).toEqual({ overlay: "frame", charts: false });
  });

  it("closes the charts when an overlay panel opens", () => {
    expect(toggleOverlay({ overlay: null, charts: true }, "frame", NARROW)).toEqual({
      overlay: "frame",
      charts: false,
    });
  });

  it("closes the overlay panel when the charts open", () => {
    expect(toggleCharts({ overlay: "frame", charts: false }, NARROW)).toEqual({
      overlay: null,
      charts: true,
    });
  });

  // The state still says the charts are open, and the reader sees them closed:
  // the button has to open them.
  it("opens charts that the narrowing hid", () => {
    expect(toggleCharts(both, NARROW)).toEqual({ overlay: null, charts: true });
  });
});

describe("a run panel whose source went away", () => {
  const open: PanelState = { overlay: "run", charts: true };

  it("leaves a narrow window to the charts", () => {
    expect(visiblePanels(open, { narrow: true, hasRun: false })).toEqual({
      overlay: null,
      charts: true,
    });
  });

  it("does not count as open when another panel's button is pressed", () => {
    expect(toggleOverlay(open, "frame", { narrow: false, hasRun: false })).toEqual({
      overlay: "frame",
      charts: true,
    });
  });
});
