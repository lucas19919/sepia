// The shapes an analysis is seen in: a table of its breakdown, the same as bars, a map when it breaks down by a place, a
// pivot by two things at once, and the line over time. Every number in them is a cell that opens its records as a set, read again at whoever opens it.
// Drawn from the system's tokens only.

import { Fragment, type ReactNode } from "react";
import { bucketWords, type Span } from "../analysis";
import { formatAmount, formatDate, formatWhen, label, lower, plural } from "../format";
import { locale, t } from "../i18n";
import { Withheld } from "./Value";
import { WorldMap, parsePlace, type LatLon } from "./WorldMap";

/** One number: the measure over some records, how many records, and the condition that picks them out, if it can be
 * opened. A group that's withheld can't be. */
export type Cell = { value: unknown; count: number; set: string | null };
export type Group = { group: unknown; title?: unknown; now: Cell; then?: Cell };
export type Point = { at: string; value: unknown; count: number; set: string | null };
export type Line = { group: unknown; points: Point[] };

/** What a cell was clicked for: the number, the words that say what it is, and where on the screen it is. */
export type Picked = { cell: Cell; who: string; when: string; at: DOMRect };

const isWithheld = (v: unknown) => !!v && typeof v === "object" && (v as { withheld?: unknown }).withheld === true;
const plainText = (v: unknown) => (v && typeof v === "object" && "untrusted_text" in v ? String((v as { untrusted_text: unknown }).untrusted_text) : String(v));

/** A measure's value as a number, for drawing: an amount's amount. */
export function numberOf(value: unknown): number | undefined {
  if (typeof value === "number") return value;
  if (value && typeof value === "object" && "amount" in value) return Number((value as { amount: unknown }).amount);
  return undefined;
}

/** A measure's value as it reads: whole days and counts, an amount with its currency, a share as a decimal. In the
 * reader's locale, or `fixed` in one format for a spreadsheet. */
export function valueText(value: unknown, returns?: string, fixed = false): string {
  if (value === null || value === undefined) return "–";
  if (value && typeof value === "object" && "amount" in value) {
    const m = value as { amount: number; currency: string };
    return fixed ? `${Number(m.amount).toLocaleString("en-GB", { minimumFractionDigits: 2, maximumFractionDigits: 2 })} ${m.currency}` : formatAmount(m.amount, m.currency);
  }
  if (typeof value !== "number") return String(value);
  const at = fixed ? "en-GB" : locale();
  if (returns === "integer") return value.toLocaleString(at);
  return value.toLocaleString(at, { maximumFractionDigits: Math.abs(value) >= 10 ? 0 : 1 });
}

/** A change between two values, signed, in the measure's own terms. */
export function changeText(now: unknown, then: unknown, returns?: string): string | undefined {
  const [a, b] = [numberOf(now), numberOf(then)];
  if (a === undefined || b === undefined) return undefined;
  const d = a - b;
  const text = valueText(Math.abs(d), returns === "integer" ? "integer" : "decimal");
  return d > 0 ? `+${text}` : d < 0 ? `−${text}` : "0";
}

/** What a group is called: a record's title, a choice's words, yes or no, none, or withheld. */
export function groupWords(group: Pick<Group, "group" | "title">): ReactNode {
  if (isWithheld(group.group)) return <Withheld />;
  return groupText(group);
}

/** A group's name in the reader's language, or `fixed` in English for a spreadsheet. */
export function groupText(group: Pick<Group, "group" | "title">, fixed = false): string {
  const { group: value, title } = group;
  if (isWithheld(value)) return fixed ? "Withheld" : t("Withheld");
  if (value === null || value === undefined) return fixed ? "None" : t("None");
  if (typeof value === "boolean") return fixed ? (value ? "Yes" : "No") : value ? t("Yes") : t("No");
  if (title !== undefined && title !== null) return plainText(title);
  const text = plainText(value);
  // A choice from the model reads as words, as `public_sector` reads "Public sector".
  return /^[a-z][a-z0-9_]*$/.test(text) ? label(text) : text;
}

/** A small bar for a table row: this period as the bar, the one compared as a mark. It's a drawing, not an icon, however
 * narrow its card. */
function RowBar({ now, then, most }: { now: unknown; then?: unknown; most: number }) {
  const x = (v: number) => Math.max(0, Math.min(160, (v / most) * 160));
  const [a, b] = [numberOf(now), numberOf(then)];
  return (
    <svg className="chart" viewBox="0 0 160 14" preserveAspectRatio="none" aria-hidden="true" data-drawing>
      <rect className="track" x="0" y="5" width="160" height="4" rx="2" />
      {a !== undefined ? <rect className="now" x="0" y="5" width={x(a).toFixed(1)} height="4" rx="2" /> : null}
      {b !== undefined ? <rect className="mark" x={(x(b) - 1).toFixed(1)} y="1" width="2" height="12" rx="1" /> : null}
    </svg>
  );
}

