// What an app's Overview tab works out from its widgets' reads before it draws them: how long its period is, which
// bar goes with which when one measure is compared with another, and where a number's records open.

import { setHref } from "./listquery";
import type { Cell, Group } from "./components/AnalysisCharts";

// As the analysis charts key and measure them, without the screen they draw on.
const keyOf = (group: unknown) => JSON.stringify(group ?? null);
const numberOf = (value: unknown): number | undefined =>
  typeof value === "number" ? value : value && typeof value === "object" && "amount" in value ? Number((value as { amount: unknown }).amount) : undefined;

/** How many months a period such as `12m` is. */
export const months = (period: string) => Number(period.replace(/m$/, "")) || 12;

/** One bar: a group's value, the value it's compared with, if any, both as a share of the widest, and whether it's past
 * what it's compared with, as hours logged past the hours budgeted. */
export type BarRow = { key: string; group: Group; now: Cell; plan?: Cell; width: number; planWidth?: number; over: boolean };

/** The bars of a breakdown, highest first as it came, at most `most` of them, each with the group of the compared
 * measure that has the same value. */
export function barRows(groups: Group[], compared: Group[] = [], most = 8): BarRow[] {
  const other = new Map(compared.map((g) => [keyOf(g.group), g.now]));
  const shown = groups.slice(0, most);
  const widest = Math.max(1, ...shown.flatMap((g) => [numberOf(g.now.value) ?? 0, numberOf(other.get(keyOf(g.group))?.value) ?? 0]));
  const share = (v: unknown) => Math.max(((numberOf(v) ?? 0) / widest) * 100, 1);
  return shown.map((g) => {
    const key = keyOf(g.group);
    const plan = other.get(key);
    const [a, b] = [numberOf(g.now.value), numberOf(plan?.value)];
    return { key, group: g, now: g.now, plan, width: share(g.now.value), planWidth: plan ? share(plan.value) : undefined, over: a !== undefined && b !== undefined && a > b };
  });
}

/** Where a number's, bar's or point's records open: the set in Explore, as an app's overview carried it there. A set
 * with no condition is the type's records the reader may read. */
export const setLink = (type: string, set: string | null | undefined) => setHref({ type, filter: set ?? undefined }, { space: "apps" });

/** A filter on an Overview tab: a type's path and a value of it, as the engine checks it, and the words its pill
 * shows. The engine writes the condition, so nothing here does. */
export type OverviewFilter = { type: string; path: string; value: string | number | boolean | null; label: string };

const sameFilter = (a: OverviewFilter, b: OverviewFilter) => a.type === b.type && a.path === b.path && a.value === b.value;

/** The filter a bar of a breakdown stands for, or none when its group can't be one, such as a withheld group or money. */
export function barFilter(type: string | undefined, by: string | undefined, group: unknown, label: string): OverviewFilter | undefined {
  if (!type || !by) return undefined;
  if (group !== null && !["string", "number", "boolean"].includes(typeof group)) return undefined;
  return { type, path: by, value: group as OverviewFilter["value"], label };
}

/** The filters with this one taken off if it was on, or put on if it wasn't. */
export const toggled = (filters: OverviewFilter[], filter: OverviewFilter): OverviewFilter[] =>
  filters.some((f) => sameFilter(f, filter)) ? filters.filter((f) => !sameFilter(f, filter)) : [...filters, filter];

/** The filters picked on a breakdown: those on its type and the path it's broken down by. Its bars show which. */
export const pickedOn = (filters: OverviewFilter[], type: string | undefined, by: string | undefined) => filters.filter((f) => f.type === type && f.path === by);

/** Whether a bar is one of those picked. */
export const isPicked = (picked: OverviewFilter[], group: unknown) => picked.some((f) => f.value === group);

/** The filters as the engine takes them. */
export const filterArgs = (filters: OverviewFilter[]) => filters.map(({ type, path, value }) => ({ type, path, value }));
