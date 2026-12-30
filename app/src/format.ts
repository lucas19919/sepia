// How names from the model read on screen, and how dates, times, numbers and money read in the reader's locale. The
// model's names are snake_case and PascalCase, and people see words, which stay as the model wrote them in any
// language. Anything machine-read, such as a CSV export, keeps a fixed format and never comes through here.

import type { Member, TypeInfo } from "./api";
import { k, language, locale, t } from "./i18n";

function sentence(words: string): string {
  return words.charAt(0).toUpperCase() + words.slice(1);
}

// What people read for names that came from a file in another script: `imya` is read "Имя", as its header has it.
// The catalog says them, once for the whole app, so a name reads the same wherever it's shown.
const saidNames = new Map<string, string>();
const saidTypes = new Map<string, string>();

// Sepia's own types, one and many. Their names are the app's words, not the firm's, so they're read in its language.
const OWN_TYPES: Record<string, [one: string, many: string]> = {
  Agent: [k("Agent"), k("Agents")],
  Decision: [k("Decision"), k("Decisions")],
  Document: [k("Document"), k("Documents")],
  ModelChange: [k("Model change"), k("Model changes")],
  Signal: [k("Signal"), k("Signals")],
  Source: [k("Source"), k("Sources")],
  Sync: [k("Sync"), k("Syncs")],
};
const ownTypes = new Set<string>();

/** Takes what the catalog says its names are read as. The last catalog is the one that counts. */
export function learnNames(types: Pick<TypeInfo, "name" | "label" | "members" | "builtin">[]) {
  saidNames.clear();
  saidTypes.clear();
  ownTypes.clear();
  for (const type of types) {
    if (type.label) saidTypes.set(type.name, type.label);
    if (type.builtin && OWN_TYPES[type.name]) ownTypes.add(type.name);
    for (const member of type.members) {
      for (const [value, words] of Object.entries(member.value_labels ?? {})) if (!saidNames.has(value)) saidNames.set(value, words);
    }
  }
  // A field's own words win over a value's that's spelled the same.
  for (const type of types) for (const member of type.members) if (member.label) saidNames.set(member.name, member.label);
}

/** `payment_terms_days`, in days, reads as "Payment terms", because the value already says days. */
export function label(name: string, unit?: string): string {
  const said = saidNames.get(name);
  if (said) return sentence(said);
  let words = name.replace(/_/g, " ").trim();
  if (unit && words.endsWith(` ${unit}`)) {
    words = words.slice(0, -unit.length - 1);
  }
  return sentence(words);
}

/** A level as people read it: `internal` is "Internal". */
export const levelName = (level?: string | null): string => sentence(level ?? "");

/** A clearance as people read it: its level, then its compartments. */
export const clearanceName = (level: string, compartments: string[]): string => [levelName(level), ...compartments].join(", ");

/** The id a person knows a record by, or nothing for one Sepia made up itself, such as `sepia:1-0`. */
export const knownId = (id: string): string => (id.startsWith("sepia:") ? "" : id);

/** `SalesOrder` reads as "Sales order". */
export function typeLabel(name: string): string {
  if (ownTypes.has(name)) return t(OWN_TYPES[name][0]);
  const said = saidTypes.get(name);
  if (said) return sentence(said);
  return sentence(name.replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase());
}

export function typePlural(name: string): string {
  if (ownTypes.has(name)) return t(OWN_TYPES[name][1]);
  const one = typeLabel(name);
  // English endings are for words in Latin letters: a name in another script, or with its accents, stays as it is.
  if (/[^\x00-\x7F]/.test(one)) return one;
  if (/(s|x|ch|sh)$/.test(one)) return `${one}es`;
  if (/[^aeiou]y$/.test(one)) return `${one.slice(0, -1)}ies`;
  return `${one}s`;
}

export function memberOf(type: TypeInfo | undefined, name: string): Member | undefined {
  return type?.members.find((m) => m.name === name);
}

/** A record's address, as `Type/id`. */
export function recordPath(object: string): string {
  const slash = object.indexOf("/");
  return `/explore/${object.slice(0, slash)}/${encodeURIComponent(object.slice(slash + 1))}`;
}