type Shared = {
  groups: Group[];
  total: { now: Cell; then?: Cell };
  returns?: string;
  heading: string;
  nowWords: string;
  thenWords?: string;
  noun: string;
  picked?: Cell;
  onPick: (picked: Picked) => void;
  onLine?: (key: string | undefined) => void;
};

export const keyOf = (group: unknown) => JSON.stringify(group ?? null);

export function BreakdownTable({ groups, total, returns, heading, nowWords, thenWords, noun, picked, onPick, onLine }: Shared) {
  const compared = !!total.then;
  const most = Math.max(1, ...groups.flatMap((g) => [numberOf(g.now.value) ?? 0, numberOf(g.then?.value) ?? 0]), numberOf(total.now.value) ?? 0, numberOf(total.then?.value) ?? 0) * 1.1;
  const cell = (c: Cell, text: ReactNode, who: string, when: string, extra = "") =>
    c.set ? (
      <td
        className={`end num cell${extra}${picked === c ? " on" : ""}`}
        tabIndex={0}
        onClick={(e) => onPick({ cell: c, who, when, at: e.currentTarget.getBoundingClientRect() })}
        onKeyDown={(e) => {
          if (e.key === "Enter") onPick({ cell: c, who, when, at: e.currentTarget.getBoundingClientRect() });
        }}
      >
        {text}
      </td>
    ) : (
      <td className={`end num${extra}`}>{text}</td>
    );
  const row = (g: Group | undefined, total_: { now: Cell; then?: Cell }) => {
    const who = g ? groupText(g) : t("Total");
    const key = g ? keyOf(g.group) : undefined;
    return (
      <tr key={key ?? "total"} className={g ? undefined : "total"} onMouseEnter={() => onLine?.(key)} onMouseLeave={() => onLine?.(undefined)}>
        <td>{g ? groupWords(g) : t("Total")}</td>
        <td className="barcol">
          <RowBar now={total_.now.value} then={total_.then?.value} most={most} />
        </td>
        {cell(total_.now, valueText(total_.now.value, returns), who, nowWords)}
        {compared && total_.then ? cell(total_.then, valueText(total_.then.value, returns), who, thenWords ?? "") : null}
        {compared ? <td className="end num">{changeText(total_.now.value, total_.then?.value, returns) ?? "–"}</td> : null}
        {cell(total_.now, total_.now.count.toLocaleString(locale()), who, nowWords)}
      </tr>
    );
  };
  return (
    <table className="table">
      <thead>
        <tr>
          <th>{heading}</th>
          <th className="barcol" />
          <th className="end">{nowWords}</th>
          {compared ? <th className="end">{thenWords}</th> : null}
          {compared ? <th className="end">{t("Change#noun")}</th> : null}
          <th className="end">{noun}</th>
        </tr>
      </thead>
      <tbody>
        {groups.map((g) => row(g, { now: g.now, then: g.then }))}
        {row(undefined, total)}
      </tbody>
    </table>
  );
}

