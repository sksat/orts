import type { CSSProperties } from "react";
import type { ModelCredit } from "../satelliteModels.js";

const TEXT: CSSProperties = {
  padding: "2px 6px",
  borderRadius: 3,
  background: "rgba(0, 0, 0, 0.55)",
  color: "#c8c8c8",
  font: "11px/1.4 system-ui, sans-serif",
  pointerEvents: "auto",
};

/**
 * Names the 3D models being drawn and who made them, each with a link to the page
 * that distributes it. Styled inline, since the library ships no stylesheet.
 */
export function ModelCredits({
  credits,
  style,
}: {
  credits: readonly ModelCredit[];
  style?: CSSProperties;
}) {
  if (credits.length === 0) return null;
  return (
    <div data-testid="model-credits" style={{ ...TEXT, ...style }}>
      {credits.length === 1 ? "3D model: " : "3D models: "}
      {credits.map(({ name, credit, url }, i) => (
        <span key={url}>
          {i > 0 && ", "}
          <a href={url} target="_blank" rel="noreferrer" style={{ color: "inherit" }}>
            {name}
          </a>{" "}
          ({credit})
        </span>
      ))}
    </div>
  );
}
