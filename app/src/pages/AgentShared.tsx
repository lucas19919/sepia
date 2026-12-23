// What the agent screens share: the shapes of an agent and its runs, the words for its states and tools, and its schedule.

import type { ReactNode } from "react";
import { Link } from "../router";
import { label, lower, plural, typePlural } from "../format";
import { k, locale, t } from "../i18n";
import { RecordLink, Value } from "../components/Value";
import { eyesText } from "../components/Actions";
import type { WorkItem } from "../components/Work";

type Week = { taken?: number; dealt_with?: number; passed_to_a_person?: number; ran?: number; waiting_for_approval?: number; declined_or_unknown?: number };

type Money = { amount: number; currency?: string | null };

type Spend = { this_month: Money; most_per_month?: Money | null; reached: boolean; unpriced_calls?: number; firm?: { this_month: Money; most_per_month?: Money | null; reached: boolean } };

export type Trigger =
  | { flags: string[] }
  | { every_minutes: number; type: string; filter?: string | null }
  | { changed: string; filter?: string | null }
  | { goal: true; every_minutes: number; most_per_day: number };

type EyesCase = { when?: string; otherwise?: boolean; eyes: number };

export type Agent = {
  id: string;
  task: string;
  handles: string[];
  trigger?: Trigger;
  most_steps: number;
  enabled: boolean;
  level: string;
  compartments: string[];
  works_for?: string | null;
  endpoint?: string | null;
  /** Whether that's the model set for agents in Settings, rather than its own. */
  uses_default?: boolean;
  eval?: { id: number; total: number; passed: number; pass_rate: number; ok: boolean; finished_at: string } | null;
  may_do?: { type: string; action: string; eyes: number; eyes_when?: EyesCase[] }[];
  week?: Week;
  open?: { handles: string; open?: number }[];
  last_worked?: string | null;
  most_runs_per_day?: number | null;
  ran_alone_today?: number;
  goal_runs_today?: number;
  follow_ups?: { due?: number; next_at?: string | null };
  spend?: Spend;
  /** The share of its items it leaves alone, chosen at random, and the measure its value is judged by. */
  holdout?: { share: number; measure?: string | null } | null;
};

export type Session = { session: number; state: string; said?: unknown; withheld?: boolean; problem?: string | null; started_at: string; object?: string | null; rule?: string | null; reason?: string | null; tool_calls: number };

export type AgentRun = { run: number; object?: string | null; action: string; state: string; created_at: string; session?: number | null; goes_at?: string; stopped_by?: string };

export type Note = { note: number; object: string; text: unknown; session?: number | null; written_at: string };

export type Full = Agent & { sessions: Session[]; runs: AgentRun[]; notes?: Note[]; items?: WorkItem[]; items_total?: number };

export type Tried = { flag?: number | null; object?: string | null; reason?: string; title?: unknown; rule?: string | null; state: string; said?: unknown; problem?: string | null; would: Record<string, any>[]; session?: number };

export const STATES: Record<string, string> = {
  answered: k("Resolved"),
  gave_up: k("Handed off"),
  failed: k("Failed"),
  running: k("In progress"),
  not_started: k("Not started"),
};

export const ACTION_STATES: Record<string, string> = {
  waiting: k("Waiting for approval"),
  approved: k("Approved"),
  pending: k("In progress"),
  running: k("In progress"),
  done: k("Completed"),
  not_done: k("Not completed"),
  rejected: k("Declined"),
  declined: k("Declined"),
  withdrawn: k("Withdrawn"),
  unknown: k("Unverified"),
  failed: k("Failed"),
  // Waiting out its undo window, or stopped in it.
  scheduled: k("Going ahead soon"),
  stopped: k("Stopped"),
};

