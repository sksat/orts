import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import type { ModelCredit } from "./satelliteModels.js";

type Register = (credit: ModelCredit) => () => void;

const RegisterCredit = createContext<Register | null>(null);

/** Called with the credits of the models being drawn, each model once. */
export type ModelCreditsListener = (credits: readonly ModelCredit[]) => void;

/**
 * Collects the credits of the models drawn inside it. `onChange` gets the list on
 * mount and whenever it changes, and is not called on unmount: a canvas tears its
 * scene down some time after React removes it, when another may have reported.
 */
export function ModelCreditScope({
  onChange,
  children,
}: {
  onChange?: ModelCreditsListener | undefined;
  children: ReactNode;
}) {
  const [credits, setCredits] = useState<readonly ModelCredit[]>([]);
  // One entry per model on screen, so that one of two satellites sharing a model
  // can leave without taking its credit along.
  const drawn = useRef<ModelCredit[]>([]);
  const register = useCallback<Register>((credit) => {
    const publish = () => {
      setCredits([...new Map(drawn.current.map((c) => [c.url, c])).values()]);
    };
    drawn.current = [...drawn.current, credit];
    publish();
    return () => {
      const at = drawn.current.indexOf(credit);
      drawn.current = drawn.current.filter((_, i) => i !== at);
      publish();
    };
  }, []);

  const latest = useRef(onChange);
  useEffect(() => {
    latest.current = onChange;
  });
  const listening = onChange != null;
  useEffect(() => {
    if (listening) latest.current?.(credits);
  }, [credits, listening]);

  return <RegisterCredit.Provider value={register}>{children}</RegisterCredit.Provider>;
}

/** Reports a model's credit for as long as the calling component is mounted. */
export function useDrawnModelCredit(credit: ModelCredit | undefined): void {
  const register = useContext(RegisterCredit);
  // By value: a caller's model is resolved again on every render.
  const { name, credit: by, url } = credit ?? {};
  useEffect(() => {
    if (name == null || by == null || url == null) return;
    return register?.({ name, credit: by, url });
  }, [register, name, by, url]);
}
