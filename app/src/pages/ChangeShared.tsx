// What the change screens share: the shapes the `changes` and `change` tools give, reading a tool, and who did what.

import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { k, t } from "../i18n";

type Waiting = { name: string; title: string; kind: string; how: string; state: string; started_by?: string | null; started_at: string; changed_at: string; parts: number; reviewed: number; working: boolean; drafted_with?: string | null };

type Version = { number: number; change?: string | null; title: string; kind: string; published_by?: string | null; published_at: string; rolls_back_to?: number | null; live: boolean; latest: boolean };

export type Changes = { waiting: Waiting[]; versions: Version[]; top: string; may_start_new: boolean };

/** A line of a part's plain diff. One that adds a field also names it and its kind, and how many values a choice has. */
type Line = {
  mark: "+" | "-" | "~";
  text: string;
  from?: string | null;
  field?: { name: string; kind: string; values: number } | null;
  /** One that adds a link, a rule or a worked-out value names it, and the type a link goes to. */
  member?: { of: "link" | "rule" | "function"; name: string; to?: string | null } | null;
};

export type NeedSpec = { level: string; compartments: string[] };
export type SecurityDirection = "same" | "tightened" | "relaxed" | "added" | "removed";
export type SecurityDiff = { before?: NeedSpec | null; after?: NeedSpec | null; direction: SecurityDirection };
export type ChangeKind = "added" | "removed" | "changed";
export type PropertySpec = { ty: string; required: boolean; personal: boolean; unit?: string | null; values: string[] };
export type PropertyDiff = { name: string; change: ChangeKind; before?: PropertySpec | null; after?: PropertySpec | null; security: SecurityDiff; breaking: boolean };
export type LinkSpec = { to: string; cardinality: string; required: boolean };
export type LinkDiff = { name: string; change: ChangeKind; before?: LinkSpec | null; after?: LinkSpec | null; security: SecurityDiff; breaking: boolean };
export type FunctionSpec = { returns: string; over: string; expression: string; unit?: string | null };
export type FunctionDiff = { name: string; change: ChangeKind; before?: FunctionSpec | null; after?: FunctionSpec | null; security: SecurityDiff };
export type RuleSpec = { kind: string; severity?: string | null; condition?: string | null };
export type RuleDiff = { name: string; change: ChangeKind; before?: RuleSpec | null; after?: RuleSpec | null; security: SecurityDiff };
export type ActionSpec = { target: string; params: string[]; eyes: number };
export type ActionDiff = { name: string; change: ChangeKind; before?: ActionSpec | null; after?: ActionSpec | null; run_security: SecurityDiff; eyes_relaxed: boolean; eyes_tightened: boolean };
export type TypeDiff = {
  name: string;
  change: ChangeKind;
  meaning?: { before: string; after: string } | null;
  read_security: SecurityDiff;
  properties: PropertyDiff[];
  links: LinkDiff[];
  functions: FunctionDiff[];
  rules: RuleDiff[];
  actions: ActionDiff[];
  has_security_relaxation: boolean;
  has_breaking_change: boolean;
};
export type OntologyDiff = {
  summary: { types_added: number; types_removed: number; types_changed: number; security_relaxations: number; security_tightenings: number; breaking_changes: number };
  levels: string[];
  compartments: { name: string; change: ChangeKind }[];
  documents: { name: string; change: ChangeKind; security: SecurityDiff }[];
  types: TypeDiff[];
};

export type Part = {
  part: string;
  /** What it says now. Approving it sends this back, so what's approved is what was shown. */
  hash: string;
  name: string;
  kind: "type" | "action" | "shared";
  type?: string | null;
  change: "new" | "changed" | "unchanged" | "removed";
  review: { state: "approved" | "changed_since_approval" | "not_reviewed" | "removed"; by?: string; at?: string; kept_from?: number | null };
  widens: boolean;
  needs: string;
  lines: Line[];
  written: { draft?: string | null; live?: string | null };
  tried?: { records?: number | null; quarantined?: number | null } | null;
};

/** A measure, rule or action of the live model that reads what a change changes, and what it reads. */
export type Used = { type: string; name: string; said: string; reads: string[] };

