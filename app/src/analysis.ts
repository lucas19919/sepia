// An analysis is four picks and some conditions: a measure from the model, what to break it down by, a period, and what
// to compare it with. It lives in its address, like a list, so it can be linked to, shared and opened again, and its
// title is made from the picks. Sepia reads it at whoever opens it. Everything here comes from the model's catalog and
// the calendar, so it reads the same for any business.

import type { Me, TypeInfo } from "./api";
import { formatDate, formatWhen, label, typePlural } from "./format";
import { k, t } from "./i18n";
import { columnLabel, stateFilter, typeNamed, type Row } from "./listquery";

export type PeriodKey = "this_quarter" | "last_quarter" | "this_month" | "last_month" | "this_year" | "last_12_months" | "all";
/** `same_days` is this period so far against the same number of days of the one before. `previous` is the whole one
 * before, `year_before` the same dates a year earlier. */
export type AgainstKey = "same_days" | "previous" | "year_before";

export type AnalysisState = {
  /** A measure, as Type.function, or Type.count. */
  measure: string;
  by?: string;
  /** What a pivot's columns break down by, with `by` its rows. */
  across?: string;
  rows?: Row[];
  cel?: string;
  period?: PeriodKey;
  against?: AgainstKey;
  /** Compared with a baseline from before Sepia, or with what an agent left alone, instead of a period. */
  value?: "baseline" | "holdout";
  /** The date that places each record in a period, when it isn't the measure's own. */
  dated_by?: string;
  view?: "table" | "bars" | "pivot" | "map";
  step?: "month" | "week";
};

/** A span of days, from `from` up to, but not including, `to`, as dates written 2026-07-01. */
export type Span = { from: string; to: string };

export function readAnalysis(search: URLSearchParams): AnalysisState | undefined {
  try {
    const state = JSON.parse(search.get("q") ?? "");
    return state && typeof state === "object" && typeof state.measure === "string" ? (state as AnalysisState) : undefined;
  } catch {
    return undefined;
  }
}

/** An analysis's picks with the empty ones left out, as its address and a board keep it. */
export function keptState(state: AnalysisState): AnalysisState {
  return Object.fromEntries(Object.entries(state).filter(([, v]) => v !== undefined && v !== "" && !(Array.isArray(v) && v.length === 0))) as AnalysisState;
}

// The calendar, in UTC, the way Sepia's own today() is.

const iso = (d: Date) => d.toISOString().slice(0, 10);
const utc = (y: number, m: number, d = 1) => new Date(Date.UTC(y, m, d));
const addDays = (day: string, n: number) => iso(new Date(Date.parse(`${day}T00:00:00Z`) + n * 86_400_000));
const addMonths = (day: string, n: number) => {
  const d = new Date(`${day}T00:00:00Z`);
  return iso(utc(d.getUTCFullYear(), d.getUTCMonth() + n, d.getUTCDate()));
};
export const daysBetween = (from: string, to: string) => Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);
export const today = () => iso(new Date());

/** Whether a period runs to today, so it's only so far. */
export const running = (key: PeriodKey) => key === "this_quarter" || key === "this_month" || key === "this_year";

/** The span a period covers, and the whole of the one before it. */
function spans(key: PeriodKey, now: string): { span?: Span; whole?: Span; before?: Span } {
  const d = new Date(`${now}T00:00:00Z`);
  const [y, m] = [d.getUTCFullYear(), d.getUTCMonth()];
  const tomorrow = addDays(now, 1);
  const q = Math.floor(m / 3) * 3;
  switch (key) {
    case "this_quarter": {
      const from = iso(utc(y, q));
      return { span: { from, to: tomorrow }, whole: { from, to: iso(utc(y, q + 3)) }, before: { from: iso(utc(y, q - 3)), to: from } };
    }
    case "last_quarter": {
      const from = iso(utc(y, q - 3));
      return { span: { from, to: iso(utc(y, q)) }, before: { from: iso(utc(y, q - 6)), to: from } };
    }
    case "this_month": {
      const from = iso(utc(y, m));
      return { span: { from, to: tomorrow }, whole: { from, to: iso(utc(y, m + 1)) }, before: { from: iso(utc(y, m - 1)), to: from } };
    }
    case "last_month": {
      const from = iso(utc(y, m - 1));
      return { span: { from, to: iso(utc(y, m)) }, before: { from: iso(utc(y, m - 2)), to: from } };
    }
    case "this_year": {
      const from = iso(utc(y, 0));
      return { span: { from, to: tomorrow }, whole: { from, to: iso(utc(y + 1, 0)) }, before: { from: iso(utc(y - 1, 0)), to: from } };
    }
    case "last_12_months": {
      const from = addMonths(tomorrow, -12);
      return { span: { from, to: tomorrow }, before: { from: addMonths(tomorrow, -24), to: from } };
    }
    default:
      return {};
  }
}

export function periodSpan(key: PeriodKey, now = today()): Span | undefined {
  return spans(key, now).span;
}

/** What a period is compared with. This period so far is compared with the same number of days of the one before,
 * so the two are alike, and the whole of the one before is one pick away. */
