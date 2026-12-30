// How each property's values spread over a set, as bars to click. Each click adds a condition, shown as a chip that can
// be taken away, so narrowing is clicking rather than writing an expression. A property that has conditions of its own
// is counted without them, so another of its values can be added. Every count is what the reader may read.

import { tool, type Me, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { formatDate, formatNumber } from "../format";
import { t } from "../i18n";
import { columnLabel, pickedRow, rangeWords, resolve, stateQuery, togglePick, type ListState, type Pick, type Row } from "../listquery";
import { Withheld } from "./Value";
import { isWithheld, plainText } from "../values";
import { Problem } from "../ui";

export type SpreadValue = { value: unknown; title?: unknown; count: number; sum?: unknown };
export type SpreadRange = { from: number | string; to: number | string; count: number };
export type Spread = {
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

/** How a set's values spread, one property under another, in the narrow column beside a list's rows. Those with values
 * in order come first as columns, over dates where there is one, and values by name follow as bars. */
export function Spreads({ me, type, state, by, onRows, onSignedOut }: { me: Me; type: TypeInfo; state: ListState; /** The fields to show, where an app names some. */ by?: string[]; onRows: (rows: Row[]) => void; onSignedOut: () => void }) {
  const rows = state.rows ?? [];
  const query = stateQuery(me, type, state);
  const set = { type: type.name, filter: query.filter || undefined, via: query.via, flagged: query.flagged, text: query.text, ids: query.ids };
  const read = useLoad<Spread[]>(
    async () => {
      const all: { spreads: Spread[] } = await tool("spread", by?.length ? { ...set, by } : set);
      const narrowedBy = [...new Set(rows.map((r) => r.path))].filter((p) => all.spreads.some((s) => s.by === p));
      const without = await Promise.all(
        narrowedBy.map((p) =>
          tool("spread", { ...set, filter: stateQuery(me, type, { ...state, rows: rows.filter((r) => r.path !== p) }).filter || undefined, by: [p] }).then((r: { spreads: Spread[] }) => r.spreads[0]),
        ),
      );
      return all.spreads.map((s) => without.find((w) => w?.by === s.by) ?? s);
    },
    [JSON.stringify(set), JSON.stringify(rows)],
    onSignedOut,
  );
  const shown = (read.data ?? []).filter((s) => !s.cant_spread);
  const ranged = (s: Spread) => Boolean(s.ranges?.length);
  const ordered = [...shown.filter((s) => s.date), ...shown.filter((s) => !s.date && ranged(s)), ...shown.filter((s) => !ranged(s))];
  return (
    <section className="explore-spreads" aria-label={t("How values spread")}>
      <Problem className="explore-spread">{read.problem}</Problem>
      {ordered.map((spread) => {
        const name = columnLabel(spread.by, resolve(me, type, spread.by)?.unit);
        return (
          <div key={spread.by} className="explore-spread" role="group" aria-label={name}>
            <h2 data-said>{name}</h2>
            <div className="card-body">
              {spread.withheld ? (
                <Withheld />
              ) : (
                <Counts spread={spread} isOn={(pick) => !!pickedRow(me, type, rows, spread.by, pick)} onPick={(pick) => onRows(togglePick(me, type, rows, spread.by, pick))} />
              )}
            </div>
          </div>
        );
      })}
    </section>
  );
}

function Counts({ spread, isOn, onPick }: { spread: Spread; isOn: (pick: Pick) => boolean; onPick: (pick: Pick) => void }) {
  const values = spread.values ?? [];
  const ranges = spread.ranges ?? [];
  const most = Math.max(1, ...values.map((v) => v.count), ...ranges.map((r) => r.count), spread.empty ?? 0);
  const share = (n: number) => `${Math.max(2, Math.round((n / most) * 100))}%`;
  if (ranges.length) {
    const rangeName = (r: SpreadRange) => (spread.date ? formatDate(String(r.from)) : rangeWords(spread.whole ? "integer" : "decimal", String(r.from), String(r.to)));
    return (
      <>
        <div className="spread-cols">
          {ranges.map((range, i) => {
            const on = isOn({ range });
            const words = `${rangeName(range)}: ${formatNumber(range.count)}`;
            return <button key={i} type="button" className={on ? "on" : undefined} aria-pressed={on} aria-label={words} data-tip={words} style={{ height: share(range.count) }} onClick={() => onPick({ range })} />;
          })}
        </div>
        <div className="spread-axis">
          <span>{rangeName(ranges[0]!)}</span>
          {ranges.length > 2 ? <span>{rangeName(ranges[Math.floor(ranges.length / 2)]!)}</span> : null}
          <span>{rangeName(ranges[ranges.length - 1]!)}</span>
        </div>
      </>
    );
  }
  const words = ({ value, title }: SpreadValue) => (value === null ? t("Empty") : typeof value === "boolean" ? (value ? t("Yes") : t("No")) : plainText(title ?? value));
  return (
    <div className="spread-bars">
      {values.map((v, i) => {
        const hidden = isWithheld(v.value);
        const on = !hidden && isOn({ value: v.value });
        return (
          <button key={i} type="button" className={on ? "on" : undefined} aria-pressed={on} disabled={hidden} onClick={() => onPick({ value: v.value })}>
            <i style={{ width: share(v.count) }} />
            {/* The values are the firm's own words. */}
            <span data-said>{hidden ? <Withheld /> : words(v)}</span>
            <span className="spread-count">{formatNumber(v.count)}</span>
          </button>
        );
      })}
      {spread.empty ? (
        <button type="button" onClick={() => onPick({ empty: true })}>
          <i style={{ width: share(spread.empty) }} />
          <span>{t("Empty")}</span>
          <span className="spread-count">{formatNumber(spread.empty)}</span>
        </button>
      ) : null}
      {spread.more ? <span className="meta">{t("+{n} more ({count})", { n: formatNumber(spread.more.values), count: formatNumber(spread.more.count) })}</span> : null}
    </div>
  );
}
