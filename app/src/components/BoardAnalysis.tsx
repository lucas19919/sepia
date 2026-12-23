// An analysis on a board: the same analysis as on its page, read again at whoever looks at the board, as its whole,
// its breakdown as a table, bars or a map, over time, or pivoted. Its period is named, so it stays the same analysis from day
// to day. Any number opens its records as a set in Explore, and the analysis opens on its own page.

import { againstWords, buckets as bucketsOf, byLabel, periodLabel, periodWords, spanWords, type AgainstKey, type AnalysisState, type PeriodKey, type Span } from "../analysis";
import { setHref } from "../listquery";
import { navigate } from "../router";
import { typePlural } from "../format";
import { t } from "../i18n";
import { BreakdownBars, BreakdownMap, BreakdownTable, OverTime, PivotTable, changeText, groupText, keyOf, valueText, type Cell, type Group, type Line, type Picked, type Pivot, type Point } from "./AnalysisCharts";
import { Withheld } from "./Value";

/** What an analysis read gives, as far as a board draws it. */
export type AnalysisResult = {
  measure: string;
  type: string;
  withheld?: boolean;
  question_withheld?: boolean;
  needs?: { level: string; compartments: string[] };
  returns?: string;
  unit?: string;
  period?: Span;
  against?: Span;
  total?: { now: Cell; then?: Cell };
  groups?: Group[];
  over_time?: { step: "month" | "week"; from: string; to: string; total: Point[]; groups?: Line[] };
  pivot?: Pivot;
  /** Broken down by a place, so it's drawn as a map. */
  by_place?: boolean;
};

/** The arguments an analysis on a board is kept with: its question, its period named, and how the screen built it. */
export type AnalysisArgs = {
  measure: string;
  filter?: string;
  by?: string;
  across?: string;
  dated_by?: string;
  period?: PeriodKey | Span;
  against?: AgainstKey | Span;
  over_time?: { step: "month" | "week" };
  ui?: AnalysisState;
};

export const isAnalysis = (result: unknown): result is AnalysisResult =>
  !!result && typeof result === "object" && "measure" in result && "counts_only_what_you_may_read" in result;

export function BoardAnalysis({ kind, result, args }: { kind: string; result: AnalysisResult; args?: AnalysisArgs }) {
  if (result.withheld) {
    const needs = result.needs ? ` ${t("Needs {clearance}.", { clearance: [result.needs.level, ...result.needs.compartments].join(", ") })}` : "";
    return (
      <p className="soft small">
        <Withheld />{result.question_withheld ? "" : needs}
      </p>
    );
  }
  const total = result.total;
  if (!total) return <p className="soft small">{t("Nothing to show.")}</p>;
  const key = typeof args?.period === "string" ? args.period : undefined;
  const nowWords = key ? (key === "all" ? periodWords("all") : periodLabel(key)) : result.period ? spanWords(result.period) : periodWords("all");
  const against = typeof args?.against === "string" ? args.against : undefined;
  const thenWords = result.against ? (key && against ? againstWords(key, against) : spanWords(result.against)) : undefined;
  const noun = typePlural(result.type);
  const heading = args?.by ? byLabel(args.by) : "";
  // A number opens its records in Explore, where they're read again at whoever opens them.
  const open = (picked: Picked) => {
    if (picked.cell.set !== null) navigate(setHref({ type: result.type, filter: picked.cell.set }));
  };
  const shown = (() => {
    if (kind === "number") {
      const change = total.then ? changeText(total.now.value, total.then.value, result.returns) : undefined;
      return (
        <div>
          <button type="button" className="figure-cell chart-number" onClick={(e) => open({ cell: total.now, who: t("Total"), when: nowWords, at: e.currentTarget.getBoundingClientRect() })}>
            {valueText(total.now.value, result.returns)}
            {result.unit && total.now.value !== null && total.now.value !== undefined ? <span className="small muted"> {result.unit}</span> : null}
          </button>
          <div className="meta">{nowWords}{change && thenWords ? ` · ${t("{change} against {then}", { change, then: thenWords.replace(/^The/, "the") })}` : ""}</div>
        </div>
      );
    }
    // A pivot is kept as a table of an analysis with `across`.
    if ((kind === "table" || kind === "pivot") && result.pivot) {
      return <PivotTable pivot={result.pivot} total={total.now} returns={result.returns} heading={heading} nowWords={nowWords} onPick={open} />;
    }
    if (kind === "line" && result.over_time) {
      const o = result.over_time;
      const lines = (o.groups ?? []).map((l) => ({ ...l, key: keyOf(l.group), name: groupText({ group: l.group, title: result.groups?.find((g) => keyOf(g.group) === keyOf(l.group))?.title }) }));
      return (
        <OverTime
          step={o.step}
          buckets={bucketsOf(o.step, { from: o.from, to: o.to })}
          total={o.total}
          lines={lines}
          now={result.period}
          then={result.against}
          onPick={open}
          onLine={() => undefined}
          returns={result.returns}
          groupLabel={(k) => lines.find((l) => l.key === k)?.name ?? ""}
        />
      );
    }
    // A map is kept as bars of an analysis broken down by a place.
    if (result.groups && kind === "bars" && result.by_place) {
      return <BreakdownMap groups={result.groups} total={total} returns={result.returns} nowWords={nowWords} noun={noun} onPick={open} />;
    }
    if (result.groups && kind === "bars") {
      return <BreakdownBars groups={result.groups} total={total} returns={result.returns} heading={heading} nowWords={nowWords} thenWords={thenWords} noun={noun} onPick={open} />;
    }
    if (result.groups) {
      return <BreakdownTable groups={result.groups} total={total} returns={result.returns} heading={heading} nowWords={nowWords} thenWords={thenWords} noun={noun} onPick={open} />;
    }
    return <p className="soft small">{t("Nothing to show.")}</p>;
  })();
  return (
    <div className="board-analysis">
      <div className="board-analysis-body">{shown}</div>
    </div>
  );
}

/** An analysis read as rows of text for a spreadsheet: its breakdown with both periods, or its pivot. */
export function analysisCsv(result: AnalysisResult, cell: (text: string) => string): string {
  const text = (c?: Cell) => cell(valueText(c?.value, result.returns, true));
  if (result.pivot) {
    const p = result.pivot;
    const head = ["", ...p.columns.map((c) => groupText(c, true)), "Total"].map(cell).join(",");
    const rows = p.rows.map((r) => [cell(groupText(r, true)), ...r.cells.map(text), text(r.total)].join(","));
    return [head, ...rows, [cell("Total"), ...p.columns.map((c) => text(c.total)), text(result.total?.now)].join(",")].join("\n");
  }
  const then = !!result.total?.then;
  const head = then ? "Group,Value,Compared,Records" : "Group,Value,Records";
  const line = (name: string, now?: Cell, before?: Cell) => [cell(name), text(now), ...(then ? [text(before)] : []), String(now?.count ?? 0)].join(",");
  return [head, ...(result.groups ?? []).map((g) => line(groupText(g, true), g.now, g.then)), line("Total", result.total?.now, result.total?.then)].join("\n");
}
