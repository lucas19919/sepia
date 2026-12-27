// A record as `read` gives it, its semantic object, and the order a dossier shows its parts in.

import type { TypeInfo } from "../api";
import type { ShownFlag } from "./Record";
import type { ReadFrom } from "../components/Quote";

/** Where a value came from: the system, and the table and column a binding read it from. */
export type ValueSource = { system: string; row: string; table?: string; column?: string; worked_out?: boolean };

export type SemanticValue = {
  part: string;
  name: string;
  type: string;
  meaning: string;
  unit?: string;
  value: unknown;
  source?: ValueSource;
  changed_at?: string;
  first_read?: boolean;
  by_source?: { system: string; row: string; value: unknown; won: boolean }[];
  /** The model says it holds a person's personal data. */
  personal?: boolean;
  /** An erasure under the GDPR blanked it, as of any date. */
  erased?: boolean;
  /** The passage it was read from in a document, or a value read there waiting to be confirmed. */
  read_from?: ReadFrom;
  /** What a document says it is, when the record has something else or nothing. `waits` when it's in the reader's Decisions. */
  document_says?: { id: number; value: unknown; stands: "differs" | "new"; waits: boolean; page?: number | null; document: { id: string; title: unknown; kind?: string | null } };
};

export type OtherName = { name: unknown; by: string; at: string };

export type SemanticLink = {
  part: string;
  link: string;
  /** The type it leads to, unless it leads to records of several. */
  to: string | null;
  cardinality: "one" | "many";
  meaning: string;
  /** How many of its records the reader can read. Records they can't aren't counted. */
  count: number;
  /** Its first records, each with the system its link came from, and since when unless it was there from the start. */
  first: { object: string; title: unknown; from?: { since: string | null; source: string | null } }[];
  /** In a past read: whether it's rebuilt as it stood then, or the history doesn't hold it and it's today's. */
  shows?: "then" | "today";
};

export type Measure = { part: string; name: string; meaning: string; returns: string; unit?: string; counts?: string; value: unknown; read: { tool: string; args: Record<string, unknown> } };

export type HistoryEvent = {
  part: string;
  at: string;
  kind: "value" | "signal_opened" | "signal_closed" | "proposed" | "decided" | "finished" | "note" | "comment" | "answer" | "discovered" | "reply";
  /** A type an agent discovered, the tools it gives, and whether it has dropped out of its known world. */
  type?: string;
  tools?: string[];
  dropped?: boolean;
  about?: string;
  property?: string;
  from?: unknown;
  to?: unknown;
  source?: string | null;
  signal?: { kind: string; rule?: string | null; severity: string; message?: unknown };
  run?: number;
  action?: string;
  by?: string;
  by_kind?: string;
  state?: string;
  decision?: string;
  note?: unknown;
  text?: unknown;
  /** The people a comment mentions. */
  mentions?: string[];
  /** The agents a comment mentions, and whether each is still reading or has answered. */
  asked?: { agent: string; state: "reading" | "answered" | "couldnt_answer" }[];
  /** An agent's answer: each number it cites as the reader may see it, and the comment it answers. */
  facts?: unknown[];
  answers?: string | null;
  /** Who stopped a run in its undo window, a person or `sepia`. */
  stopped_by?: string;
  /** An emailed reply to what an action sent: who it's from, unless that's withheld, and what it says. */
  reply?: number;
  subject?: unknown;
  from_someone_else?: boolean;
  automatic?: boolean;
  quote_left_out?: boolean;
  cut_short?: boolean;
  attachments_not_read?: number;
  /** A merge into this record that's still in place, which a person may undo from here. */
  undo?: { object: string; merged: string };
};

/** An agent's record for one action it proposed, from its decisions the reader may read. */
export type ActionRecord = {
  part: string;
  action: string;
  meaning?: string | null;
  decision_count: number;
  approval_rate: number | null;
  alone_count: number;
  done_count: number;
  closed_rate: number | null;
};

export type SemanticAction = { part: string; action: string; meaning: string; use_when: string; allowed_now: unknown; eyes: number; in_progress?: number };

/** A record as `read` gives it: its semantic object. */
export type SemanticObject = {
  object: string;
  model_version: string;
  /** The time it was read as of, when it was read as it stood then. */
  as_of?: string;
  identity: {
    part: string;
    type: string;
    meaning: string;
    title: unknown;
    key_values: Record<string, unknown>;
    key_values_withheld?: number;
    state: { source_missing: boolean; quarantined: boolean };
    /** True when this record comes from a connected file store and its raw bytes can be downloaded through Sepia's guard. */
    can_download?: boolean;
    merged_from?: string[];
    /** The records merged into this one, with when and who, and whether the reader may undo each. */
    merges?: { object: string; by?: string | null; at?: string | null; can_undo?: boolean }[];
    /** The records of other types a person confirmed this one is the same as, with who, when and why. */
    confirmed_matches?: { match: number; from: string; to: string; by?: string | null; at?: string | null; why?: unknown }[];
    /** What else it's called, as people said on it. */
    other_names?: OtherName[];
    /** When an erasure under the GDPR blanked its personal values, and whether its title was one. */
    erased?: { at: string; title: boolean };
  };
  values?: { part: string; values: SemanticValue[]; withheld?: number };
  links?: { part: string; links: SemanticLink[]; withheld?: number };
  measures?: { part: string; measures: Measure[]; withheld?: number; shows?: "today"; by_action?: ActionRecord[] };
  signals?: { part: string; open: (ShownFlag & { part: string; opened_at?: string })[]; past: unknown[] };
  history?: { part: string; events: HistoryEvent[]; more?: boolean };
  actions?: { part: string; actions: SemanticAction[]; withheld?: number; runs?: number[] };
};

/** The sections a dossier can show, each built from one part of the semantic object. */
export type SectionName = "measures" | "values" | "links" | "history";

/** Every type shows these, in this order, unless its model says which come first. */
export const DEFAULT_SECTIONS: SectionName[] = ["measures", "values", "links", "history"];

/** The order a type's sections come in: the ones its model says come first, then the rest in the default order. What a
 * record holds never comes under its timeline, which is long, unless the model puts it there by name. */
export function sectionOrder(type: TypeInfo | undefined): SectionName[] {
  const first = (type?.shows_first?.parts ?? []).filter((p): p is SectionName => (DEFAULT_SECTIONS as string[]).includes(p));
  const at = first.includes("values") ? -1 : first.indexOf("history");
  if (at >= 0) first.splice(at, 0, "values");
  return [...first, ...DEFAULT_SECTIONS.filter((s) => !first.includes(s))];
}
