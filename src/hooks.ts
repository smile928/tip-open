import { useEffect, useState } from "react";
import { currentWindowLabel, isTauri } from "./api";
import { parseWindowKind, type WindowKind } from "./defaults";

export function useWindowKind(): WindowKind | null {
  const [kind, setKind] = useState<WindowKind | null>(null);

  useEffect(() => {
    const label = currentWindowLabel();
    const fromShell = parseWindowKind(label);
    if (isTauri() && fromShell) {
      setKind(fromShell);
      return;
    }

    const read = () =>
      parseWindowKind(new URLSearchParams(window.location.search).get("window")) ??
      "translate";
    setKind(read());
    const onPop = () => setKind(read());
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, []);

  return kind;
}