/** A record's id, from its address: `SalesOrder/SO-1` is `SO-1`. */
export const idOf = (object: string): string => object.slice(object.indexOf("/") + 1);

/** A record's type, from its address: `SalesOrder/SO-1` is a `SalesOrder`. */
export const typeOf = (object: string): string => object.slice(0, object.indexOf("/"));

/** A record's dossier, as it stood at a time when one is given, such as when an agent read it. */
export function asOfPath(object: string, at?: string | null): string {
  return at ? `${recordPath(object)}?as_of=${encodeURIComponent(at)}` : recordPath(object);
}

type Formats = { numbers: Intl.NumberFormat; amounts: Intl.NumberFormat; dates: Intl.DateTimeFormat; times: Intl.DateTimeFormat; utc: Intl.DateTimeFormat; ago: Intl.RelativeTimeFormat };

// Each locale's formats are made once, the first time they're needed.
const formats = new Map<string, Formats>();

function formatsFor(at: string): Formats {
  let f = formats.get(at);
  if (!f) {
    const time = { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" } as const;
    f = {
      numbers: new Intl.NumberFormat(at, { maximumFractionDigits: 2 }),
      amounts: new Intl.NumberFormat(at, { minimumFractionDigits: 2, maximumFractionDigits: 2 }),
      dates: new Intl.DateTimeFormat(at, { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" }),
      times: new Intl.DateTimeFormat(at, time),
      utc: new Intl.DateTimeFormat(at, { ...time, timeZone: "UTC" }),
      ago: new Intl.RelativeTimeFormat(at, { numeric: "always" }),
    };
    formats.set(at, f);
  }
  return f;
}

/** A number in the reader's locale, with at most two decimals: "1,234.5" in English, "1.234,5" in German. */
export function formatNumber(value: number): string {
  return formatsFor(locale()).numbers.format(value);
}

/** An amount with its currency after it, as both locales write a code: "1,234.00 EUR", or "1.234,00 EUR". */
export function formatAmount(amount: number | string, currency: string): string {
  return `${formatsFor(locale()).amounts.format(Number(amount))} ${currency}`;
}

/** An amount short enough for a row that sums up many: "1.83M USD", or in full under a million, "113,715 USD". */
export function formatShort(amount: number, currency: string): string {
  if (Math.abs(amount) < 1_000_000) return `${new Intl.NumberFormat(locale(), { maximumFractionDigits: 0 }).format(amount)} ${currency}`;
  return `${new Intl.NumberFormat(locale(), { notation: "compact", maximumSignificantDigits: 3 }).format(amount)} ${currency}`;
}

// What a table says a thousand times over is formatted by one formatter each, made the first time it's needed.
const tabled = new Map<string, Intl.NumberFormat | Intl.DateTimeFormat>();

function once<T extends Intl.NumberFormat | Intl.DateTimeFormat>(key: string, make: (at: string) => T): T {
  const at = locale();
  const kept = tabled.get(`${at} ${key}`) as T | undefined;
  if (kept) return kept;
  const made = make(at);
  tabled.set(`${at} ${key}`, made);
  return made;
}

/** An amount as a table has it, with its currency's own sign: "$12,345", or "$4.35" when `exact`. */
export function formatMoney(amount: number, currency: string, exact: boolean): string {
  if (!/^[A-Z]{3}$/.test(currency)) return formatAmount(amount, currency);
  const digits = exact ? 2 : 0;
  return once(`${currency} ${digits}`, (at) => new Intl.NumberFormat(at, { style: "currency", currency, currencyDisplay: "narrowSymbol", minimumFractionDigits: digits, maximumFractionDigits: digits })).format(amount);
}

/** What a column comes to, short enough to stand under it: "7,079", "50.2M" or "$1.83M". */
export function formatFigure(value: number, currency?: string): string {
  const big = Math.abs(value) >= 1_000_000;
  const small = Math.abs(value) < 100 && !Number.isInteger(value);
  const size: Intl.NumberFormatOptions = big ? { notation: "compact", maximumSignificantDigits: 3 } : { maximumFractionDigits: small ? 1 : 0 };
  const money: Intl.NumberFormatOptions = currency && /^[A-Z]{3}$/.test(currency) ? { style: "currency", currency, currencyDisplay: "narrowSymbol", ...(big ? {} : { minimumFractionDigits: 0 }) } : {};
  return once(`figure ${currency ?? ""} ${big} ${small}`, (at) => new Intl.NumberFormat(at, { ...money, ...size })).format(value);
}

/** A day as a table has it: "3 Mar", with its year apart when it isn't this one. */
export function dayWords(value: string): { day: string; year?: string } {
  const utc = isDay(value);
  const at = utc ? new Date(`${value}T00:00:00Z`) : momentOf(value);
  const day = once(utc ? "day utc" : "day", (l) => new Intl.DateTimeFormat(l, { day: "numeric", month: "short", ...(utc ? { timeZone: "UTC" } : {}) })).format(at);
  const year = utc ? at.getUTCFullYear() : at.getFullYear();
  return year === new Date().getFullYear() ? { day } : { day, year: String(year) };
}

/** A month such as `2026-03`: "Mar 2026". */
export const monthWords = (month: string): string =>
  once("month", (at) => new Intl.DateTimeFormat(at, { month: "short", year: "numeric", timeZone: "UTC" })).format(new Date(`${month}-01T00:00:00Z`));

/** The days from one up to, but not including, another: "2026", "Mar 2026", "Mar – May 2026" or "3 Mar – 9 Mar". */
export function spanWords(from: string, to: string): string {
  const last = new Date(new Date(`${to}T00:00:00Z`).getTime() - 86_400_000).toISOString().slice(0, 10);
  if (from.endsWith("-01") && to.endsWith("-01")) {
    const [first, end] = [from.slice(0, 7), last.slice(0, 7)];
    if (from.endsWith("-01-01") && to.endsWith("-01-01")) return first.slice(0, 4) === end.slice(0, 4) ? first.slice(0, 4) : `${first.slice(0, 4)} – ${end.slice(0, 4)}`;
    return first === end ? monthWords(first) : `${monthWords(first)} – ${monthWords(end)}`;
  }
  return from === last ? formatDate(from) : `${formatDate(from)} – ${formatDate(last)}`;
}

/** A share from 0 to 1 as a percentage, or a dash when there's nothing to share. */
export const formatShare = (share: number | null | undefined): string => (share == null ? "–" : `${Math.round(share * 100)}%`);

/** A file's size: "340 KB", "1.2 MB", or a dash when it isn't known. */
export function formatBytes(n: number | null | undefined): string {
  if (n == null) return "—";
  if (n >= 1e12) return `${(n / 1e12).toFixed(1)} TB`;
  if (n >= 1e9) return `${(n / 1e9).toFixed(2)} GB`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)} MB`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} KB`;
  return `${n} B`;
}

/** Several things as a sentence has them: "Orders, Invoices and Suppliers". */
export function andList(items: string[]): string {
  if (items.length <= 1) return items.join("");
  return t("{list} and {last}", { list: items.slice(0, -1).join(", "), last: items[items.length - 1] });
}

const isDay = (value: string): boolean => /^\d{4}-\d{2}-\d{2}$/.test(value);
const hasZone = (time: string): boolean => /:.*(Z|[+-]\d{2}(:?\d{2})?)$/.test(time);

/** The moment a time is, as the store writes it, `2026-11-02 15:11:20.12+00`, or as a value has it,
 * `2026-11-02T15:11:20+00:00`. */
export function momentOf(at: string): Date {
  return new Date(at.replace(" ", "T").replace(/([+-]\d{2})$/, "$1:00") + (hasZone(at) ? "" : "Z"));
}

/** A date, or a date and time, in the reader's locale: "2 Nov 2026", or "2. Nov. 2026" in German. A date is the same
 * day everywhere, and a time is in the reader's own zone. A time that says no zone, such as text from a source, reads
 * as it's written. */
export function formatDate(value: string): string {
  const f = formatsFor(locale());
  if (isDay(value)) return f.dates.format(new Date(`${value}T00:00:00Z`));
  return (hasZone(value) ? f.times : f.utc).format(momentOf(value));
}

/** The same in UTC, for a page that's passed on to people in other zones and says so. */
export function formatUtc(value: string): string {
  return isDay(value) ? formatDate(value) : formatsFor(locale()).utc.format(momentOf(value));
}

/** A time as the store writes it, such as `2026-11-02 15:11:20.12+00`. */
export function formatStamp(at: string): string {
  return formatDate(at);
}

/** Only the day a moment was, on the reader's own calendar. */
export function formatDay(at: string): string {
  return formatWhen(momentOf(at), { day: "numeric", month: "short", year: "numeric" });
}

/** Other dates and times in the reader's locale, with options of their own, such as a weekday or only the hour. */
export function formatWhen(at: Date, options: Intl.DateTimeFormatOptions): string {
  return new Intl.DateTimeFormat(locale(), options).format(at);
}

/** A time as the store writes it, by how near it is: today as its hour, yesterday as "Yesterday", then its date, with
 * the year once it's another one. */
export function whenWords(at: string): string {
  const then = momentOf(at);
  const now = new Date();
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(now) - day(then)) / 86_400_000);
  if (days === 0) return formatWhen(then, { hour: "2-digit", minute: "2-digit" });
  if (days === 1) return t("Yesterday");
  return formatWhen(then, { day: "numeric", month: "short", ...(then.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }) });
}

