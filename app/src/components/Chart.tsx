// Drawing what a widget read: a number, bars or a line for a metric's groups, a list of records, the open flags, what
// waits on a decision, a small graph, or an analysis as its whole, its breakdown, over time or pivoted. Flat, straight
// lines with round ends, the same on every board.

import { Value, Withheld } from "./Value";
import { formatAmount, formatNumber, isDateLike, formatDate, label, recordPath, typePlural } from "../format";
import { Link, openSheet } from "../router";
import { RunRow, type Run } from "./Runs";
import { ChoiceRow, type Choice } from "./ChoiceRow";
import type { GEdge, GNode } from "./GraphCanvas";
import { t } from "../i18n";
import { BoardAnalysis, isAnalysis, type AnalysisArgs } from "./BoardAnalysis";
import { isWithheld, amountOf, plainText } from "../values";
import { Suspense, lazy } from "react";

export type ChartResult = {
  error?: string;
  message?: string;
  value?: unknown;
  earlier?: { value: unknown; days: number };
  groups?: { group: unknown; value: unknown; title?: unknown }[];
  groups_total?: number;
  type?: string;
  records?: { object: string; title: unknown; fields: Record<string, unknown> }[];
  flags?: { object: string; title: unknown; rule?: string; severity: string; opened_at: string }[];
  counts?: { type: string; kind: string; rule: string | null; severity: string; meaning?: string; open: number }[];
  runs?: Run[];
  /** The Decisions queue, when the widget reads `decisions`. */
  choices?: Choice[];
  more?: boolean;
  object?: string;
  title?: unknown;
  links?: { link: string; to: string; total?: number; records?: { object: string; title: unknown; flags?: { severity?: string | null }[] }[]; withheld?: boolean }[];
  total?: number;
};

const BARS_SHOWN = 12;

/** A group's name in the reader's language. */
function groupText(group: { group: unknown; title?: unknown }): string {
  const named = group.title ?? group.group;
  if (named === null || named === undefined) return t("None");
  return typeof named === "string" && isDateLike(named) ? formatDate(named) : plainText(named);
}

function NumberChart({ value, earlier }: { value: unknown; earlier?: { value: unknown; days: number } }) {
  if (isWithheld(value)) return <Withheld />;
  const now = amountOf(value);
  const then = earlier ? amountOf(earlier.value) : undefined;
  const change = now !== undefined && then !== undefined ? now - then : undefined;
  return (
    <div>
      <div className="chart-number">
        <Value value={value} />
      </div>
      {change !== undefined && earlier ? (
        <div className="meta">
          {t("{change} vs {days}d ago", { change: change === 0 ? t("No change") : `${change > 0 ? "+" : "−"}${formatNumber(Math.abs(change))}`, days: earlier.days })}
        </div>
      ) : null}
    </div>
  );
}

