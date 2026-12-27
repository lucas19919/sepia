// An analysis is four picks and some conditions: a measure from the model, what to break it down by, a period, and what
// to compare it with. It lives in its address, like a list, so it can be linked to, shared and opened again, and its
// title is made from the picks. Sepia reads it at whoever opens it. Everything here comes from the model's catalog and
// the calendar, so it reads the same for any business.

import { formatDate, formatWhen, label } from "./format";
import { k, t } from "./i18n";
import { type Row } from "./listquery";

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

// The calendar, in UTC, the way Sepia's own today() is.

const iso = (d: Date) => d.toISOString().slice(0, 10);
const utc = (y: number, m: number, d = 1) => new Date(Date.UTC(y, m, d));
const addDays = (day: string, n: number) => iso(new Date(Date.parse(`${day}T00:00:00Z`) + n * 86_400_000));
const addMonths = (day: string, n: number) => {
  const d = new Date(`${day}T00:00:00Z`);
  return iso(utc(d.getUTCFullYear(), d.getUTCMonth() + n, d.getUTCDate()));
};
const daysBetween = (from: string, to: string) => Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);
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

function periodSpan(key: PeriodKey, now = today()): Span | undefined {
  return spans(key, now).span;
}

const PERIOD_WORDS: Record<PeriodKey, string> = {
  this_quarter: k("This quarter"),
  last_quarter: k("Last quarter"),
  this_month: k("This month"),
  last_month: k("Last month"),
  this_year: k("This year"),
  last_12_months: k("The last 12 months"),
  all: k("Every record"),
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

/** The unit a period is counted in, as "quarter" in "the same days of last quarter". */
function unitOf(key: PeriodKey): Unit {
  if (key.includes("quarter")) return "quarter";
  if (key.includes("month") && key !== "last_12_months") return "month";
  if (key === "last_12_months") return "12 months";
  return "year";
}

export const periodWords = (key: PeriodKey) => t(PERIOD_WORDS[key]);

/** The last day a span holds, since it runs up to but not including `to`. */
const lastDay = (span: Span) => addDays(span.to, -1);

/** A day as a pick says it: "28 Nov", with its year when it isn't this one. */
function dayWords(day: string, now = today()): string {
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

/** A breakdown as people say it: "segment" for `customer.segment`, "customer" for `customer`. */
export function byLabel(path: string): string {
  const steps = path.split(".");
  return label(steps[steps.length - 1]);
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

/** A bucket as an axis says it: "Oct" or "6 Oct". */
export function bucketWords(step: "month" | "week", at: string): string {
  const d = new Date(`${at}T00:00:00Z`);
  return formatWhen(d, step === "month" ? { month: "short", timeZone: "UTC" } : { day: "numeric", month: "short", timeZone: "UTC" });
}