/** Lowercase for the app's own words in the reader's language. German nouns keep their capital, so they're left. */
export function lower(words: string): string {
  return language() === "de" ? words : words.toLowerCase();
}

export function isDateLike(value: string): boolean {
  return /^\d{4}-\d{2}-\d{2}([T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})?)?$/.test(value);
}

export function isRecordRef(value: unknown): boolean {
  return typeof value === "string" && /^[A-Z][A-Za-z0-9]*\/.+/.test(value);
}

/** How long ago a time was, in the largest whole unit: "just now", "4 minutes ago", "3 hours ago", "2 days ago". */
export function ago(at: string, now: number = Date.now()): string {
  const then = momentOf(at).getTime();
  const minutes = Math.floor((now - then) / 60000);
  if (minutes < 1) return t("just now");
  const say = formatsFor(locale()).ago;
  if (minutes < 60) return say.format(-minutes, "minute");
  if (minutes < 60 * 24) return say.format(-Math.floor(minutes / 60), "hour");
  return say.format(-Math.floor(minutes / (60 * 24)), "day");
}

/** Which of a noun's two forms a count takes, by the plural rules of the reader's language: "1 spreadsheet",
 * "2 spreadsheets", and in German "1 Tabelle", "2 Tabellen". */
function pluralForm(n: number, one: string, many = `${one}s`): string {
  const at = locale();
  let rules = PLURAL_RULES.get(at);
  if (!rules) PLURAL_RULES.set(at, (rules = new Intl.PluralRules(at)));
  return rules.select(n) === "one" ? one : many;
}
const PLURAL_RULES = new Map<string, Intl.PluralRules>();

/** The first sentence of what something means, where a line has room for one. */
export const firstSentence = (meaning: string): string => meaning.trim().split(/(?<=[.!?])\s/)[0] ?? "";

/** A count with its noun: "1 record", "3 records". The noun is given in the reader's language, through `t()` for the
 * app's own words, or as the model wrote it. */
export function plural(n: number, one: string, many = `${one}s`): string {
  return `${formatNumber(n)} ${pluralForm(n, one, many)}`;
}

/** A measure's value as it reads: whole days and counts, an amount with its currency, a share as a decimal. */
export function measureText(value: unknown, returns?: string): string {
  if (value === null || value === undefined) return "–";
  if (value && typeof value === "object" && "amount" in value) {
    const m = value as { amount: number; currency: string };
    return formatAmount(m.amount, m.currency);
  }
  if (typeof value !== "number") return String(value);
  if (returns === "integer") return value.toLocaleString(locale());
  return value.toLocaleString(locale(), { maximumFractionDigits: Math.abs(value) >= 10 ? 0 : 1 });
}

/** A model's name without the folder some providers list it in. */
export const shortModel = (model: string) => model.replace(/^(accounts\/fireworks\/)?models\//, "");