/** A line over time, for a metric grouped by month or year. */
export function Line({ result }: { result: ChartResult }) {
  const points = (result.groups ?? [])
    .filter((g) => typeof g.group === "string" && isDateLike(g.group as string) && amountOf(g.value) !== undefined)
    .sort((a, b) => String(a.group).localeCompare(String(b.group)));
  if (points.length < 2) return <Bars result={result} />;
  const values = points.map((g) => amountOf(g.value) ?? 0);
  const [low, high] = [Math.min(0, ...values), Math.max(...values)];
  const [w, h, pad] = [320, 120, 6];
  const x = (i: number) => pad + (i / (points.length - 1)) * (w - pad * 2);
  const y = (v: number) => h - pad - ((v - low) / (high - low || 1)) * (h - pad * 2);
  const path = points.map((_, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(values[i]).toFixed(1)}`).join(" ");
  return (
    <div>
      <svg className="line-chart" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" role="img" aria-label={t("Values over time")}>
        <path d={path} />
        {points.map((g, i) => (
          <circle key={i} cx={x(i)} cy={y(values[i])} r={2.5}>
            <title>{`${groupText(g)}: ${valueText(g.value)}`}</title>
          </circle>
        ))}
      </svg>
      <div className="line-axis meta">
        <span>{groupText(points[0])}</span>
        <span>{groupText(points[points.length - 1])}</span>
      </div>
    </div>
  );
}

/** Bars for a metric's groups, biggest first, or in order of time when the groups are dates. */
function Bars({ result }: { result: ChartResult }) {
  const groups = (result.groups ?? []).filter((g) => amountOf(g.value) !== undefined);
  const overTime = groups.length > 1 && groups.every((g) => typeof g.group === "string" && isDateLike(g.group));
  const shown = overTime ? [...groups].sort((a, b) => String(a.group).localeCompare(String(b.group))) : groups.slice(0, BARS_SHOWN);
  const highest = Math.max(...shown.map((g) => Math.abs(amountOf(g.value) ?? 0)), 0);
  const empty = (result.groups ?? []).length - groups.length;
  if (shown.length === 0) return <p className="quiet small">{t("Nothing to show.")}</p>;
  if (overTime) {
    return (
      <div className="column-chart" role="img" aria-label={t("Values over time")}>
        {shown.map((g, i) => (
          <div className="column" key={i} title={`${groupText(g)}: ${valueText(g.value)}`}>
            <div className="column-bar" style={{ height: `${highest ? (Math.abs(amountOf(g.value) ?? 0) / highest) * 100 : 0}%` }} />
            <div className="column-label">{groupText(g)}</div>
          </div>
        ))}
      </div>
    );
  }
  return (
    <div className="bars">
      {shown.map((g, i) => (
        <div className="bar-row" key={i}>
          <div className="bar-label" title={groupText(g)}>{groupText(g)}</div>
          <div className="bar-track">
            <div className="bar" style={{ width: `${highest ? Math.max((Math.abs(amountOf(g.value) ?? 0) / highest) * 100, 1) : 0}%` }} />
          </div>
          <div className="bar-value">{valueText(g.value)}</div>
        </div>
      ))}
      {(result.groups_total ?? 0) > shown.length + empty ? <p className="meta mt-2 mb-0">{t("Top {n} of {total}.", { n: shown.length, total: result.groups_total ?? 0 })}</p> : null}
      {empty > 0 ? <p className="meta mt-1 mb-0">{t("{n} empty omitted", { n: empty })}</p> : null}
    </div>
  );
}

/** A value in the reader's locale. */
export function valueText(value: unknown): string {
  if (value && typeof value === "object" && "amount" in value && "currency" in value) {
    const money = value as { amount: number | string; currency: string };
    return formatAmount(money.amount, money.currency);
  }
  if (typeof value === "number") return formatNumber(value);
  return isWithheld(value) ? t("Withheld") : plainText(value);
}

function TableChart({ result }: { result: ChartResult }) {
  if (result.flags) {
    return (
      <div className="rows">
        {result.flags.slice(0, 10).map((f, i) => (
          <div className="row" key={i}>
            <span className={`severity ${f.severity}`} />
            <span className="grow small"><Value value={f.object} /> · {f.rule ? label(f.rule) : t("Manual")}</span>
          </div>
        ))}
      </div>
    );
  }
  const records = result.records ?? [];
  const fields = records[0] ? Object.keys(records[0].fields) : [];
  return (
    <div className="table-wrap">
      <table className="table data">
        <thead>
          <tr>
            <th />
            {fields.map((f) => <th key={f}>{label(f)}</th>)}
          </tr>
        </thead>
        <tbody>
          {records.slice(0, 10).map((r) => (
            <tr key={r.object}>
              <td><Value value={r.object} /></td>
              {fields.map((f) => <td key={f}><Value value={r.fields[f]} /></td>)}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** Records, with the columns their read asked for, each opening its record. */
function RecordsChart({ result }: { result: ChartResult }) {
  const records = result.records ?? [];
  if (records.length === 0) return <p className="quiet small">{t("None right now.")}</p>;
  const fields = Object.keys(records[0].fields);
  return (
    <div className="rows widget-rows">
      {records.slice(0, 8).map((r) => (
        <Link key={r.object} href={recordPath(r.object)} className="row">
          <span className="grow truncate"><Value value={r.title} /></span>
          {fields.slice(0, 2).map((f) => <span key={f} className="soft small nowrap"><Value value={r.fields[f]} /></span>)}
        </Link>
      ))}
      {(result.total ?? 0) > 8 ? <p className="meta mt-2">{t("8 of {total}", { total: formatNumber(result.total ?? 0) })}</p> : null}
    </div>
  );
}

/** The open flags: how many for each rule, or the flags themselves. */
function FlagsChart({ result }: { result: ChartResult }) {
  if (result.counts) {
    if (result.counts.length === 0) return <p className="quiet small">{t("No open signals.")}</p>;
    return (
      <div className="rows widget-rows">
        {result.counts.map((c) => (
          <Link key={`${c.type}.${c.rule ?? c.kind}.${c.severity}`} href={`/decisions/signals/${c.type}${c.rule ? `/${c.rule}` : ""}`} className="row" title={c.meaning}>
            <span className={`severity ${c.severity}`} aria-label={c.severity} />
            <span className="grow small">
              {c.rule ? label(c.rule) : c.kind === "hand" ? t("Manual") : t("Rejected call")}
              <span className="quiet"> · {typePlural(c.type)}</span>
            </span>
            <span className="soft small">{formatNumber(c.open)}</span>
          </Link>
        ))}
      </div>
    );
  }
  return <TableChart result={result} />;
}

/** What waits on a decision: the person's own first, then what waits on someone else. */
function DecisionsChart({ result }: { result: ChartResult }) {
  if (result.choices) {
    if (result.choices.length === 0) return <p className="quiet small">{t("Nothing is waiting.")}</p>;
    const shown = result.choices.slice(0, 8);
    return (
      <div className="widget-rows">
        <div className="rows">{shown.map((c) => <ChoiceRow key={c.key} choice={c} />)}</div>
        {result.choices.length > shown.length || result.more ? (
          <Link className="meta" href="/decisions">
            {t("All decisions")}
          </Link>
        ) : null}
      </div>
    );
  }
  const runs = result.runs ?? [];
  if (runs.length === 0) return <p className="quiet small">{t("Nothing is waiting.")}</p>;
  const mine = runs.filter((r) => r.you_can_decide);
  const others = runs.filter((r) => !r.you_can_decide);
  return (
    <div className="widget-rows">
      {mine.length ? <div className="rows mb-3">{mine.slice(0, 6).map((r) => <RunRow key={r.run} run={r} />)}</div> : <p className="quiet small mb-3">{t("None waiting on you.")}</p>}
      {others.length ? (
        <>
          <div className="meta mb-1">{t("Waiting on others")}</div>
          <div className="rows">{others.slice(0, 4).map((r) => <RunRow key={r.run} run={r} />)}</div>
        </>
      ) : null}
    </div>
  );
}

const GraphCanvas = lazy(() => import("./GraphCanvas").then((m) => ({ default: m.GraphCanvas })));
const GRAPH_HIGH = 240;

/** A record and what it's linked to, small, opening the full graph. */
function GraphChart({ result }: { result: ChartResult }) {
  if (!result.object) return <p className="quiet small">{t("Nothing to draw.")}</p>;
  const centre = result.object;
  const nodes: GNode[] = [{ id: centre, label: typeof result.title === "string" ? result.title : centre, type: centre.split("/")[0] }];
  const edges: GEdge[] = [];
  for (const l of result.links ?? []) {
    for (const r of l.records ?? []) {
      if (!nodes.some((n) => n.id === r.object)) nodes.push({ id: r.object, label: typeof r.title === "string" ? r.title : r.object, type: l.to, severity: r.flags?.[0]?.severity ?? null });
      edges.push({ from: centre, to: r.object, label: label(l.link) });
    }
  }
  const order = [...new Set(nodes.map((n) => n.type))];
  return (
    <Suspense fallback={<div style={{ height: GRAPH_HIGH }} />}>
      <GraphCanvas
        nodes={nodes}
        edges={edges}
        colourOf={(t) => `var(--type-${(order.indexOf(t) % 8) + 1})`}
        onSelect={() => undefined}
        onOpen={(id) => openSheet(id)}
        height={GRAPH_HIGH}
      />
    </Suspense>
  );
}

export function Chart({ kind, result, source }: { kind: string; result: ChartResult; source?: { tool: string; args?: Record<string, unknown> } }) {
  if (result.error) {
    const quiet = result.error === "needs_record";
    return <p className={quiet ? "quiet small" : "problem small"}>{result.message}</p>;
  }
  if (kind === "heading") return null;
  if (isAnalysis(result)) return <BoardAnalysis kind={kind} result={result} args={source?.tool === "analysis" ? (source.args as unknown as AnalysisArgs) : undefined} />;
  if (kind === "number") return <NumberChart value={result.value ?? result.total} earlier={result.earlier} />;
  if (kind === "bars") return <Bars result={result} />;
  if (kind === "line") return <Line result={result} />;
  if (kind === "records") return <RecordsChart result={result} />;
  if (kind === "flags") return <FlagsChart result={result} />;
  if (kind === "decisions") return <DecisionsChart result={result} />;
  if (kind === "graph") return <GraphChart result={result} />;
  return <TableChart result={result} />;
}