export const TOOL_LABELS: Record<string, string> = {
  read: k("Read record"),
  open: k("Open record"),
  query: k("Query records"),
  metric: k("Read metric"),
  flags: k("List signals"),
  raise_flag: k("Raise signal"),
  raise_signal: k("Raise signal"),
  prepare_action: k("Check action"),
  run_action: k("Execute action"),
  proposal: k("Check decision"),
  open_work: k("Open work"),
  update_work: k("Update work"),
  hand_over: k("Hand over work"),
  close_work: k("Close work"),
  note: k("Add note"),
  check_again: k("Schedule follow-up"),
  undo: k("Undo action"),
};

const EVERY = [
  { value: "15", label: k("Every 15 minutes") },
  { value: "60", label: k("Every hour") },
  { value: "360", label: k("Every 6 hours") },
  { value: "1440", label: k("Every day") },
  { value: "10080", label: k("Every week") },
];

/** The intervals, as the menus show them. */
export const everyOptions = () => EVERY.map((e) => ({ ...e, label: t(e.label) }));

export const agentEyebrow = () => (
  <>
    <Link href="/build">{t("Build")}</Link> <span aria-hidden="true">/</span> <Link href="/build/agents">{t("Agents")}</Link>
  </>
);

export function money(m?: Money | null): string {
  if (!m) return t("No cap");
  const formatted = m.amount.toLocaleString(locale(), { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  return m.currency ? `${formatted} ${m.currency}` : formatted;
}

function everyWords(minutes: number): string {
  const named = EVERY.find((e) => Number(e.value) === minutes)?.label;
  return named ? t(named).replace(/^./, (c) => c.toLowerCase()) : t("every {n} minutes", { n: minutes });
}

function handleText(handled: string): string {
  const [type, rule] = handled.split(".");
  return t("{rule} on {types}", { rule: label(rule ?? handled).toLowerCase(), types: typePlural(type).toLowerCase() });
}

/** When an agent works, in words. */
export function triggerWords(agent: Agent): string {
  const ty = agent.trigger ?? { flags: agent.handles };
  const filtered = "filter" in ty && ty.filter ? ` ${t("(filtered)")}` : "";
  if ("goal" in ty) return t("Scans {every} (max {n}/day)", { every: everyWords(ty.every_minutes), n: ty.most_per_day });
  if ("changed" in ty) return `${t("When {types} change", { types: typePlural(ty.changed).toLowerCase() })}${filtered}`;
  if ("every_minutes" in ty) return `${everyWords(ty.every_minutes).replace(/^./, (c) => c.toUpperCase())} · ${typePlural(ty.type).toLowerCase()}${filtered}`;
  if (!ty.flags.length) return t("No trigger");
  const list = ty.flags.map(handleText).join(", ");
  return ty.flags.length === 1 ? t("On signal: {list}", { list }) : t("On signals: {list}", { list });
}

/** The types an agent's trigger gives it records of. */
export function typesOf(agent: Agent): string[] {
  const ty = agent.trigger;
  if (ty && "type" in ty) return [ty.type];
  if (ty && "changed" in ty) return [ty.changed];
  return [...new Set((agent.handles ?? []).map((h) => h.split(".")[0]))];
}

/** How an action's approvals read, including when they depend on its values. */
export function eyesWords(eyes: number, cases?: EyesCase[]): string {
  if (!cases?.length) return eyesText(eyes);
  return cases.map((c) => (c.otherwise ? t("otherwise {eyes}", { eyes: lower(eyesText(c.eyes)) }) : t("{eyes} when {when}", { eyes: eyesText(c.eyes), when: String(c.when) }))).join("; ");
}

/** What an agent may do: a line for each type with its actions, each saying only what needs approval, and when. */
export function MayDo({ actions }: { actions: { type: string; name: string; eyes: number; cases?: EyesCase[] }[] }) {
  const types = [...new Set(actions.map((a) => a.type))];
  return (
    <>
      {types.map((type) => (
        <div key={type} className="row agent-may">
          <span className="row-title">{typePlural(type)}</span>
          <span className="soft">
            {actions.filter((a) => a.type === type).map((a) => (a.eyes || a.cases?.length ? `${label(a.name)} (${eyesWords(a.eyes, a.cases)})` : label(a.name))).join(", ")}
          </span>
        </div>
      ))}
    </>
  );
}

/** What an agent would have done with each case it was tried on. */
export function PreviewResults({ tried }: { tried: Tried[] }) {
  if (tried.length === 0) return <p className="quiet small">{t("No matching records.")}</p>;
  return (
    <div className="rows">
      {tried.map((ty, i) => (
        <div key={i} className="row top">
          <div className="grow">
            <div className="small">
              {ty.rule ? label(ty.rule) : ty.reason === "goal" ? t("Scan") : t("Record")}
              {ty.object ? <> · <RecordLink object={ty.object} /></> : null}
              <span className={`badge ml-2${ty.state === "answered" ? "" : " decision-badge"}`}>{STATES[ty.state] ? t(STATES[ty.state]) : label(ty.state)}</span>
            </div>
            {ty.would.length === 0 ? <div className="soft small">{t("No action.")}</div> : null}
            {ty.would.map((w, j) => (
              <div key={j} className="soft small">{wouldWords(w)}</div>
            ))}
            {ty.said ? <div className="quiet t-s mt-1"><Value value={ty.said} /></div> : ty.problem ? <div className="problem t-s mt-1">{ty.problem}</div> : null}
          </div>
        </div>
      ))}
    </div>
  );
}

function wouldWords(w: Record<string, any>): ReactNode {
  if (w.would_run) {
    const blocked = w.prepared?.allowed_now === false;
    return (
      <>
        {label(String(w.would_run.action))} {t("on")} <RecordLink object={String(w.would_run.object)} /> · {eyesText(Number(w.prepared?.eyes ?? 4))}
        {blocked ? <span className="badge decision-badge ml-2">{t("Blocked")}</span> : null}
      </>
    );
  }
  if (w.would_raise) {
    return <>{w.would_raise.severity ? t("Raise {severity} signal:", { severity: String(w.would_raise.severity) }) : t("Raise signal:")} <Value value={w.would_raise.message} /></>;
  }
  if (w.would_open_work) return <>{t("Open work: {title}", { title: String(w.would_open_work.title ?? "") })}{w.would_open_work.object ? <> {t("on")} <RecordLink object={String(w.would_open_work.object)} /></> : null}</>;
  if (w.would_update_work) return <>{w.would_update_work.note ? t("Update work: {note}", { note: String(w.would_update_work.note) }) : t("Update work")}</>;
  if (w.would_hand_over) return <>{t("Assign to {who}", { who: String(w.would_hand_over.owner ?? t("someone")) })}</>;
  if (w.would_note) return <>{t("Note on")} <RecordLink object={String(w.would_note.object)} /></>;
  if (w.would_check_again) {
    const days = Number(w.would_check_again.in_days);
    return <>{t("Schedule follow-up on")} <RecordLink object={String(w.would_check_again.object)} /> {t("in {when}", { when: Number.isFinite(days) ? plural(days, t("day"), t("days")) : t("{n} days", { n: String(w.would_check_again.in_days) }) })}</>;
  }
  if (w.would_undo) return <>{t("Undo action {id}", { id: String(w.would_undo) })}</>;
  return <>{t("Other action")}</>;
}

/** One step of a session. A call says when it was made, unless it's from before steps had times. */
export type Step = { tool: string; args: Record<string, unknown>; result?: unknown; at?: string | null } | { said: unknown };

/** How many actions an agent may run alone in a day, as making one and editing one offer it. "" is no limit. */
export const alonePerDayOptions = () => [{ value: "0", label: t("Never (approval required)") }, ...["5", "20", "100"].map((n) => ({ value: n, label: n })), { value: "", label: t("No limit") }];

export type Endpoints = { endpoints: { name: string; model: string; runs: string; highest_level: string; jobs?: string[] }[] };
