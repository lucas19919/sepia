// The values a field holds over a set, each with how many records have it, as lines to pick from. A column's head and the
// filter button both list them this way.

import { tool, type Me, type TypeInfo } from "./api";
import { formatFigure, formatNumber, label } from "./format";
import { t } from "./i18n";
import { pickedRow, rangeWords, stateQuery, togglePick, type ListState, type Pick } from "./listquery";
import { useLoad } from "./load";
import { amountOf, isWithheld, plainText } from "./values";
import type { Spread } from "./components/Spreads";
import type { Column, Signal } from "./components/TableCells";

/** The most values listed. The rest are found by typing. */
const MOST = 50;
/** More than this, and there's a field to find one in. */
const FEW = 12;

export type HeldLine = { key: string; words: string; size: number; says: string; on: boolean; pick?: () => void };

export type Held = {
  /** Nothing to show until it's read. */
  lines?: HeldLine[];
  /** The longest line's size, which the others are drawn against. */
  most: number;
  /** How many values aren't listed. */
  more?: number;
  /** Enough values that one is found by typing. */
  many: boolean;
  /** Names that are each on one record, which say nothing by being listed, so they're only there to be found. */
  each: boolean;
  /** The reader can't read them, or they don't count up. */
  none: boolean;
};

/** They're counted without what's picked of this field, so another can be added. `weigh` is the amount linked records are
 * ranked by, which says more than how many there are. */
export function useHeld(me: Me, type: TypeInfo, col: Column, state: ListState, go: (next: ListState) => void, { find, signals, weigh }: { find?: string; signals?: Signal[]; weigh?: string } = {}): Held {
  const rows = state.rows ?? [];
  const rule = col.kind === "signals";
  const query = stateQuery(me, type, rule ? { ...state, flagged: undefined } : { ...state, rows: rows.filter((r) => r.path !== col.path) });
  const asked = rule ? { ...query, columns: [], signals: true } : { ...query, by: [col.path], top: MOST, find: find || undefined, weigh };
  const read = useLoad<{ spreads?: Spread[]; signals?: Signal[] }>(() => (rule && signals && !state.flagged ? Promise.resolve({ signals }) : tool(rule ? "totals" : "spread", asked)), [JSON.stringify(asked)]);
  const spread = read.data?.spreads?.[0];
  const toggle = (pick: Pick) => () => go({ ...state, rows: togglePick(me, type, rows, col.path, pick) });
  const isOn = (pick: Pick) => !!pickedRow(me, type, rows, col.path, pick);
  const ranges = (spread?.ranges ?? []).filter((r) => r.count > 0);
  const lines: HeldLine[] = [
    ...(read.data?.signals ?? []).map((s) => ({ key: s.rule, words: label(s.rule), size: s.count ?? 0, says: formatNumber(s.count ?? 0), on: state.flagged === s.rule, pick: () => go({ ...state, flagged: state.flagged === s.rule ? undefined : s.rule }) })),
    ...(spread?.values ?? []).map((v, i) => {
      const hidden = isWithheld(v.value);
      const pick = v.value === null ? { empty: true } : { value: v.value };
      const amount = amountOf(v.sum);
      const currency = v.sum && typeof v.sum === "object" && "currency" in v.sum ? String(v.sum.currency) : undefined;
      const words = hidden ? t("Withheld") : v.value === null ? t("Empty") : typeof v.value === "boolean" ? (v.value ? t("Yes") : t("No")) : col.kind === "enum" ? label(plainText(v.value)) : plainText(v.title ?? v.value);
      return { key: `${i} ${words}`, words, size: amount ?? v.count, says: amount === undefined ? formatNumber(v.count) : formatFigure(amount, currency), on: !hidden && isOn(pick), pick: hidden ? undefined : toggle(pick) };
    }),
    ...(col.kind === "date" ? [...ranges].reverse() : ranges).map((range) => ({
      key: String(range.from),
      words: rangeWords(spread?.date ? "date" : spread?.whole ? "integer" : "decimal", String(range.from), String(range.to)),
      size: range.count,
      says: formatNumber(range.count),
      on: isOn({ range }),
      pick: toggle({ range }),
    })),
    ...(spread?.empty ? [{ key: "empty", words: t("Empty"), size: spread.empty, says: formatNumber(spread.empty), on: isOn({ empty: true }), pick: toggle({ empty: true }) }] : []),
  ];
  return {
    lines: read.data ? lines : undefined,
    most: Math.max(1, ...lines.map((l) => Math.abs(l.size))),
    more: spread?.more?.values,
    many: (spread?.values?.length ?? 0) > FEW || !!spread?.more,
    each: col.kind === "text" && !find && lines.length > FEW && lines.every((l) => l.size <= 1),
    none: !!read.problem || !!spread?.withheld || !!spread?.cant_spread,
  };
}
