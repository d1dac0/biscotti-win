export type Theme = "light" | "dark";

/**
 * `?theme=dark|light` pins the theme (used for screenshots). Without it the
 * app follows the system preference, like the macOS app.
 */
export function forcedTheme(): Theme | null {
  if (typeof window === "undefined") return null;
  const value = new URLSearchParams(window.location.search).get("theme");
  return value === "dark" || value === "light" ? value : null;
}

export function systemTheme(): Theme {
  if (typeof window === "undefined") return "light";
  return window.matchMedia("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

export function applyTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme;
}