export function againstSpan(key: PeriodKey, against: AgainstKey | undefined, now = today()): Span | undefined {
  const { span, before } = spans(key, now);
  if (!span || !before || !against) return undefined;
  if (against === "year_before") return { from: addMonths(span.from, -12), to: addMonths(span.to, -12) };
  if (against === "same_days" && running(key)) {
    const days = daysBetween(span.from, span.to);
    const to = addDays(before.from, days);
    return { from: before.from, to: to < before.to ? to : before.to };
  }
  return before;
}

/** The comparisons a period offers: so far against the same days, or the whole of the one before, or a year before. */
export function againstChoices(key: PeriodKey): AgainstKey[] {
  if (key === "all") return [];
  return running(key) ? ["same_days", "previous", "year_before"] : ["previous", "year_before"];
}

/** The comparison a period starts with. */
export const defaultAgainst = (key: PeriodKey): AgainstKey => (running(key) ? "same_days" : "previous");

const PERIOD_WORDS: Record<PeriodKey, string> = {
  this_quarter: k("This quarter"),
  last_quarter: k("Last quarter"),
  this_month: k("This month"),
  last_month: k("Last month"),
  this_year: k("This year"),
  last_12_months: k("The last 12 months"),
  all: k("Every record"),
};

/** A period as it reads within a title: "this quarter". */
const PERIOD_WITHIN: Record<PeriodKey, string> = {
  this_quarter: k("this quarter"),
  last_quarter: k("last quarter"),
  this_month: k("this month"),
  last_month: k("last month"),
  this_year: k("this year"),
  last_12_months: k("the last 12 months"),
  all: k("every record"),
};

type Unit = "quarter" | "month" | "12 months" | "year";

// How a comparison reads for each unit a period is counted in.
const SAME_A_YEAR_BEFORE: Record<Unit, string> = {
  quarter: k("The same quarter a year before"),
  month: k("The same month a year before"),
  "12 months": k("The same months a year before"),
  year: k("The year before"),
};
const SAME_DAYS_OF_LAST: Record<Unit, string> = {
  quarter: k("The same {n} days of last quarter"),
  month: k("The same {n} days of last month"),
  "12 months": k("The same {n} days of last 12 months"),
  year: k("The same {n} days of last year"),
};
const ALL_OF_LAST: Record<Unit, string> = {
  quarter: k("All of last quarter"),
  month: k("All of last month"),
  "12 months": k("All of last 12 months"),
  year: k("All of last year"),
};
const THE_ONE_BEFORE: Record<Unit, string> = {
  quarter: k("The quarter before"),
  month: k("The month before"),
  "12 months": k("The 12 months before"),
  year: k("The year before"),
};
const AGAINST_THE_ONE_BEFORE: Record<Unit, string> = {
  quarter: k("against the quarter before"),
  month: k("against the month before"),
  "12 months": k("against the 12 months before"),
  year: k("against the year before"),
};

/** The unit a period is counted in, as "quarter" in "the same days of last quarter". */
function unitOf(key: PeriodKey): Unit {
  if (key.includes("quarter")) return "quarter";
  if (key.includes("month") && key !== "last_12_months") return "month";
  if (key === "last_12_months") return "12 months";
  return "year";
}

export const periodWords = (key: PeriodKey) => t(PERIOD_WORDS[key]);

/** The last day a span holds, since it runs up to but not including `to`. */
export const lastDay = (span: Span) => addDays(span.to, -1);

/** A day as a pick says it: "28 Nov", with its year when it isn't this one. */
export function dayWords(day: string, now = today()): string {
  const text = formatDate(day);
  return day.slice(0, 4) === now.slice(0, 4) ? text.replace(/ \d{4}$/, "") : text;
}

/** A span as dates: "1 Oct to 28 Nov". */
export function spanWords(span: Span, now = today()): string {
  return t("{from} to {to}", { from: dayWords(span.from, now), to: dayWords(lastDay(span), now) });
}

/** How the period reads as a figure's label: "This quarter, to 28 Nov" while it runs, or "Last quarter". */
export function periodLabel(key: PeriodKey, now = today()): string {
  const span = periodSpan(key, now);
  return running(key) && span ? t("{period}, to {day}", { period: periodWords(key), day: dayWords(lastDay(span), now) }) : periodWords(key);
}

/** How a comparison reads in its pick: "The same 59 days of last quarter", "All of last quarter", "A year before". */
export function againstWords(key: PeriodKey, against: AgainstKey, now = today()): string {
  const unit = unitOf(key);
  const span = periodSpan(key, now);
  if (against === "year_before") return t(SAME_A_YEAR_BEFORE[unit]);
  if (against === "same_days" && span) return t(SAME_DAYS_OF_LAST[unit], { n: daysBetween(span.from, span.to) });
  if (running(key)) return t(ALL_OF_LAST[unit]);
  return t(THE_ONE_BEFORE[unit]);
}