/** What uses what a change touches, what would break, and who would see more or less, at the reader's clearance. */
export type Touches = {
  measures: Used[];
  rules: Used[];
  actions: Used[];
  boards: { id: number; title: string; owner: string; charts: { id: number; title: string; reads: string[]; breaks: boolean }[] }[];
  lists: { id: number; title: string; owner: string; reads: string[]; breaks: boolean }[];
  agents: { id: string; how: string[]; reads: string[]; breaks: boolean }[];
  breaks: { kind: "board" | "list" | "agent"; id: number | string; name: string; why: string[] }[];
  sees: { name: string; was?: string | null; now?: string | null; more: number; less: number }[];
  more: number;
  less: number;
  /** Whether something the reader can't read would break too. Nothing about it is named or counted. */
  above: boolean;
};

export type Change = {
  name: string;
  title: string;
  described?: string | null;
  kind: "new" | "grow" | "fix" | "rollback" | "watch" | "add" | "app";
  how: "words" | "problem" | "source" | "rollback" | "gap" | "watch" | "types" | "app";
  /** The gaps it was started from, as far as the reader may see them. */
  gaps?: { reports: number; reporters: string[] } | null;
  state: string;
  /** `with`: the AI that drafted it for that person, such as Ask or Claude Code. */
  started: { by?: string | null; at: string; with?: string | null };
  /** The pack it installs, and the writes to other systems that pack brings that no person has reviewed yet. */
  installs_pack?: string | null;
  writes_to_review?: string[];
  starts_from: { number?: number | null; version?: string | null };
  rolls_back_to?: number | null;
  reason?: string | null;
  problem?: { type?: string | null; rows?: number | null; sync_stopped: boolean; reasons?: { reason: string; rows: number }[] | null } | null;
  added_sources: { name: string; connector: string }[];
  /** What people added to it after it started. `said` is there only for a reader cleared for it, and `open` is true until it's drafted. */
  joined: { said?: string | null; sources: { name: string; connector: string }[]; by?: string | null; at?: string | null; open: boolean }[];
  drafted: { at?: string | null; by?: string | null; summary?: string | null; guesses?: unknown[] | null; for_everything: boolean; saw_values: boolean; values_allowed_by?: string | null };
  notes?: string | null;
  working?: { step: string; by: string; since: string } | null;
  failed?: { step: string; at?: string | null; said?: { message: string; fix?: string }[] | null } | null;
  compiles?: boolean | null;
  tried?: { at?: string | null; loaded_when_live?: number; quarantine_total?: number | null; quarantine?: { type: string; reason: string; rows: number }[] | null } | null;
  parts: Part[];
  diff?: OntologyDiff | null;
  reviewed: number;
  to_review: number;
  map: { types: { name: string; change: string; records?: number | null }[]; links: { from: string; to: string; name: string; new: boolean }[] };
  published?: { number: number; by?: string | null; at: string; store_followed_at?: string | null; live: boolean; rolls_back_to?: number | null } | null;
  rolled_back?: { number: number; to: number; by?: string | null; at: string; change?: string | null; store_followed_at?: string | null } | null;
  roll_back?: { to: number } | null;
  rollback_waiting?: string | null;
  touches?: Touches | null;
  history: { at: string; who?: string | null; what: string }[];
  top: string;
  may_let_values_through: boolean;
};

/** What a change does, each thing once: an action opens with its type when the type changes too. */
export function ownParts(c: Change): Part[] {
  const changed = c.parts.filter((p) => p.change !== "unchanged");
  const types = new Set(changed.filter((p) => p.kind === "type").map((p) => p.part));
  return changed.filter((p) => !(p.kind === "action" && p.type && types.has(p.type)));
}

/** Kept in place of an answer that isn't asked for yet. */
const NOTHING = { key: "nothing", load: () => Promise.resolve(undefined) };

/** A tool's answer, read again when `key` changes, or not at all while there's none. */
export function useTool<T>(name: string, args: Record<string, unknown>, key: string | undefined, onSignedOut: () => void) {
  return useLoad<T | undefined>(key === undefined ? NOTHING : { key: `${name}:${key}`, load: () => tool(name, args) as Promise<T> }, [], onSignedOut);
}

/** Who did something, as the reader reads it: "you", "Sepia", or the person. */
export function who(me: Me, by?: string | null): string {
  if (!by) return "Sepia";
  if (by === me.id) return t("you");
  if (by === "sepia") return "Sepia";
  return by;
}

export function Capital({ text }: { text: string }) {
  return <>{text.charAt(0).toUpperCase() + text.slice(1)}</>;
}

export const HOW: Record<string, string> = { words: k("Description"), problem: k("Data fix"), source: k("New source"), rollback: k("Rollback"), gap: k("Gap"), watch: k("Watch"), types: k("New types"), app: k("App") };