export function BreakdownBars({ groups, total, returns, nowWords, thenWords, onPick }: Shared) {
  const all: Group[] = [...groups, { group: "__all__", title: t("Total"), now: total.now, then: total.then }];
  const compared = !!total.then;
  const [W, top, base] = [760, 28, 196];
  const gw = W / Math.max(1, all.length);
  const col = Math.min(compared ? 30 : 40, gw / (compared ? 2.6 : 1.6));
  const most = Math.max(1, ...all.flatMap((g) => [numberOf(g.now.value) ?? 0, numberOf(g.then?.value) ?? 0])) * 1.1;
  const y = (v: number) => base - (v / most) * (base - top);
  const bar = (g: Group, c: Cell, cls: string, when: string, x: number) => {
    const v = numberOf(c.value);
    if (v === undefined) return null;
    const who = g.group === "__all__" ? t("Total") : groupText(g);
    return (
      <g key={`${cls}${keyOf(g.group)}`}>
        <rect
          className={`${cls}${c.set ? " cell" : ""}`}
          x={x.toFixed(1)}
          y={y(v).toFixed(1)}
          width={col.toFixed(1)}
          height={(base - y(v)).toFixed(1)}
          rx="3"
          onClick={c.set ? (e) => onPick({ cell: c, who, when, at: (e.currentTarget as Element).getBoundingClientRect() }) : undefined}
        >
          <title>{`${who}, ${when}: ${valueText(c.value, returns)}`}</title>
        </rect>
        <text className="value" x={(x + col / 2).toFixed(1)} y={(y(v) - 6).toFixed(1)} textAnchor="middle">
          {valueText(c.value, returns)}
        </text>
      </g>
    );
  };
  return (
    <svg className="chart" viewBox={`0 0 ${W} 216`} role="img" aria-label={t("The breakdown as bars")}>
      <line className="grid" x1="0" y1={base} x2={W} y2={base} />
      {all.map((g, i) => {
        const cx = gw * i + gw / 2;
        return (
          <g key={keyOf(g.group)}>
            {compared && g.then ? bar(g, g.then, "then", thenWords ?? "", cx - col - 2) : null}
            {bar(g, g.now, "now", nowWords, compared ? cx + 2 : cx - col / 2)}
            <text className={g.group === "__all__" ? "group-label all" : "group-label"} x={cx.toFixed(1)} y={base + 20} textAnchor="middle">
              {groupText(g).slice(0, 18)}
            </text>
          </g>
        );
      })}
    </svg>
  );
}

/** A map chart: the measure broken down by a place, each place a circle whose area is its number. A group with no
 * place, or one withheld, has nowhere to go, so it's counted under the map instead of drawn. */
export function BreakdownMap({ groups, total, returns, nowWords, noun, picked, onPick }: Omit<Shared, "heading" | "onLine"> & { heading?: string }) {
  const placed = groups.map((g) => ({ g, at: parsePlace(g.group) })).filter((p): p is { g: Group; at: LatLon } => !!p.at);
  const elsewhere = groups.filter((g) => !parsePlace(g.group));
  const most = Math.max(1, ...placed.map((p) => numberOf(p.g.now.value) ?? 0));
  const left = elsewhere.reduce((n, g) => n + g.now.count, 0);
  if (!placed.length) return <p className="soft small">{t("No {things} with a place {period}.", { things: noun.toLowerCase(), period: lower(nowWords) })}</p>;
  return (
    <div className="map-chart">
      <WorldMap places={placed.map((p) => p.at)} label={t("The breakdown as a map")}>
        {(project) =>
          [...placed]
            .sort((a, b) => (numberOf(b.g.now.value) ?? 0) - (numberOf(a.g.now.value) ?? 0))
            .map(({ g, at }) => {
              const [cx, cy] = project(at);
              const v = numberOf(g.now.value) ?? 0;
              const who = groupText(g);
              const c = g.now;
              return (
                <circle
                  key={keyOf(g.group)}
                  className={`dot${picked && picked === c ? " on" : ""}`}
                  cx={cx.toFixed(1)}
                  cy={cy.toFixed(1)}
                  r={(2.5 + 10 * Math.sqrt(Math.max(0, v) / most)).toFixed(1)}
                  data-group={String(g.group)}
                  onClick={c.set ? (e) => onPick({ cell: c, who, when: nowWords, at: (e.currentTarget as Element).getBoundingClientRect() }) : undefined}
                >
                  <title>{`${who}, ${nowWords}: ${valueText(c.value, returns)}`}</title>
                </circle>
              );
            })
        }
      </WorldMap>
      <p className="meta">
        {t("{places}, {value} in all. A circle's area is its number.", { places: plural(placed.length, t("place"), t("places")), value: valueText(total.now.value, returns) })}
        {left ? ` ${t("{n} {things} with no place, or one you can't read, aren't drawn.", { n: left, things: noun.toLowerCase() })}` : ""}
      </p>
    </div>
  );
}

/** A pivot: the measure by two things at once, rows by the breakdown and columns by `across`, each row and column with
 * its total, all in the current period. Every number is a cell that opens its records as a set. */
export type PivotColumn = { group: unknown; title?: unknown; total: Cell };
export type PivotRow = { group: unknown; title?: unknown; total: Cell; cells: Cell[] };
export type Pivot = { across: string; columns: PivotColumn[]; columns_total: number; rows: PivotRow[]; rows_total: number };

