import type { CSSProperties } from "react";
import type { ModelCredit } from "../satelliteModels.js";

// `shadcn add` takes a string literal for class names, dropping repeated words and
// the spaces around it, so no value or text here is one that would change.
const TEXT: CSSProperties = {
  padding: "2px 6px",
  borderRadius: 3,
  background: "#0000008c",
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
      {`3D model${credits.length === 1 ? "" : "s"}: `}
      {credits.map(({ name, credit, url }, i) => (
        <span key={url}>
          <a href={url} target="_blank" rel="noreferrer" style={{ color: "inherit" }}>
            {name}
          </a>
          {` (${credit})${i < credits.length - 1 ? "," : ""} `}
        </span>
      ))}
    </div>
  );
}
