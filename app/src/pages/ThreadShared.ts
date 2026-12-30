// What the list of threads and the open thread share: the shapes of what they read, the queues, the order the threads
// are listed in, and which are being closed.

import { useSyncExternalStore } from "react";
import type { TypeInfo } from "../api";
import { isRecordRef, label } from "../format";
import { k, t } from "../i18n";
import { watchers } from "../store";
import type { Run } from "../components/Runs";

/** The standard `Threadable` states, as the queues a person works through. Any other value reads as the model wrote it. */
export const QUEUES: Record<string, string> = { waiting_on_us: k("Needs reply"), waiting_on_them: k("Waiting"), closed: k("Done#thread") };

/** The state a thread is in once nothing more is needed. */
export const CLOSED = "closed";

export type Fields = Record<string, unknown>;

export type Mailbox = { address: string; kind: string; mine?: boolean; level?: string; threads?: number };

export type File = { name: string; type?: string; size?: number; document?: string | null };

export type Message = {
  id: number;
  direction: "in" | "out" | string;
  at?: string | null;
  from?: unknown;
  to?: unknown;
  cc?: unknown;
  subject?: unknown;
  text?: unknown;
  html?: unknown;
  attachments?: number;
  files?: File[];
  trackers?: number;
  remote_images?: number;
  images_shown?: boolean;
  warnings?: string[];
};

export type ThreadRead = { object: string; title: unknown; /** Its state, label and links, and the mailbox it came to. */ fields?: Fields; mailbox?: string | null; messages: Message[]; more?: boolean; warned?: boolean; drafts?: Run[]; proposed?: Run[] };

export type Fact = { id: number; withheld?: true; shown?: string; field?: string | null; about?: { object: string; title: unknown } | null; tool?: string };

export type Mode = "new" | "reply" | "all" | "forward" | "edit";

/** A record a link field holds, written Type/id, if the reader may see it. */
export function linkedObject(v: unknown): string | undefined {
  if (typeof v === "string" && isRecordRef(v)) return v;
  if (v && typeof v === "object" && typeof (v as { object?: unknown }).object === "string") return (v as { object: string }).object;
  return undefined;
}

export const runId = (r: Run) => r.run ?? (r as unknown as { id: number }).id;

/** The queue a state is, in words. */
export function queueName(state: string): string {
  return QUEUES[state] ? t(QUEUES[state]) : label(state);
}

/** The type's one links, which a thread is linked to records by. */
export function oneLinks(type: TypeInfo): string[] {
  return type.members.filter((m) => m.kind === "link" && m.cardinality !== "many").map((m) => m.name);
}

let order: string[] = [];

/** The threads the list shows, in its order, a page of them starting at `from`. */
export function keepOrder(objects: string[], from: number) {
  order = [...order.slice(0, from), ...objects];
}

/** The thread listed `by` after this one, or before it, if there is one. */
export function listedFrom(object: string, by: number): string | undefined {
  const at = order.indexOf(object);
  return at < 0 ? undefined : order[at + by];
}

// A thread closed here waits out its countdown, when it can still be stopped. It's done to whoever closed it at once.
const closing = new Set<string>();
let round = 0;
const { tell, subscribe } = watchers();

export const isClosing = (object: string) => closing.has(object);

export function setClosing(object: string, on: boolean) {
  if (on) closing.add(object);
  else closing.delete(object);
  round += 1;
  tell();
}

/** Changes whenever a thread starts or stops being closed. */
export const useClosing = () => useSyncExternalStore(subscribe, () => round);
