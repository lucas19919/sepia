// Light or dark: as the person chose on this device, or as the device is. It's on the page before anything is drawn.

import { useSyncExternalStore } from "react";
import { watchers } from "./store";

export type Theme = "system" | "light" | "dark";

const KEPT = "sepia.theme";
const night = typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : undefined;
const { tell, subscribe } = watchers();

export function theme(): Theme {
  try {
    const kept = window.localStorage.getItem(KEPT);
    return kept === "light" || kept === "dark" ? kept : "system";
  } catch {
    return "system";
  }
}

function show() {
  const chosen = theme();
  const root = document.documentElement;
  root.dataset.theme = chosen === "system" ? (night?.matches ? "dark" : "light") : chosen;
  // What the browser draws around the page, such as a phone's clock, is the frame's colour.
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content", getComputedStyle(root).getPropertyValue("--frame").trim());
}

/** Shows the theme, and keeps up when the device goes from light to dark. */
export function startTheme() {
  show();
  night?.addEventListener("change", show);
}

export function setTheme(next: Theme) {
  try {
    if (next === "system") window.localStorage.removeItem(KEPT);
    else window.localStorage.setItem(KEPT, next);
  } catch {
    // A browser that keeps nothing goes by the device.
  }
  show();
  tell();
}

export const useTheme = (): Theme => useSyncExternalStore(subscribe, theme);