/** The title an analysis is called by, made from its picks: "Days to get paid by segment, this quarter against last". */
export function analysisTitle(me: Me, state: AnalysisState): string {
  const [typeName, fn] = state.measure.split(".");
  const what = measureLabel(typeName, fn);
  const by = !state.by
    ? ""
    : state.across && state.view === "pivot"
      ? ` ${t("by {by} and {across}", { by: byLabel(state.by).toLowerCase(), across: byLabel(state.across).toLowerCase() })}`
      : ` ${t("by {by}", { by: byLabel(state.by).toLowerCase() })}`;
  const key = state.period ?? "this_quarter";
  const period = key === "all" ? "" : `, ${t(PERIOD_WITHIN[key])}`;
  const unit = unitOf(key);
  const against = state.value
    ? state.value === "baseline" ? t("against before Sepia") : t("against a holdout")
    : !state.against || key === "all" ? "" : state.against === "year_before" ? t("against a year before") : running(key) ? t("against last") : t(AGAINST_THE_ONE_BEFORE[unit]);
  void me;
  return `${what}${by}${period}${against ? ` ${against}` : ""}`;
}

/** A measure as people say it: "Days to get paid", or "How many invoices" for a type's count. */
export function measureLabel(typeName: string, fn: string): string {
  return fn === "count" ? t("How many {things}", { things: typePlural(typeName).toLowerCase() }) : label(fn);
}

/** A breakdown as people say it: "segment" for `customer.segment`, "customer" for `customer`. */
export function byLabel(path: string): string {
  const steps = path.split(".");
  return label(steps[steps.length - 1]);
}

export type ByChoice = { path: string; label: string; group: string };

/** What a type's records can be broken down by: their own yes-or-no, choice and name values, then, through each `one`
 * link, each linked record and its values. Dates, amounts and long text don't fall into a few groups, so they're left
 * to conditions. */
export function byChoices(me: Me, type: TypeInfo): ByChoice[] {
  const groupable = (t: TypeInfo, m: TypeInfo["members"][number]) => {
    if (m.kind === "property") return ["enum", "boolean", "string", "integer", "place"].includes(m.type ?? "") && m.name !== t.title && !m.written;
    if (m.kind === "function") return ["enum", "boolean"].includes(m.returns ?? "");
    return false;
  };
  const own = type.members.filter((m) => groupable(type, m)).map((m) => ({ path: m.name, label: columnLabel(m.name, m.unit), group: t("Of the {type}", { type: typeLabelLower(type.name) }) }));
  const onward: ByChoice[] = [];
  for (const link of type.members.filter((m) => m.kind === "link" && m.cardinality === "one" && m.to)) {
    const target = typeNamed(me, link.to!);
    if (!target) continue;
    const group = t("Through its {link}", { link: label(link.name).toLowerCase() });
    for (const m of target.members.filter((m) => groupable(target, m))) onward.push({ path: `${link.name}.${m.name}`, label: columnLabel(m.name, m.unit), group });
    onward.push({ path: link.name, label: t("Each {link}", { link: label(link.name).toLowerCase() }), group });
  }
  return [...own, ...onward];
}

const typeLabelLower = (name: string) => label(name.replace(/([a-z0-9])([A-Z])/g, "$1_$2")).toLowerCase();

/** The analysis's own condition, from the rows clicked or built and anything written by hand. */
export function analysisFilter(me: Me, type: TypeInfo, state: AnalysisState): string | undefined {
  return stateFilter(me, type, { rows: state.rows, cel: state.cel });
}

/** The buckets over time: each month or week, from the first that holds `span.from` up to `span.to`. */
export function buckets(step: "month" | "week", span: Span): string[] {
  const out: string[] = [];
  const first = new Date(`${span.from}T00:00:00Z`);
  let at = step === "month" ? iso(utc(first.getUTCFullYear(), first.getUTCMonth())) : addDays(span.from, -((first.getUTCDay() + 6) % 7));
  while (at < span.to && out.length < 120) {
    out.push(at);
    at = step === "month" ? addMonths(at, 1) : addDays(at, 7);
  }
  return out;
}

/** What over time spans: the twelve months, or thirteen weeks, up to the end of the period. */
export function overTimeSpan(step: "month" | "week", key: PeriodKey, now = today()): Span {
  const to = periodSpan(key, now)?.to ?? addDays(now, 1);
  const last = lastDay({ from: to, to });
  if (step === "week") {
    const d = new Date(`${last}T00:00:00Z`);
    const monday = addDays(last, -((d.getUTCDay() + 6) % 7));
    return { from: addDays(monday, -12 * 7), to };
  }
  const d = new Date(`${last}T00:00:00Z`);
  return { from: iso(utc(d.getUTCFullYear(), d.getUTCMonth() - 11)), to };
}

/** The first day after a bucket. */
export const bucketEnd = (step: "month" | "week", at: string) => (step === "month" ? addMonths(at, 1) : addDays(at, 7));

/** A bucket as an axis says it: "Oct" or "6 Oct". */
export function bucketWords(step: "month" | "week", at: string): string {
  const d = new Date(`${at}T00:00:00Z`);
  return formatWhen(d, step === "month" ? { month: "short", timeZone: "UTC" } : { day: "numeric", month: "short", timeZone: "UTC" });
}
