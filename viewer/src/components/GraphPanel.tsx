import { type ChartDataMap, type TimeRange, TimeSeriesChart } from "@sksat/uneri";
import { memo, useMemo } from "react";
import type { MultiChartDataMap, MultiSeriesData } from "../hooks/buildMultiChartData.js";
import controlStyles from "../styles/controls.module.css";
import type { TimeInterval } from "../utils/zoomData.js";
import { ACCEL_CHART_DEFS, isAccelChartActive } from "./accelCharts.js";
import styles from "./GraphPanel.module.css";
import { SegmentedToggle } from "./SegmentedToggle.js";
import { buildTorqueChartData, isTorqueChartActive, TORQUE_CHART_DEFS } from "./torqueCharts.js";

/** The time ranges on offer, by the label that identifies each. */
const TIME_RANGES = { All: null, "5 min": 300, "30 min": 1800, "1 h": 3600 } as const;
type TimeRangeLabel = keyof typeof TIME_RANGES;
const TIME_RANGE_LABELS = Object.keys(TIME_RANGES) as TimeRangeLabel[];
const TIME_RANGE_OPTIONS = TIME_RANGE_LABELS.map((label) => ({ value: label, label }));

/** Chart definitions: metric name → display config. */
const CHART_DEFS: { metric: string; title: string; yLabel: string; color: string }[] = [
  { metric: "altitude", title: "Altitude", yLabel: "km", color: "#4af" },
  { metric: "energy", title: "Specific Orbital Energy", yLabel: "km\u00B2/s\u00B2", color: "#f84" },
  { metric: "angular_momentum", title: "Angular Momentum", yLabel: "km\u00B2/s", color: "#8f4" },
  { metric: "velocity", title: "Velocity", yLabel: "km/s", color: "#f4f" },
  { metric: "a", title: "Semi-major Axis", yLabel: "km", color: "#4ff" },
  { metric: "e", title: "Eccentricity", yLabel: "-", color: "#ff4" },
  { metric: "inc_deg", title: "Inclination", yLabel: "deg", color: "#f48" },
  { metric: "raan_deg", title: "RAAN", yLabel: "deg", color: "#84f" },
];

/** Acceleration chart definitions. Shown conditionally based on active perturbations. */

interface GraphPanelProps {
  open: boolean;
  onToggle: () => void;
  /** Single-satellite chart data (replay mode / single sat). */
  chartData?: ChartDataMap | null;
  /** Multi-satellite chart data (comparison mode). */
  multiChartData?: MultiChartDataMap | null;
  isLoading: boolean;
  timeRange: TimeRange;
  onTimeRangeChange: (range: TimeRange) => void;
  /** The interval the charts are zoomed to, or null to show all of their data. */
  zoomRange?: TimeInterval | null;
  /** Called when the user drag-zooms into a time range on any chart. */
  onZoom?: (tMin: number, tMax: number) => void;
  /** Called when the user double-clicks a chart to leave the zoom. */
  onZoomReset?: () => void;
  /** Active perturbation names from SimInfo (union across all satellites). */
  activePerturbations?: string[];
  /** Models whose torque can be charted — see `deriveSimInfo`. */
  activeTorqueModels?: string[];
}

export const GraphPanel = memo(function GraphPanel({
  open,
  onToggle,
  chartData,
  multiChartData,
  isLoading,
  timeRange,
  onTimeRangeChange,
  zoomRange,
  onZoom,
  onZoomReset,
  activePerturbations,
  activeTorqueModels,
}: GraphPanelProps) {
  // Acceleration charts appear once any perturbation is active: gravity and the
  // total then show alongside whichever individual perturbations are on.
  const visibleAccelDefs = useMemo(
    () => ACCEL_CHART_DEFS.filter((def) => isAccelChartActive(def.pertKey, activePerturbations)),
    [activePerturbations],
  );

  const allDefs = useMemo(
    () => [...CHART_DEFS, ...visibleAccelDefs.map((d) => ({ ...d, yLabel: "km/s\u00B2" }))],
    [visibleAccelDefs],
  );

  // A torque chart appears when the run carries that model, and carries its
  // three body-frame components as series: what a torque model gets wrong is
  // the direction, which a magnitude cannot show.
  const visibleTorqueDefs = useMemo(
    () => TORQUE_CHART_DEFS.filter((def) => isTorqueChartActive(def.model, activeTorqueModels)),
    [activeTorqueModels],
  );

  // One `MultiSeriesData` per model. In a fleet the series dimension is
  // already the satellites, so each satellite's axes are labelled with its own
  // name and the legend's isolation (click a series) is how one is read alone.
  const torqueData = useMemo(() => {
    const result: Record<string, MultiSeriesData | null> = {};
    for (const def of visibleTorqueDefs) {
      result[def.model] = buildTorqueChartData(def, chartData, multiChartData);
    }
    return result;
  }, [visibleTorqueDefs, chartData, multiChartData]);

  // Single-series data extraction (for backward compat / single satellite)
  const singleSeriesData = useMemo(() => {
    if (!chartData) return null;
    const result: Record<string, [Float64Array, Float64Array] | null> = {};
    for (const def of allDefs) {
      result[def.metric] = chartData[def.metric]
        ? ([chartData.t, chartData[def.metric]] as [Float64Array, Float64Array])
        : null;
    }
    return result;
  }, [chartData, allDefs]);

  return (
    <div className={`${controlStyles.surface} ${styles.graphPanel} ${open ? styles.open : ""}`}>
      <button
        type="button"
        className={styles.toggle}
        data-testid="charts-toggle"
        aria-expanded={open}
        onClick={onToggle}
      >
        Charts
        <span className={styles.action} aria-hidden="true">
          {open ? "Hide" : "Show"}
        </span>
      </button>
      {open && (
        <div className={styles.content}>
          {isLoading && <div className={styles.loading}>Loading DuckDB...</div>}
          <SegmentedToggle
            value={TIME_RANGE_LABELS.find((label) => TIME_RANGES[label] === timeRange) ?? null}
            options={TIME_RANGE_OPTIONS}
            onChange={(label) => onTimeRangeChange(TIME_RANGES[label])}
          />
          {allDefs.map((def) => (
            <TimeSeriesChart
              key={def.metric}
              title={def.title}
              yLabel={def.yLabel}
              data={multiChartData ? null : (singleSeriesData?.[def.metric] ?? null)}
              multiData={multiChartData?.[def.metric]}
              color={def.color}
              xRange={zoomRange && { min: zoomRange.tMin, max: zoomRange.tMax }}
              onZoom={onZoom}
              onZoomReset={onZoomReset}
            />
          ))}
          {visibleTorqueDefs.map((def) => (
            <TimeSeriesChart
              key={def.model}
              title={def.title}
              yLabel={def.yLabel}
              multiData={torqueData[def.model]}
              xRange={zoomRange && { min: zoomRange.tMin, max: zoomRange.tMax }}
              onZoom={onZoom}
              onZoomReset={onZoomReset}
              // A gap here is a sample with no such model, not a sample that
              // landed between another satellite's: drawing across it would
              // state a torque that was never computed.
              spanGaps={false}
            />
          ))}
        </div>
      )}
    </div>
  );
});
