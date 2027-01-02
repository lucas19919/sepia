// What waits on the person, by what to do: the choices that ask for the same thing as one group, such as every record
// whose signal suggests the same action. The engine makes the groups from the queue it gathers for this person, so
// Decisions, its column and Home all count the same things.

import { tool } from "./api";
import type { Choice, Kind } from "./components/ChoiceRow";
import type { Decided } from "./components/DecidedWords";
import type { Run } from "./components/Runs";
import type { WorkItem } from "./components/Work";
import type { Live } from "./events";
import { label, idOf } from "./format";
import { k, t } from "./i18n";
import type { Read } from "./load";

export type Section = "approve" | "do" | "check";

export type Group = {
  /** Its address in Decisions, as `do/Invoice.send_reminder`. */
  key: string;
  section: Section;
  kind: Kind;
  type?: string | null;
  action?: string | null;
  rule?: string | null;
  /** Whether it's a set of records, each counted once however many signals it has. */
  records: boolean;
  count: number;
  more?: boolean;
  amounts: Record<string, number>;
  /** Its signals, the most severe first, and how many of its records each is on. */
  rules: { rule: string; severity?: string | null; count: number }[];
  /** Who it's from, when it's all from one person or agent. */
  from?: { name?: string | null; kind?: string | null } | null;
  late: boolean;
  oldest?: string | null;
  /** Its one choice, when there's only one. */
  one?: Choice;
};

/** One record in a group, with its signals and the work on it. */
export type GroupRecord = { object: string; rules: string[]; work: number[]; late: boolean };

export type Waiting = { groups: Group[]; total: number; more?: boolean; going_ahead_soon?: Run[] };
export type OneGroup = {
  group: Group | null;
  choices?: Choice[];
  records?: GroupRecord[];
  /** What tells its records apart, beside their title, with what's at stake last. */
  columns?: string[];
};

/** Everything waiting on the person, shared by Decisions, its column, Home and `ahead.ts`. */
export const waitingRead: Read<Waiting> = { key: "decisions by what to do", load: () => tool("decisions", { groups: true }) };

/** One group in full. */
export const groupRead = (key: string): Read<OneGroup> => ({ key: `decisions ${key}`, load: () => tool("decisions", { group: key, limit: 200 }) });

/** What waits follows what others decide and propose, without a reload. */
export const LIVE_WAITING: Live = { kinds: ["decisions", "runs"] };

export const SECTION_WORDS: Record<Section, string> = { approve: k("To approve"), do: k("To do"), check: k("To check") };

/** What a group of each kind is called. */
const MANY: Partial<Record<Kind, string>> = {
  handle: k("Tasks"),
  settle: k("Unknown outcomes"),
  differs: k("Documents that differ"),
  new_values: k("New from documents"),
  duplicate: k("Possible duplicates"),
  match: k("Possible matches"),
  files: k("Records from documents"),
  data: k("Data problems"),
  model_change: k("Model changes"),
  grant: k("Access requests"),
  erasure: k("Erasures"),
  backup: k("Backups"),
};

export function groupTitle(group: Pick<Group, "action" | "rule" | "kind">): string {
  if (group.action) return label(group.action);
  if (group.rule) return label(group.rule);
  return t(MANY[group.kind] ?? "Decisions");
}

/** Decisions' front, where everything that waits is. */
export const WAITING = "/decisions";

/** How many of what's assigned to the person, and of what's decided, the front shows. */
export const FIRST = 5;

/** The open work that's the person's own, what's late first. */
export const assignedRead: Read<{ total: number; work: WorkItem[] }> = { key: "assigned to me, the first", load: () => tool("work", { owner: "me", state: "open", limit: FIRST }) };

/** The latest decisions that no longer wait, and how many there are. */
export const decidedRead: Read<{ total: number; more?: boolean; decisions: Decided[] }> = { key: "decided, the latest", load: () => tool("decided", { limit: FIRST }) };

/** What a group is, from its address alone, for a tab and for a page nothing waits in any more. */
export function namedBy(key: string): Pick<Group, "action" | "rule" | "kind" | "type"> {
  const [section, what = ""] = key.split("/");
  const [type, name] = what.split(".");
  if (!name) return { kind: (what === "tasks" ? "handle" : what) as Kind };
  return section === "signal" ? { kind: "handle", type, rule: name } : { kind: "handle", type, action: name };
}

/** Where a group opens. */
export const groupPath = (key: string): string => `/decisions/${key.split("/").map(encodeURIComponent).join("/")}`;

/** Whether what a signal is on is a group of records rather than one: a threshold's, whose id starts with `~`. */
export const onAGroup = (object: string): boolean => idOf(object).startsWith("~");

/** Where one choice opens: beside the group it's in. */
export const choicePath = (key: string, choice: string): string => `${groupPath(key)}?choice=${encodeURIComponent(choice)}`;
