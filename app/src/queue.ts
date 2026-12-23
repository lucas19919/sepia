// A queue: a table's records worked one after another in the side sheet, as a list of calls is. Starting it, or
// opening any record of a table with `queue_mode`, keeps the records the table lists, in its order, at the reader's
// clearance: they're read through `query` like the table, so one the reader may not read is neither in it nor counted.
// The sheet then steps through them with Previous and Next, and logging a call stays on the record until
// Next. Nothing here knows what a record is or what a call means: the property to call and the action that logs
// one come from the app's app.yaml.

import { useSyncExternalStore } from "react";
import type { QueueMode, QuickField } from "./apps";
import { openSheet, swapSheet } from "./router";

/** The queue being worked: whose records, in the table's order, how many the reader may see, and what the app says
 * a record in it offers. */
export type Queue = { type: string; objects: string[]; total: number; mode: QueueMode; quick: QuickField[] };

let current: Queue | undefined;
// Counts the changes made from the queue, so the table under the sheet reads its records again.
let round = 0;
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((listener) => listener());
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};

/** Starts working a queue at one of its records, opening it in the side sheet. */
export function startQueue(queue: Queue, object: string) {
  current = queue;
  tell();
  openSheet(object);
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
