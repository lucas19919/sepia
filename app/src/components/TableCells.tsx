// What stands in a table of records: a cell for each kind of value, drawn so the eye finds what differs. An amount stands
// on a bar of its own size, a choice carries a mark whose shade says how rare it is, and what only repeats the row above
// is quiet. The same kinds say what a whole column comes to, under the table and beside each of its groups.

import type { CSSProperties, ReactNode } from "react";
import type { Me, TypeInfo } from "../api";
import { dayWords, formatAmount, formatDate, formatFigure, formatMoney, formatNumber, formatShare, label, lower, monthWords, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { columnLabel, kindOf, linkedName, resolve, SIGNALS } from "../listquery";
import { amountOf, isWithheld, plainText } from "../values";
import { SheetLink, Value, Withheld } from "./Value";

export type Signal = { rule: string; severity?: string | null; count?: number };

type Kind = "link" | "enum" | "yes_no" | "date" | "number" | "money" | "text" | "signals";

/** A column as the table draws it: what its values are, and how its head names them. */
export type Column = {
  path: string;
  kind: Kind;
  head: string;
  /** The unit, when the head's own words don't say it. */
  unit?: string;
  meaning?: string;
  values?: string[];
  /** The type a linked record is of, and where its name is read. */
  to?: string;
  name?: string;
  whole: boolean;
  /** Its numbers and dates stand at the right, under one another. */
  end: boolean;
  /** Kept with the record, rather than worked out for each, so the whole set's can be added up at once. */
  stored: boolean;
  /** What someone wrote, which can hold what the reader may not read, so it isn't sorted or narrowed by. */
  written: boolean;
};

/** What a column comes to over a set, as `totals` gives it. */
export type Total = {
  kind?: "number" | "money" | "dates" | "choice" | "yes_no" | "different";
  sum?: number | null;
  average?: number | null;
  min?: number | null;
  max?: number | null;
  high?: number | null;
  currency?: string | null;
  from?: string | null;
  to?: string | null;
  counts?: { value: string; count: number }[];
  yes?: number;
  no?: number;
  different?: number;
  /** How many of the records have nothing in it. */
  empty?: number;
  withheld?: boolean;
  too_slow?: boolean;
} | null;

export type Figure = "sum" | "average" | "max" | "min";

/** How the bars of a column are drawn: how far they reach either side of nothing. */
export type Scale = { below: number; above: number };

export function columnOf(me: Me, type: TypeInfo, path: string, named?: boolean): Column {
  if (path === SIGNALS) return { path, kind: "signals", head: t("Signals"), whole: false, end: false, stored: true, written: false };
  const m = resolve(me, type, path);
  const kind = kindOf(m);
  const linked = m?.kind === "link" ? m.to : me.catalog.types.some((x) => x.name === kind) ? kind : undefined;
  const is: Kind = linked ? "link" : kind === "enum" ? "enum" : kind === "boolean" ? "yes_no" : kind === "date" || kind === "timestamp" ? "date" : kind === "integer" || kind === "decimal" ? "number" : kind === "money" ? "money" : "text";
  // A linked record's name can go by its link: Supplier, rather than Supplier · Name.
  const link = named && path.includes(".") ? path.slice(0, path.lastIndexOf(".")) : undefined;
  const to = link ? me.catalog.types.find((x) => x.name === resolve(me, type, link)?.to) : undefined;
  const head = to && path.endsWith(`.${to.title}`) ? label(link!.split(".").pop()!) : columnLabel(path);
  return {
    path,
    kind: is,
    head,
    unit: m?.unit && !head.toLowerCase().includes(m.unit.toLowerCase()) ? m.unit : undefined,
    meaning: m?.meaning,
    values: m?.values,
    to: linked,
    name: linkedName(me, type, path),
    whole: kind === "integer",
    end: is === "number" || is === "money" || is === "date",
    stored: !path.includes(".") && (m?.kind === "property" || m?.kind === "link"),
    written: !!m?.written,
  };
}

const isEmpty = (v: unknown) => v === null || v === undefined || v === "" || (Array.isArray(v) && v.length === 0);

const linkOf = (v: unknown): { object: string; title: unknown } | undefined =>
  v && typeof v === "object" && "object" in v && typeof v.object === "string" ? { object: v.object, title: "title" in v ? v.title : undefined } : undefined;

/** A value in words: to copy, to measure a column by, and to read in full where its cell is too narrow. */
export function wordsOf(col: Column, v: unknown): string {
  if (isEmpty(v) || isWithheld(v)) return "";
  if (col.kind === "signals") return (v as Signal[]).map((s) => label(s.rule)).join(", ");
  if (col.kind === "money") return typeof v === "object" && "currency" in v! ? formatAmount(amountOf(v) ?? 0, String(v.currency)) : "";
  if (typeof v === "number") return formatNumber(v);
  if (typeof v === "boolean") return v ? t("Yes") : t("No");
  const link = linkOf(v);
  if (link) return plainText(link.title) || link.object.slice(link.object.indexOf("/") + 1);
  if (col.kind === "date") return formatDate(plainText(v));
  if (col.kind === "enum") return label(plainText(v));
  return plainText(v);
}

/** What a value is known by, to say whether the row above has the same. Only what's meant to repeat is quiet. */
export function repeats(col: Column, v: unknown): string | undefined {
  if (isEmpty(v) || isWithheld(v)) return undefined;
  if (col.kind === "link") return linkOf(v)?.object ?? plainText(v);
  return col.kind === "enum" || col.kind === "yes_no" || col.kind === "date" ? plainText(v) : undefined;
}

/** The scale a column's bars share. A few far above the rest would leave the others none, so they reach the end in a
 * stronger shade. Values that are all alike have no bars, which would say nothing. */
export function scaleOf(col: Column, total: Total | undefined): Scale | undefined {
  if (!total || (col.kind !== "money" && col.kind !== "number") || total.max == null || total.min == null) return undefined;
  const [min, max, high] = [Number(total.min), Number(total.max), Number(total.high ?? total.max)];
  if (min === max) return undefined;
  return { below: Math.max(0, -min), above: Math.max(0, high > 0 && max > 4 * high ? high : max) };
}

/** The most columns with bars. More of them, and none stands out. */
const MOST_BARS = 3;

export function scalesOf(columns: Column[], totals: Record<string, Total>, barred: string[]): Record<string, Scale> {
  return Object.fromEntries(columns.flatMap((col) => {
    const scale = barred.includes(col.path) ? scaleOf(col, totals[col.path]) : undefined;
    return scale ? [[col.path, scale]] : [];
  }));
}

/** The bar a number stands on, which leaves the number itself the end of its cell. */
export function Bar({ value, scale }: { value: number; scale: Scale }) {
  const all = scale.below + scale.above;
  if (!all) return null;
  const two = scale.below > 0 && scale.above > 0;
  const zero = scale.below > 0 ? (two ? Math.min(0.4, Math.max(0.08, scale.below / all)) : 1) : 0;
  const long = value < 0 ? Math.min(1, -value / scale.below) * zero : Math.min(1, value / (scale.above || 1)) * (1 - zero);
  const at = { "--from": value < 0 ? zero - long : zero, "--long": value ? Math.max(0.01, long) : 0 } as CSSProperties;
  return (
    <>
      <i className={value > scale.above || (two && value > 0) ? "size over" : "size"} style={at} aria-hidden="true" />
      {two ? <u style={{ "--from": zero } as CSSProperties} aria-hidden="true" /> : null}
    </>
  );
}

/** How the values of a column are shown: its bars, a choice's shades, and whether amounts need their cents. */
export type Drawn = { scale?: Scale; fig?: number; shades?: Map<string, number>; exact: boolean };

/** The room a column's longest number takes. Its bars have all that's left beside it. */
export const figRoom = (numbers: string[]): number => Math.ceil(Math.max(3, ...numbers.map((n) => n.length)) * 7.4);

/** A number in words as its cell shows it. */
export const numberWords = (n: number, currency: string | undefined, exact: boolean): string => (currency ? formatMoney(n, currency, exact) : formatNumber(n));

/** How many of a group's rows have a signal, by how bad it is, each in a place of its own so they stand under one another. */
function Raised({ signals }: { signals: Signal[] }) {
  return (
    <span className="raised" title={signals.map((s) => `${label(s.rule)} ${formatNumber(s.count ?? 0)}`).join(", ")}>
      {["high", "medium", "low"].map((severity) => {
        const worst = signals.find((s) => (s.severity ?? "low") === severity);
        return <span key={severity} className={`sig ${severity}`}>{worst ? <><i aria-hidden="true" />{formatNumber(worst.count ?? 0)}</> : null}</span>;
      })}
    </span>
  );
}

/** A signal by its worst, and how many more there are. */
export function SignalMark({ signal, more, count, quiet }: { signal: Signal; more?: number; count?: number; quiet?: boolean }) {
  return (
    <span className={`sig ${signal.severity ?? "low"}${quiet ? " same" : ""}`}>
      <i aria-hidden="true" />
      {count === undefined ? label(signal.rule) : <>{formatNumber(count)}<small>{label(signal.rule)}</small></>}
      {more ? <small>+{more}</small> : null}
    </span>
  );
}

/** One value in its cell. `same` says the row above has it too. */
export function Cell({ col, value, same, drawn, on, waiting }: { col: Column; value: unknown; same?: boolean; drawn: Drawn; on?: boolean; waiting?: ReactNode }) {
  const quiet = same ? " same" : "";
  const end = col.end ? "n" : "";
  if (waiting) return <td className={end}>{waiting}</td>;
  if (isWithheld(value)) return <td className={end}><Withheld /></td>;
  if (isEmpty(value)) return <td className={end} />;
  if (col.kind === "signals") {
    const all = value as Signal[];
    return <td title={all.length > 1 ? wordsOf(col, value) : undefined}><SignalMark signal={all[0]!} more={all.length - 1} quiet={same} /></td>;
  }
  if (col.kind === "money" || col.kind === "number") {
    const n = amountOf(value);
    if (n === undefined) return <td className="n"><Value value={value} /></td>;
    const currency = col.kind === "money" ? String((value as { currency?: unknown }).currency ?? "") : undefined;
    return (
      <td className={`n${drawn.scale ? " amt" : ""}${on ? " sel" : ""}`} style={drawn.scale ? ({ "--fig": `${drawn.fig}px` } as CSSProperties) : undefined} data-n={n} data-u={currency} title={currency ? wordsOf(col, value) : undefined}>
        {drawn.scale ? <Bar value={n} scale={drawn.scale} /> : null}
        <b>{numberWords(n, currency, drawn.exact)}</b>
      </td>
    );
  }
  if (col.kind === "date" && typeof value === "string") {
    const { day, year } = dayWords(value);
    return <td className={`n${quiet}`} title={formatDate(value)}>{day}{year ? <span className="yr"> {year}</span> : null}</td>;
  }
  if (typeof value === "boolean") return <td className={value && !same ? undefined : "same"}>{value ? t("Yes") : t("No")}</td>;
  if (col.kind === "enum") return <td className={`word${quiet}`}><i className={`shade-${Math.min(3, drawn.shades?.get(plainText(value)) ?? 0)}`} aria-hidden="true" />{label(plainText(value))}</td>;
  const link = linkOf(value);
  if (link) return <td className={quiet.trim() || undefined} title={wordsOf(col, value)}><SheetLink object={link.object}>{wordsOf(col, value)}</SheetLink></td>;
  return <td className={quiet.trim() || undefined} title={wordsOf(col, value) || undefined}><Value value={value} /></td>;
}

/** The shade each of a column's choices is marked by: the commonest is the quietest. */
export function shadesOf(total: Total | undefined): Map<string, number> | undefined {
  return total?.counts ? new Map(total.counts.map((c, i) => [c.value, i])) : undefined;
}

/** What a column of numbers is summed up by until someone picks another: rates, prices and spans of time by their average,
 * and what can be added by its sum. */
export function firstFigure(col: Column): Figure {
  const words = `${col.path} ${col.unit ?? ""}`.toLowerCase();
  return /(rate|ratio|percent|%|score|rating|price|cost|per_|_per|days|hours|minutes|age\b|lead_time|average|weight|size|level|year)/.test(words) ? "average" : "sum";
}

export const FIGURES: { figure: Figure; name: () => string; short: () => string | null }[] = [
  { figure: "sum", name: () => t("Sum"), short: () => null },
  { figure: "average", name: () => t("Average"), short: () => t("average") },
  { figure: "max", name: () => t("Largest"), short: () => t("largest") },
  { figure: "min", name: () => t("Smallest"), short: () => t("smallest") },
];

/** One of a column's figures, or nothing when its amounts are in currencies that can't be added. */
export function figureOf(total: Total | undefined, figure: Figure): string | undefined {
  const n = total?.[figure];
  return n === null || n === undefined ? undefined : formatFigure(Number(n), total?.currency ?? undefined);
}

/** What a column comes to over the whole set, for the line under the table. */
export function Comes({ col, total, count, figure, signals, room }: { col: Column; total: Total | undefined; count: number; figure: Figure; signals?: Signal[]; room?: number }) {
  if (col.kind === "signals") {
    const worst = signals?.[0];
    return worst ? <><span className={worst.severity === "high" ? "bad" : undefined}>{formatNumber(worst.count ?? 0)}</span><small>{label(worst.rule)}</small></> : null;
  }
  if (!total || total.withheld || total.too_slow || !count) return null;
  if (total.kind === "number" || total.kind === "money") {
    const words = figureOf(total, figure);
    const short = FIGURES.find((f) => f.figure === figure)?.short();
    return words === undefined ? null : <>{short ? <small className="lead">{short}</small> : null}{words}</>;
  }
  if (total.kind === "different") {
    if (!col.to || !total.different) return null;
    // Its column's name says what they are where there's no room to.
    const [n, words] = [formatNumber(total.different), lower(total.different === 1 ? typeLabel(col.to) : typePlural(col.to))];
    return <>{n}{room !== undefined && (n.length + words.length) * 6.6 + 26 > room ? null : <small>{words}</small>}</>;
  }
  if (total.kind === "choice") return total.counts?.length ? <>{formatShare(total.counts[0]!.count / count)}<small>{lower(label(total.counts[0]!.value))}</small></> : null;
  if (total.kind === "yes_no") return <>{formatNumber(total.yes ?? 0)}<small>{t("yes")}</small></>;
  if (total.kind === "dates" && total.from && total.to) {
    const [from, to] = [total.from.slice(0, 7), total.to.slice(0, 7)];
    if (from === to) return <>{monthWords(from)}</>;
    return from.slice(0, 4) === to.slice(0, 4) ? <>{monthWords(from).replace(/\s*\d{4}$/, "")} – {monthWords(to)}</> : <>{from.slice(0, 4)} – {to.slice(0, 4)}</>;
  }
  return null;
}

/** What a column comes to in one group. */
export function GroupCell({ col, total, count, figure, signals, scale, fig }: { col: Column; total: Total | undefined; count: number; figure: Figure; signals?: Signal[]; scale?: Scale; fig?: number }) {
  const end = col.end ? "n" : undefined;
  if (col.kind === "signals") return <td>{signals?.length ? <Raised signals={signals} /> : null}</td>;
  if (total?.withheld) return <td className={end}><Withheld /></td>;
  if (!total || total.too_slow) return <td className={end} />;
  if (total.kind === "number" || total.kind === "money") {
    const n = total[figure];
    if (n === null || n === undefined) return <td className="n" />;
    return (
      <td className={scale ? "n amt" : "n"} style={scale ? ({ "--fig": `${fig}px` } as CSSProperties) : undefined}>
        {scale ? <Bar value={Number(n)} scale={scale} /> : null}
        <b>{groupWords(Number(n), total.currency)}</b>
      </td>
    );
  }
  if (total.kind === "choice" && total.counts?.length) {
    const words = total.counts.map((c) => `${label(c.value)} ${formatNumber(c.count)}`).join(", ");
    return (
      <td title={words}>
        <span className="share" role="img" aria-label={words}>
          {total.counts.map((c, i) => <i key={c.value} className={`shade-${Math.min(3, i)}`} style={{ flexGrow: c.count }} />)}
        </span>
      </td>
    );
  }
  if (total.kind === "dates" && total.to) {
    const { day, year } = dayWords(total.to.slice(0, 10));
    return <td className="n same">{day}{year ? ` ${year}` : ""}</td>;
  }
  // How many different ones there are is enough, as its column says what they are. One for each row says nothing.
  if (total.kind === "different" && (total.different ?? 0) >= count) return <td className={end} />;
  return <td className={end ? `${end} same` : "same"}><Comes col={col} total={total} count={count} figure={figure} room={0} /></td>;
}

/** What a group's rows come to, in words. */
export const groupWords = (n: number, currency: string | null | undefined): string => (currency ? formatMoney(n, currency, Math.abs(n) < 100) : formatFigure(n));

/** Whether a column says something about a group of rows, beyond how many different ones it has. */
export const saysOfGroups = (col: Column): boolean => col.kind !== "link" && col.kind !== "text";

/** How much room a column needs, how little it can do with before the list scrolls sideways, and whether it has bars. */
export type Room = { need: number; least: number; bar: boolean };

/** The most a column's bars take. Any longer, and they stand far from what they're beside. */
const MOST_BAR = 168;
/** What figures and dates take, whatever a list's first ones are, so a column stays where it is as they come in. */
const FIXED: Partial<Record<Kind, number>> = { number: 68, money: 84, date: 76, yes_no: 52, signals: 168 };

/** The room a column needs by its name and the longest of what it shows, but for a few that are far longer than the rest. */
export function roomOf(col: Column | undefined, name: string, words: string[], bar: boolean): Room {
  const long = words.map((w) => w.length).sort((a, b) => a - b);
  // A record's own name is shown whole, where it can be.
  const typical = long.length ? long[Math.floor((long.length - 1) * (col ? 0.9 : 1))]! : 8;
  const head = Math.min(164, name.length * 6.3 + 34);
  // An average is named as one under its column.
  const least = col?.kind === "number" && firstFigure(col) === "average" ? 104 : ((col && FIXED[col.kind]) ?? 56);
  const text = Math.max(typical * (col ? 6.4 : 6.8) + (col?.kind === "enum" ? 44 : 24), least);
  const need = Math.round(Math.min(280, Math.max(head, text)));
  // A name can be cut, and a number can't.
  return { need, least: !col || col.kind === "link" || col.kind === "text" ? Math.min(need, 104) : col.kind === "signals" ? 160 : Math.round(Math.max(text, Math.min(head, 110))), bar };
}

/** Shares a table's width among its columns. Bars take what's left first, then names more than numbers, so a number stays
 * near what it's about. Where there's too little, names are cut before anything runs off the side. */
export function shareOf(rooms: Room[], width: number): number[] {
  const add = (all: number[]) => all.reduce((a, b) => a + b, 0);
  const wide = rooms.map((r) => r.need);
  const left = width - add(wide);
  if (left < 0) {
    const gives = rooms.map((r) => r.need - r.least);
    const part = Math.min(1, -left / (add(gives) || 1));
    return wide.map((w, i) => w - gives[i]! * part);
  }
  const bars = rooms.filter((r) => r.bar).length;
  const each = bars ? Math.min(MOST_BAR, left / bars) : 0;
  const weights = rooms.map((r) => (r.least < r.need ? r.need * 2 : r.need));
  const rest = (left - each * bars) / add(weights);
  return wide.map((w, i) => w + (rooms[i]!.bar ? each : 0) + weights[i]! * rest);
}

/** How many of the columns fit a width with none of them cut off at its side. */
export function fitting(rooms: Room[], width: number): number {
  let taken = 0;
  const over = rooms.findIndex((r) => (taken += r.least) > width);
  return over < 0 ? rooms.length : over;
}

/** The columns that keep room for bars: amounts first, then what can be large enough for its size to say something. */
export function barredOf(columns: Column[], records: { fields: Record<string, unknown> }[]): string[] {
  const large = (col: Column) => !col.whole || records.some((r) => Math.abs(amountOf(r.fields[col.path]) ?? 0) >= 1000);
  return [...columns.filter((c) => c.kind === "money"), ...columns.filter((c) => c.kind === "number" && firstFigure(c) === "sum" && large(c))].slice(0, MOST_BARS).map((c) => c.path);
}