export function PivotTable({ pivot, total, returns, heading, nowWords, picked, onPick }: {
  pivot: Pivot;
  total: Cell;
  returns?: string;
  heading: string;
  nowWords: string;
  picked?: Cell;
  onPick: (picked: Picked) => void;
}) {
  const cell = (c: Cell, who: string, extra = "") =>
    c.set ? (
      <td
        className={`end num cell${extra}${picked === c ? " on" : ""}`}
        tabIndex={0}
        onClick={(e) => onPick({ cell: c, who, when: nowWords, at: e.currentTarget.getBoundingClientRect() })}
        onKeyDown={(e) => {
          if (e.key === "Enter") onPick({ cell: c, who, when: nowWords, at: e.currentTarget.getBoundingClientRect() });
        }}
      >
        {valueText(c.value, returns)}
      </td>
    ) : (
      <td className={`end num${extra}`}>{valueText(c.value, returns)}</td>
    );
  if (!pivot.rows.length) return <p className="soft small">{t("Nothing in this period.")}</p>;
  return (
    <table className="table pivot" aria-label={t("The pivot")}>
      <thead>
        <tr>
          <th>{heading}</th>
          {pivot.columns.map((c) => (
            <th key={keyOf(c.group)} className="end">{groupWords(c)}</th>
          ))}
          <th className="end">{t("Total")}</th>
        </tr>
      </thead>
      <tbody>
        {pivot.rows.map((r) => (
          <tr key={keyOf(r.group)}>
            <td>{groupWords(r)}</td>
            {r.cells.map((c, i) => (
              <Fragment key={keyOf(pivot.columns[i]?.group)}>{cell(c, `${groupText(r)}, ${groupText(pivot.columns[i])}`)}</Fragment>
            ))}
            {cell(r.total, groupText(r), " pivot-total")}
          </tr>
        ))}
        <tr className="total">
          <td>{t("Total")}</td>
          {pivot.columns.map((c) => (
            <Fragment key={keyOf(c.group)}>{cell(c.total, groupText(c))}</Fragment>
          ))}
          {cell(total, t("Total"))}
        </tr>
      </tbody>
    </table>
  );
}

/** What a pivot leaves out, said under it: the rows and columns past the first. */
export function pivotMore(pivot: Pivot, rowsWord: string, columnsWord: string): string | undefined {
  const parts: string[] = [];
  if (pivot.rows_total > pivot.rows.length) parts.push(t("the first {n} of {total} {things}", { n: pivot.rows.length, total: pivot.rows_total, things: rowsWord }));
  if (pivot.columns_total > pivot.columns.length) parts.push(t("the first {n} of {total} {things}", { n: pivot.columns.length, total: pivot.columns_total, things: columnsWord }));
  return parts.length ? t("Showing {parts}, each in the totals.", { parts: parts.join(` ${t("and")} `) }) : undefined;
}

/** A round step for an axis: 1, 2 or 5 times a power of ten. */
function niceStep(range: number): number {
  const rough = Math.max(range / 4, 1e-9);
  const power = 10 ** Math.floor(Math.log10(rough));
  return [1, 2, 5, 10].map((m) => m * power).find((s) => s >= rough) ?? 10 * power;
}

