/**
 * 外观: dark (default) or light, from Settings. The choice is set as
 * `data-theme` on <html> and cached so a new window paints the right theme
 * before its config arrives.
 */
import { useEffect, useState } from "react";

export type Theme = "dark" | "light";

const CACHE_KEY = "tip.theme";

export function cachedTheme(): Theme {
  try {
    return localStorage.getItem(CACHE_KEY) === "light" ? "light" : "dark";
  } catch {
    return "dark";
  }
}

export function applyTheme(value: string): void {
  const theme: Theme = value === "light" ? "light" : "dark";
  if (document.documentElement.dataset.theme !== theme) {
    document.documentElement.dataset.theme = theme;
    window.dispatchEvent(new CustomEvent<Theme>("tip:theme", { detail: theme }));
  }
  try {
    localStorage.setItem(CACHE_KEY, theme);
  } catch {
    // The cache only saves a flash on the next window.
  }
}

export function useTheme(): Theme {
  const [theme, setTheme] = useState<Theme>(() =>
    document.documentElement.dataset.theme === "light" ? "light" : "dark",
  );
  useEffect(() => {
    const onTheme = (event: Event) => setTheme((event as CustomEvent<Theme>).detail);
    window.addEventListener("tip:theme", onTheme);
    return () => window.removeEventListener("tip:theme", onTheme);
  }, []);
  return theme;
}
