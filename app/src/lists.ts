// How a person likes their lists, kept on this device: how tall the rows are, and which columns each type shows.

import { useSyncExternalStore } from "react";
import { watchers } from "./store";

export type Density = "compact" | "normal" | "spacious";
/** How tall a row is, which a list reckons with to draw only the rows in sight. `--line-list` in system.css is the same. */
export const ROW_HEIGHT: Record<Density, number> = { compact: 24, normal: 32, spacious: 40 };

const DENSITY = "sepia.density";
const COLUMNS = "sepia.list.columns";
const BARE = "sepia.list.bare";
const { tell, subscribe } = watchers();

function read(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function keep(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // A browser that keeps nothing shows every list the first way.
  }
  tell();
}

/** Keeps one type's columns under `key`, or forgets them. */
function keepOf(key: string, type: string, columns: string[] | undefined) {
  const others = Object.entries(byType(key)).filter(([name]) => name !== type);
  keep(key, JSON.stringify(Object.fromEntries(columns ? [...others, [type, columns]] : others)));
}

/** Columns by the name of their type, as `key` keeps them. */
function byType(key: string): Record<string, string[]> {
  try {
    return JSON.parse(read(key) ?? "{}") as Record<string, string[]>;
  } catch {
    return {};
  }
}

function density(): Density {
  const kept = read(DENSITY);
  return kept === "compact" || kept === "spacious" ? kept : "normal";
}

/** Puts the rows' height on the page before anything is drawn. */
export function startDensity() {
  document.documentElement.dataset.density = density();
}

export function setDensity(next: Density) {
  keep(DENSITY, next);
  startDensity();
}

export const useDensity = (): Density => useSyncExternalStore(subscribe, density);

/** The columns someone picked for a type's list, or none to have its first ones again. */
export function keepColumns(type: string, columns: string[] | undefined) {
  keepOf(COLUMNS, type, columns?.length ? columns : undefined);
}

/** The columns none of a type's records fill, which its list leaves out until someone picks them. */
export function keepBare(type: string, columns: string[]) {
  if (byType(BARE)[type]?.join("|") !== columns.join("|")) keepOf(BARE, type, columns);
}

// Each is one string, so a list is only drawn again when its own columns change.
const columnsOf = (key: string, type: string) => (byType(key)[type] ?? []).join("|");
const split = (said: string) => (said ? said.split("|") : []);
export const useKeptColumns = (type: string): string[] => split(useSyncExternalStore(subscribe, () => columnsOf(COLUMNS, type)));
export const useBare = (type: string): string[] => split(useSyncExternalStore(subscribe, () => columnsOf(BARE, type)));
/** Whether it's known which of a type's columns are empty. */
export const useLooked = (type: string): boolean => useSyncExternalStore(subscribe, () => type in byType(BARE));
