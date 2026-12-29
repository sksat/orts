import { type ReactNode, useEffect, useRef } from "react";
import type { OverlayPanelId } from "../panelState.js";
import controlStyles from "../styles/controls.module.css";
import styles from "./OverlayPanels.module.css";

export interface OverlayPanel {
  id: OverlayPanelId;
  /** What the panel is, for its accessible name. */
  name: string;
  /**
   * The button's text, when it says more than the name: what the scene is
   * centred on and the axes it is drawn in. A long centre is cut short, and the
   * axes stay readable.
   */
  summary?: { centre?: string; axes: string };
  content: ReactNode;
  /**
   * Nothing in the content takes focus, so the panel does: it is what a keyboard
   * scrolls it by.
   */
  textOnly?: boolean;
}

interface OverlayPanelsProps {
  panels: readonly OverlayPanel[];
  open: OverlayPanelId | null;
  onToggle: (id: OverlayPanelId) => void;
  /** Shown below the panels, and scrolled with them, whichever is open. */
  children?: ReactNode;
}

/**
 * The buttons at the left of the scene and the panel each one opens.
 *
 * A panel stays open while the reader works the scene, because what its controls
 * change is drawn there. It closes from its button, from another panel's button,
 * or with Escape, which returns focus to the button that opened it.
 *
 * A closed panel stays in the document, hidden, so its controls keep their state.
 */
export function OverlayPanels({ panels, open, onToggle, children }: OverlayPanelsProps) {
  const buttons = useRef(new Map<OverlayPanelId, HTMLButtonElement>());

  useEffect(() => {
    if (open == null) return;
    // On the window: after a drag on the scene, focus is not inside the panel.
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      // A dialog over the panels takes the key first.
      if (document.querySelector("dialog[open]")) return;
      onToggle(open);
      buttons.current.get(open)?.focus();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onToggle]);

  return (
    <div className={styles.column}>
      <div className={styles.buttons}>
        {panels.map(({ id, name, summary }) => (
          <button
            key={id}
            ref={(el) => {
              if (el) buttons.current.set(id, el);
              else buttons.current.delete(id);
            }}
            type="button"
            className={`${controlStyles.button} ${styles.opener}`}
            data-testid={`panel-${id}-btn`}
            aria-expanded={open === id}
            aria-controls={`panel-${id}`}
            aria-label={
              summary && `${name}: ${summary.centre ? `${summary.centre}, ` : ""}${summary.axes}`
            }
            onClick={() => onToggle(id)}
          >
            {summary ? (
              <span className={styles.summary}>
                {summary.centre && <span className={styles.centre}>{summary.centre}</span>}
                <span className={styles.axes} data-testid={`panel-${id}-axes`}>
                  {summary.centre && ", "}
                  {summary.axes}
                </span>
              </span>
            ) : (
              name
            )}
            <span className={styles.caret} aria-hidden="true" />
          </button>
        ))}
      </div>
      {panels.map(({ id, name, content, textOnly }) => (
        <section
          key={id}
          id={`panel-${id}`}
          className={styles.panel}
          aria-label={name}
          hidden={open !== id}
          tabIndex={textOnly ? 0 : undefined}
        >
          {content}
        </section>
      ))}
      {children}
    </div>
  );
}
