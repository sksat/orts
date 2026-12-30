import type { ReactNode } from "react";
import type { ServerState } from "../sources/eventDispatcher.js";
import controlStyles from "../styles/controls.module.css";
import styles from "./StatusBar.module.css";

interface StatusBarProps {
  /** The switch between the views, which leads the bar. */
  viewSelector: ReactNode;
  // Connection
  isConnected: boolean;
  /** The viewer is redialling a server it was connected to: retry now, or cancel. */
  isReconnecting: boolean;
  serverState: ServerState;
  wsUrl: string;
  onWsUrlChange: (url: string) => void;
  onConnect: () => void;
  onDisconnect: () => void;
  // Sim control
  onPause: () => void;
  onResume: () => void;
  onTerminate: () => void;
  // Actions
  onLoadFileClick: () => void;
  onOpenSimConfig: () => void;
}

export function StatusBar({
  viewSelector,
  isConnected,
  isReconnecting,
  serverState,
  wsUrl,
  onWsUrlChange,
  onConnect,
  onDisconnect,
  onPause,
  onResume,
  onTerminate,
  onLoadFileClick,
  onOpenSimConfig,
}: StatusBarProps) {
  const statusLabel = isConnected
    ? serverState === "idle"
      ? "Connected (Idle)"
      : serverState === "paused"
        ? "Connected (Paused)"
        : "Connected"
    : isReconnecting
      ? "Reconnecting…"
      : "Disconnected";

  return (
    <div className={styles.statusBar} data-testid="ui-overlay">
      <div className={`${controlStyles.surface} ${styles.group}`}>
        {viewSelector}
        <span className={styles.status}>
          <span
            className={`${styles.statusDot} ${isConnected ? styles.connected : styles.disconnected}`}
          />
          <span data-testid="ws-status-text">{statusLabel}</span>
        </span>

        {isConnected ? (
          <button
            type="button"
            className={controlStyles.button}
            data-testid="ws-disconnect-btn"
            onClick={onDisconnect}
          >
            Disconnect
          </button>
        ) : (
          <>
            <input
              type="text"
              className={styles.wsUrlInput}
              data-testid="ws-url-input"
              aria-label="Server URL"
              value={wsUrl}
              onChange={(e) => onWsUrlChange(e.target.value)}
              placeholder="ws://localhost:9001/ws"
            />
            <button
              type="button"
              className={`${controlStyles.button} ${controlStyles.primary}`}
              data-testid="ws-connect-btn"
              onClick={onConnect}
            >
              {isReconnecting ? "Retry now" : "Connect"}
            </button>
            {isReconnecting && (
              <button
                type="button"
                className={controlStyles.button}
                data-testid="ws-disconnect-btn"
                onClick={onDisconnect}
              >
                Cancel
              </button>
            )}
          </>
        )}
      </div>

      <div className={`${controlStyles.surface} ${styles.group}`}>
        {isConnected && (serverState === "running" || serverState === "paused") && (
          <>
            {serverState === "running" ? (
              <button
                type="button"
                className={controlStyles.button}
                data-testid="sim-pause-btn"
                onClick={onPause}
              >
                Pause simulation
              </button>
            ) : (
              <button
                type="button"
                className={controlStyles.button}
                data-testid="sim-resume-btn"
                onClick={onResume}
              >
                Resume simulation
              </button>
            )}
            <button
              type="button"
              className={controlStyles.button}
              data-testid="sim-terminate-btn"
              onClick={onTerminate}
            >
              Stop simulation
            </button>
          </>
        )}

        {isConnected && serverState === "idle" && (
          <button
            type="button"
            className={`${controlStyles.button} ${controlStyles.primary}`}
            data-testid="sim-configure-btn"
            onClick={(e) => {
              // The dialog returns focus to what had it when it opened, and in
              // Safari a click does not give it to the button.
              e.currentTarget.focus();
              onOpenSimConfig();
            }}
          >
            Configure simulation
          </button>
        )}

        <button type="button" className={controlStyles.button} onClick={onLoadFileClick}>
          Open file
        </button>
      </div>
    </div>
  );
}