export function OverTime({ step, buckets, total, lines, now, then, picked, highlight, onPick, onLine, returns, groupLabel }: {
  step: "month" | "week";
  buckets: string[];
  total: Point[];
  lines: (Line & { name: string; key: string })[];
  now?: Span;
  then?: Span;
  picked?: string;
  highlight?: string;
  onPick: (picked: Picked) => void;
  onLine: (key: string | undefined) => void;
  returns?: string;
  groupLabel: (key: string) => string;
}) {
  const [W, H, L, T, B, R] = [760, 238, 40, 30, 194, 612];
  const n = Math.max(1, buckets.length - 1);
  const x = (i: number) => L + (i * (R - L)) / n;
  const values = [...total, ...lines.flatMap((l) => l.points)].map((p) => numberOf(p.value)).filter((v): v is number => v !== undefined);
  const low = values.length ? Math.min(...values) : 0;
  const high = values.length ? Math.max(...values) : 1;
  const s = niceStep(Math.max(high - low, Math.abs(high) * 0.2, 1));
  const lo = Math.floor((low - s * 0.5) / s) * s;
  const hi = Math.ceil((high + s * 0.25) / s) * s;
  const y = (v: number) => B - ((v - Math.max(0, lo)) / (hi - Math.max(0, lo) || 1)) * (B - T);
  const ticks: number[] = [];
  for (let v = Math.max(0, lo); v <= hi + 1e-9 && ticks.length < 8; v += s) ticks.push(v);
  const index = (at: string) => buckets.indexOf(at);
  // A band behind the buckets a period covers, with a hairline of paper between two that touch.
  const band = (span: Span | undefined, words: string) => {
    if (!span) return null;
    const inside = buckets.map((b, i) => [b, i] as const).filter(([b]) => b < span.to && (buckets[index(b) + 1] ?? "9999") > span.from);
    if (!inside.length) return null;
    const [first, last] = [inside[0][1], inside[inside.length - 1][1]];
    const half = (R - L) / n / 2;
    const from = x(first) - half;
    const to = x(last) + half;
    return (
      <g key={words}>
        <rect className="band" x={(from + 1).toFixed(1)} y={T - 18} width={Math.max(0, to - from - 2).toFixed(1)} height={B - T + 18} />
        <text className="band-label" x={((from + to) / 2).toFixed(1)} y={T - 6} textAnchor="middle">
          {words}
        </text>
      </g>
    );
  };
  const path = (points: Point[]) => {
    const drawn = points.map((p) => [index(p.at), numberOf(p.value)] as const).filter(([i, v]) => i >= 0 && v !== undefined) as [number, number][];
    return drawn.map(([i, v], k) => `${k ? "L" : "M"}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join(" ");
  };
  const hl = highlight ?? picked;
  const dots = (points: Point[], who: string, on: boolean) =>
    points.map((p) => {
      const i = index(p.at);
      const v = numberOf(p.value);
      if (i < 0 || v === undefined) return null;
      const words = step === "week" ? t("the week of {day}", { day: formatDate(p.at) }) : t("in {month}", { month: formatWhen(new Date(`${p.at}T00:00:00Z`), { month: "short", year: "numeric", timeZone: "UTC" }) });
      return (
        <circle
          key={`${who}${p.at}`}
          className={`pt${on ? " on" : ""}`}
          cx={x(i).toFixed(1)}
          cy={y(v).toFixed(1)}
          r="4"
          onClick={p.set ? (e) => onPick({ cell: p, who, when: words, at: (e.currentTarget as Element).getBoundingClientRect() }) : undefined}
        >
          <title>{`${who}, ${words}: ${valueText(p.value, returns)}`}</title>
        </circle>
      );
    });
  const ordered = [...lines].sort((a, b) => (a.key === hl ? 1 : b.key === hl ? -1 : 0));
  // Each line's name at its end, nudged apart where two would overlap.
  const labels = [...lines, { key: "__all__", name: t("Total"), group: null, points: total }]
    .map((l) => {
      const last = [...l.points].reverse().find((p) => numberOf(p.value) !== undefined && index(p.at) >= 0);
      return last ? { l, y: y(numberOf(last.value)!) + 4 } : undefined;
    })
    .filter((v): v is { l: (typeof lines)[number]; y: number } => !!v)
    .sort((a, b) => a.y - b.y);
  labels.forEach((v, k) => {
    if (k && v.y - labels[k - 1].y < 14) v.y = labels[k - 1].y + 14;
  });
  return (
    <svg className="chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={t("Over time")}>
      {band(then, t("Compared"))}
      {band(now, t("This period"))}
      {ticks.map((v) => (
        <g key={v}>
          <line className="grid" x1={L} y1={y(v)} x2={x(n) + 10} y2={y(v)} />
          <text x={L - 8} y={y(v) + 4} textAnchor="end">
            {valueText(v, returns === "integer" ? "integer" : "decimal")}
          </text>
        </g>
      ))}
      {buckets.map((b, i) =>
        buckets.length <= 14 || i % 2 === 0 ? (
          <text key={b} x={x(i).toFixed(1)} y={B + 18} textAnchor="middle">
            {bucketWords(step, b)}
          </text>
        ) : null,
      )}
      {ordered.map((l) => (
        <g key={l.key}>
          <path className={`line${l.key === hl ? " on" : ""}`} d={path(l.points)} />
          <path className="line-hit" d={path(l.points)} onMouseEnter={() => onLine(l.key)} onMouseLeave={() => onLine(undefined)}>
            <title>{l.name}</title>
          </path>
        </g>
      ))}
      <path className={`line ${lines.length ? "all" : "on"}`} d={path(total)} />
      {ordered.filter((l) => l.key === hl).map((l) => dots(l.points, l.name, true))}
      {dots(total, t("All of them"), !lines.length)}
      {lines.length
        ? labels.map(({ l, y: ly }) => (
            <text key={l.key} className={`end-label${l.key === hl ? " on" : l.key === "__all__" ? " all" : ""}`} x={x(n) + 18} y={ly.toFixed(1)}>
              {l.key === "__all__" ? t("All of them") : groupLabel(l.key).slice(0, 18)}
            </text>
          ))
        : null}
    </svg>
  );
}
