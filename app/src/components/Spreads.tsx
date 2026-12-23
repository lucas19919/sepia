// How each property's values spread over a set, as bars to click. Each click adds a condition, shown as a chip that can
// be taken away, so narrowing is clicking rather than writing an expression. A property that has conditions of its own
// is counted without them, so another of its values can be added. Every count is what the reader may read.

import type { ReactNode } from "react";
import { tool, type Me, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { formatDate, formatNumber } from "../format";
import { t } from "../i18n";
import { columnLabel, kindOf, rangeWords, resolve, stateQuery, type ListState, type Row } from "../listquery";
import { Withheld } from "./Value";

type SpreadValue = { value: unknown; title?: unknown; count: number };
type SpreadRange = { from: number | string; to: number | string; count: number };
type Spread = {
  by: string;
  withheld?: boolean;
  cant_spread?: string;
  values?: SpreadValue[];
  more?: { values: number; count: number };
  ranges?: SpreadRange[];
  date?: boolean;
  whole?: boolean;
  empty?: number;
  withheld_count?: number;
};

/** What one bar stands for: a value, a range, or no value. */
type Pick = { value?: unknown; range?: SpreadRange; empty?: boolean };

const isWithheld = (v: unknown) => !!v && typeof v === "object" && (v as { withheld?: unknown }).withheld === true;
const plainText = (v: unknown) => (v && typeof v === "object" && "untrusted_text" in v ? String((v as { untrusted_text: unknown }).untrusted_text) : String(v));
const isAddress = (v: unknown): v is string => typeof v === "string" && /^[A-Za-z_][A-Za-z0-9_]*\/.+$/.test(v);

/** The condition a bar stands for among `rows`, if it's there. */
function matching(me: Me, type: TypeInfo, rows: Row[], path: string, pick: Pick): Row | undefined {
  const kind = kindOf(resolve(me, type, path));
  const record = isAddress(pick.value) && resolve(me, type, path)?.kind === "link";
  return rows.find((r) => {
    if (r.path !== path) return false;
    if (pick.empty || pick.value === null) return r.op === "empty";
    if (pick.range) return r.op === "range" && r.value === String(pick.range.from) && r.to === String(pick.range.to);
    if (record) return r.op === "is" && r.value === pick.value;
    if (kind === "enum") return r.op === "in" && (r.values ?? []).includes(String(pick.value));
    return r.op === "==" && r.value === String(pick.value);
  });
}

/** The rows with the bar's condition added, or taken away if it's there already. */
function toggled(me: Me, type: TypeInfo, rows: Row[], path: string, pick: Pick): Row[] {
  const on = matching(me, type, rows, path, pick);
  const value = String(pick.value);
  if (on) {
    if (on.op === "in" && (on.values ?? []).length > 1) return rows.map((r) => (r === on ? { ...r, values: (r.values ?? []).filter((v) => v !== value) } : r));
    return rows.filter((r) => r !== on);
  }
  if (pick.empty || pick.value === null) return [...rows, { path, op: "empty", value: "" }];
  if (pick.range) return [...rows, { path, op: "range", value: String(pick.range.from), to: String(pick.range.to) }];
  if (isAddress(pick.value) && resolve(me, type, path)?.kind === "link") return [...rows, { path, op: "is", value }];
  if (kindOf(resolve(me, type, path)) === "enum") {
    const existing = rows.find((r) => r.path === path && r.op === "in");
    if (existing) return rows.map((r) => (r === existing ? { ...r, values: [...(r.values ?? []), value] } : r));
    return [...rows, { path, op: "in", value: "", values: [value] }];
  }
  return [...rows, { path, op: "==", value }];
}

/**
 * `within` is a condition the counts are read inside without it showing as one, such as an analysis's period, and `by`
 * names what to count by when it isn't the type's own choice. With `onBreakDown`, each property offers to become an
 * analysis's breakdown instead.
 */
export function Spreads({ me, type, state, onRows, onSignedOut, within, by, onBreakDown, label = t("How values spread"), foot, cards, rail }: {
  me: Me;
  type: TypeInfo;
  state: ListState;
  onRows: (rows: Row[]) => void;
  onSignedOut: () => void;
  within?: string;
  by?: string[];
  onBreakDown?: (path: string) => void;
  label?: string;
  foot?: string;
  /** Each spread on a card of its own, in a grid, the first across it. */
  cards?: boolean;
  /** The spreads one under another, in a narrow column beside a list's rows, as its Filter rail shows them. */
  rail?: boolean;
}) {
  const rows = state.rows ?? [];
  const query = stateQuery(me, type, state);
  const inside = (filter?: string) => [filter, within].filter(Boolean).map((f) => (within ? `(${f})` : f)).join(" && ") || undefined;
  const set = { type: type.name, filter: inside(query.filter), via: query.via, flagged: query.flagged, text: query.text, ids: query.ids, by };
  const read = useLoad<Spread[]>(
    async () => {
      const all: { spreads: Spread[] } = await tool("spread", set);
      const narrowedBy = [...new Set(rows.map((r) => r.path))].filter((p) => all.spreads.some((s) => s.by === p));
      const without = await Promise.all(
        narrowedBy.map((p) =>
          tool("spread", { ...set, filter: inside(stateQuery(me, type, { ...state, rows: rows.filter((r) => r.path !== p) }).filter), by: [p] }).then((r: { spreads: Spread[] }) => r.spreads[0]),
        ),
      );
      return all.spreads.map((s) => without.find((w) => w?.by === s.by) ?? s);
    },
    [JSON.stringify(set), JSON.stringify(rows)],
    onSignedOut,
  );

  const bar = (path: string, key: string, text: ReactNode, count: number, most: number, pick: Pick, disabled = false) => {
    const on = !disabled && !!matching(me, type, rows, path, pick);
    return (
      <button key={key} type="button" className={`bar${on ? " on" : ""}`} aria-pressed={on} disabled={disabled} onClick={() => onRows(toggled(me, type, rows, path, pick))}>
        {/* The values are the firm's own words. */}
        <span data-said>{text}</span>
        <span className="n">{formatNumber(count)}</span>
        <span className="fill" style={{ width: `${Math.round((count / Math.max(1, most)) * 100)}%` }} />
      </button>
    );
  };

  if (cards || rail) {
    // Values by name as bars and values in order as columns, those in order first, over dates where there is one. As
    // cards, each spread is one, the first the full width, as a line of columns reads best wide; in a rail, they stand
    // one under another.
    const shown = (read.data ?? []).filter((sp) => !sp.cant_spread);
    const ranged = (sp: Spread) => Boolean(sp.ranges?.length);
    const ordered = [...shown.filter((sp) => sp.date), ...shown.filter((sp) => !sp.date && ranged(sp)), ...shown.filter((sp) => !ranged(sp))];
    return (
      <section className={rail ? "ex-spreads" : "pv-cards"} aria-label={label}>
        {read.problem ? <p className={`problem ${rail ? "ex-spread" : "pv-card wide"}`}>{read.problem}</p> : null}
        {ordered.map((spread, at) => {
          const m = resolve(me, type, spread.by);
          const name = columnLabel(spread.by, m?.unit);
          const box = rail ? "ex-spread" : "pv-card";
          const wide = at === 0 && !rail ? " wide" : "";
          if (spread.withheld) {
            return (
              <div key={spread.by} className={`${box}${wide}`} role="group" aria-label={name}>
                <h2 data-said>{name}</h2>
                <div className="pv-in"><Withheld /></div>
              </div>
            );
          }
          const counts = [...(spread.values ?? []).map((v) => v.count), ...(spread.ranges ?? []).map((r) => r.count), spread.empty ?? 0];
          const most = Math.max(1, ...counts);
          const share = (n: number) => `${Math.max(2, Math.round((n / most) * 100))}%`;
          const words = (v: SpreadValue) =>
            v.value === null ? t("Empty") : typeof v.value === "boolean" ? (v.value ? t("Yes") : t("No")) : v.title !== undefined && v.title !== null ? plainText(v.title) : plainText(v.value);
          const rangeName = (r: SpreadRange) => (spread.date ? formatDate(String(r.from)) : rangeWords(spread.whole ? "integer" : "decimal", String(r.from), String(r.to)));
          const ranges = spread.ranges ?? [];
          return (
            <div key={spread.by} className={`${box}${wide}`} role="group" aria-label={name}>
              <h2 data-said>{name}</h2>
              {ranges.length ? (
                <div className="pv-in">
                  <div className="pv-cols">
                    {ranges.map((r, i) => {
                      const on = !!matching(me, type, rows, spread.by, { range: r });
                      return (
                        <button
                          key={i}
                          type="button"
                          className={on ? "on" : undefined}
                          aria-pressed={on}
                          aria-label={`${rangeName(r)}: ${formatNumber(r.count)}`}
                          data-tip={`${rangeName(r)}: ${formatNumber(r.count)}`}
                          style={{ height: share(r.count) }}
                          onClick={() => onRows(toggled(me, type, rows, spread.by, { range: r }))}
                        />
                      );
                    })}
                  </div>
                  <div className="pv-axis">
                    <span>{rangeName(ranges[0]!)}</span>
                    {ranges.length > 2 ? <span>{rangeName(ranges[Math.floor(ranges.length / 2)]!)}</span> : null}
                    <span>{rangeName(ranges[ranges.length - 1]!)}</span>
                  </div>
                </div>
              ) : (
                <div className="pv-in pv-bars">
                  {(spread.values ?? []).map((v, i) => {
                    const hidden = isWithheld(v.value);
                    const on = !hidden && !!matching(me, type, rows, spread.by, { value: v.value });
                    return (
                      <button key={i} type="button" className={on ? "on" : undefined} aria-pressed={on} disabled={hidden} onClick={() => onRows(toggled(me, type, rows, spread.by, { value: v.value }))}>
                        <i style={{ width: share(v.count) }} />
                        {/* The values are the firm's own words. */}
                        <span data-said>{hidden ? <Withheld /> : words(v)}</span>
                        <span className="pv-n">{formatNumber(v.count)}</span>
                      </button>
                    );
                  })}
                  {spread.empty ? (
                    <button type="button" onClick={() => onRows(toggled(me, type, rows, spread.by, { empty: true }))}>
                      <i style={{ width: share(spread.empty) }} />
                      <span>{t("Empty")}</span>
                      <span className="pv-n">{formatNumber(spread.empty)}</span>
                    </button>
                  ) : null}
                  {spread.more ? <span className="meta">{t("+{n} more ({count})", { n: formatNumber(spread.more.values), count: formatNumber(spread.more.count) })}</span> : null}
                </div>
              )}
            </div>
          );
        })}
      </section>
    );
  }

  return (
    <aside aria-label={label}>
      {read.problem ? <p className="problem">{read.problem}</p> : null}
      {(read.data ?? []).filter((s) => !s.cant_spread).map((spread) => {
        const m = resolve(me, type, spread.by);
        const name = columnLabel(spread.by, m?.unit);
        const head = onBreakDown ? (
          <div className="spread-name spread-head">
            <span data-said>{name}</span>
            {!spread.withheld ? <button type="button" className="link-button" onClick={() => onBreakDown(spread.by)}>{t("Break down")}</button> : null}
          </div>
        ) : (
          <div className="spread-name" data-said>{name}</div>
        );
        if (spread.withheld) {
          return (
            <div key={spread.by} className="spread" role="group" aria-label={name}>
              {head}
              <Withheld />
            </div>
          );
        }
        const counts = [...(spread.values ?? []).map((v) => v.count), ...(spread.ranges ?? []).map((r) => r.count), spread.empty ?? 0, spread.withheld_count ?? 0];
        const most = Math.max(1, ...counts);
        const words = (v: SpreadValue) =>
          v.value === null ? t("Empty") : typeof v.value === "boolean" ? (v.value ? t("Yes") : t("No")) : v.title !== undefined && v.title !== null ? plainText(v.title) : plainText(v.value);
        return (
          <div key={spread.by} className="spread" role="group" aria-label={name}>
            {head}
            {(spread.values ?? []).map((v, i) =>
              isWithheld(v.value) ? bar(spread.by, `w${i}`, <Withheld />, v.count, most, {}, true) : bar(spread.by, `v${i}`, words(v), v.count, most, { value: v.value }),
            )}
            {(spread.ranges ?? []).map((r, i) =>
              bar(spread.by, `r${i}`, spread.date ? t("From {date}", { date: formatDate(String(r.from)) }) : rangeWords(spread.whole ? "integer" : "decimal", String(r.from), String(r.to)), r.count, most, { range: r }),
            )}
            {spread.empty ? bar(spread.by, "empty", t("Empty"), spread.empty, most, { empty: true }) : null}
            {spread.withheld_count ? bar(spread.by, "withheld", <Withheld />, spread.withheld_count, most, {}, true) : null}
            {spread.more ? <div className="meta">{t("+{n} more ({count})", { n: formatNumber(spread.more.values), count: formatNumber(spread.more.count) })}</div> : null}
          </div>
        );
      })}
      {read.data && foot ? <p className="meta spread-foot">{foot}</p> : null}
    </aside>
  );
}
