// A table's records worked one after another in the side sheet, as a list of calls is. The app's app.yaml says which
// property to call and which action logs it.

import { useSyncExternalStore } from "react";
import { tool, type QueryArgs } from "./api";
import type { QueueMode, QuickField } from "./apps";
import { openSheet, swapSheet } from "./router";
import { watchers } from "./store";

/** The queue being worked: whose records, in the table's order, how many the reader may see, and what the app says
 * a record in it offers. */
export type Queue = {
  type: string;
  objects: string[];
  total: number;
  mode: QueueMode;
  quick: QuickField[];
  /** The action the records are in the queue for, which the sheet offers first. */
  featured?: string;
};

/** The most records a queue holds. */
const QUEUED = 500;

let current: Queue | undefined;
// Counts the changes made from the queue, so the table under the sheet reads its records again.
let round = 0;
const { tell, subscribe } = watchers();

/** Starts working a queue at one of its records, opening it in the side sheet. */
function startQueue(queue: Queue, object: string) {
  current = queue;
  tell();
  openSheet(object);
}

/** Starts working the records `query` picks out, in the order a table has them, at `at` or at the first. The record
 * opens at once, and the queue forms around it. */
export async function workThrough(query: QueryArgs, how: Pick<Queue, "mode" | "quick" | "featured">, by?: { by: string; descending: boolean }, at?: string) {
  if (at) openSheet(at);
  const read = (await tool("query", { ...query, fields: by ? [by.by] : [], sort: by?.by, descending: by ? by.descending : undefined, limit: QUEUED }).catch(() => ({ total: 0, records: [] }))) as { total: number; records: { object: string }[] };
  const objects = read.records.map((r) => r.object);
  const first = at ?? objects[0];
  if (first) startQueue({ type: query.type, objects, total: read.total, ...how }, first);
}

/** The queue being worked, if any. */
export function useQueue(): Queue | undefined {
  return useSyncExternalStore(subscribe, () => current);
}

/** Moves the sheet `by` records along the queue, from the one it shows. */
export function stepQueue(from: string, by: number) {
  if (!current) return;
  const at = current.objects.indexOf(from);
  const next = current.objects[at + by];
  if (at >= 0 && next) swapSheet(next);
}

/** Says a record in the queue changed, so whatever lists it reads it again. */
export function queueChanged() {
  round += 1;
  tell();
}

/** How many changes the queue has made, for a table to read again on. */
export function useQueueRound(): number {
  return useSyncExternalStore(subscribe, () => round);
}
