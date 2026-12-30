import { useEffect, useRef } from "react";
import type { Pacing } from "../protocol/generated/Pacing.js";
import type { SimConfig } from "../protocol/generated/SimConfig.js";
import { SimConfigForm } from "./SimConfigForm.js";
import styles from "./SimConfigModal.module.css";

interface SimConfigModalProps {
  isOpen: boolean;
  onStart: (config: SimConfig, pacing?: Pacing) => void;
  /** The central body the form opens with. */
  initialBody: string;
  /** The server's default pacing, or null while it is not known. */
  serverDefaultPacing: Pacing | null;
  onClose: () => void;
}

export function SimConfigModal({
  isOpen,
  onStart,
  initialBody,
  serverDefaultPacing,
  onClose,
}: SimConfigModalProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  // `showModal` is what makes it modal: focus stays inside and Escape closes it.
  useEffect(() => {
    if (isOpen) dialogRef.current?.showModal();
  }, [isOpen]);

  if (!isOpen) return null;

  // Closed by the element, which returns focus to the button that opened it and
  // then reports the close; unmounting it alone would drop the focus.
  const close = () => dialogRef.current?.close();

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: Escape closes the dialog from the keyboard
    <dialog
      ref={dialogRef}
      className={styles.modal}
      aria-label="Configure simulation"
      onClose={onClose}
      // The backdrop belongs to the dialog element, and the form fills the rest.
      onClick={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <SimConfigForm
        onStart={onStart}
        onCancel={close}
        initialBody={initialBody}
        serverDefaultPacing={serverDefaultPacing}
      />
    </dialog>
  );
}
