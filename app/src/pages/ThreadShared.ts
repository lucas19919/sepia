// What the thread view's panes share: the shapes of what it reads, the queues, and small helpers.

import type { TypeInfo } from "../api";
import { isRecordRef, label } from "../format";
import { k, t } from "../i18n";
import type { Run } from "../components/Runs";

/** The standard `Threadable` states, as the queues a person works through. Any other value reads as the model wrote it. */
export const QUEUES: Record<string, string> = { waiting_on_us: k("Needs reply"), waiting_on_them: k("Waiting"), closed: k("Done#thread") };

/** The state a thread is in once nothing more is needed. */
export const CLOSED = "closed";

/** The most threads the list reads at once. */
export const MOST = 200;

export type Fields = Record<string, unknown>;

/** A thread as the list shows it. */
export type Row = { object: string; title: unknown; fields: Fields };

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

export type ThreadRead = { object: string; title: unknown; messages: Message[]; more?: boolean; warned?: boolean; drafts?: Run[]; proposed?: Run[] };

export type Fact = { id: number; withheld?: true; shown?: string; field?: string | null; about?: { object: string; title: unknown } | null; tool?: string };

export type Pane = "boxes" | "list" | "read";

export type Mode = "reply" | "all" | "forward" | "edit";

/** A record a link field holds, written Type/id, if the reader may see it. */
export function linkedObject(v: unknown): string | undefined {
  if (typeof v === "string" && isRecordRef(v)) return v;
  if (v && typeof v === "object" && typeof (v as { object?: unknown }).object === "string") return (v as { object: string }).object;
  return undefined;
}

export const runId = (r: Run) => r.run ?? (r as unknown as { id: number }).id;

export function initials(text: string): string {
  const words = text.replace(/@.*$/, "").split(/[^\p{L}]+/u).filter(Boolean);
  return words.slice(0, 2).map((w) => w[0]).join("").toUpperCase() || "?";
}

/** The queue a state is, in words. */
export function queueName(state: string): string {
  return QUEUES[state] ? t(QUEUES[state]) : label(state);
}

/** The type's one links, which a thread is linked to records by. */
export function oneLinks(type: TypeInfo): string[] {
  return type.members.filter((m) => m.kind === "link" && m.cardinality !== "many").map((m) => m.name);
}
