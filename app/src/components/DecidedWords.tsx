// A decision that's no longer waiting, in words: who made it, what came of it and when. Decided lists them, and
// Decisions' front names the latest.

import { label } from "../format";
import { k, t } from "../i18n";
import { Badge } from "../ui";
import type { Answer } from "./Answers";

export type Outcome = "done" | "rejected" | "unknown" | "not_done" | "pending" | "declined" | "withdrawn" | "stopped";

export type Decided = {
  decision: string;
  run: number;
  type: string;
  action: string;
  meaning?: string;
  object?: string;
  outcome: "approved" | "declined" | "withdrawn" | "not_needed";
  proposed_by: { id: string; kind?: "person" | "agent" | null };
  proposed_at: string;
  reason: unknown;
  decided: { by: string; decision: "approved" | "declined"; note: unknown; at: string }[];
  approvals_needed: number;
  hours_to_decide?: number | null;
  write: { state: Outcome; finished_at?: string | null; message?: unknown; settled_by?: string };
  effect?: { known: boolean; signals: { signal: string; rule?: string | null; meaning?: string; severity?: string; closed_at?: string | null; days_after?: number }[] };
  /** The largest money it was run with, as the reader may see it. */
  amount?: { amount: number | string; currency: string } | null;
  /** Emailed replies to what it sent, oldest first. */
  answers?: Answer[];
};

/** What happened to a decision's write, said plainly. */
export const OUTCOME_WORDS: Record<Outcome, string> = {
  done: k("Done"),
  rejected: k("Refused"),
  unknown: k("Unknown"),
  not_done: k("Not done"),
  pending: k("Being sent"),
  declined: k("Declined"),
  withdrawn: k("Withdrawn"),
  stopped: k("Stopped"),
};

// Red where something went wrong, amber where a person must still settle it, and no colour otherwise.
const OUTCOME_TONE: Partial<Record<Outcome, "alert" | "decide">> = { rejected: "alert", declined: "alert", unknown: "decide" };

/** Names a person by their name, else their sign-in name. */
export type Namer = (id?: string | null) => string;

/** Who decided it, in a few words, for the list. */
export function decidedWords(d: Decided, name: Namer): string {
  if (d.outcome === "not_needed") return t("{name} (auto)", { name: d.proposed_by.id });
  if (d.outcome === "withdrawn") return t("withdrawn by {name}", { name: name(d.proposed_by.id) });
  const people = [...new Set(d.decided.map((x) => x.by))];
  return people.length ? people.map(name).join(", ") : name(d.proposed_by.id);
}

export function lastMoved(d: Decided): string {
  return d.write.finished_at ?? d.decided[d.decided.length - 1]?.at ?? d.proposed_at;
}

export function OutcomeBadge({ outcome }: { outcome: Outcome }) {
  return <Badge tone={OUTCOME_TONE[outcome]}>{outcome in OUTCOME_WORDS ? t(OUTCOME_WORDS[outcome]) : label(outcome)}</Badge>;
}
