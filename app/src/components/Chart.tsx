// Drawing what a widget read: a number, bars or a line for a metric's groups, a list of records, the open flags, what
// waits on a decision, a small graph, or an analysis as its whole, its breakdown, over time or pivoted. Flat, straight
// lines with round ends, the same on every board.

import { Value, Withheld } from "./Value";
import { formatAmount, formatNumber, isDateLike, formatDate, label, recordPath, typePlural } from "../format";
import { Link, openSheet } from "../router";
import { RunRow, type Run } from "./Runs";
import { ChoiceRow, type Choice } from "./ChoiceRow";
import { GraphCanvas, type GEdge, type GNode } from "./GraphCanvas";
import { csvCell } from "../csv";
import { t } from "../i18n";
import { BoardAnalysis, analysisCsv, isAnalysis, type AnalysisArgs } from "./BoardAnalysis";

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

export function amountOf(value: unknown): number | undefined {
  if (typeof value === "number") return value;
  if (value && typeof value === "object" && "amount" in value) return Number((value as { amount: unknown }).amount);
  return undefined;
}

function isWithheld(value: unknown): boolean {
  return !!value && typeof value === "object" && (value as { withheld?: unknown }).withheld === true;
}

// A spreadsheet keeps one format whatever the reader's language: numbers, amounts and dates as the English screen
// writes them.
const fixedNumbers = new Intl.NumberFormat("en-GB", { maximumFractionDigits: 2 });
const fixedAmounts = new Intl.NumberFormat("en-GB", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const fixedDates = new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
const fixedTimes = new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit", timeZone: "UTC" });
const fixedDate = (value: string) => (/^\d{4}-\d{2}-\d{2}$/.test(value) ? fixedDates.format(new Date(`${value}T00:00:00Z`)) : fixedTimes.format(new Date(value)));

/** A group's name in the reader's language, or `fixed` for a spreadsheet. */
function groupText(group: { group: unknown; title?: unknown }, fixed = false): string {
  const named = group.title ?? group.group;
  if (named === null || named === undefined) return fixed ? "None" : t("None");
  if (typeof named === "string") return isDateLike(named) ? (fixed ? fixedDate(named) : formatDate(named)) : named;
  if (typeof named === "object" && "untrusted_text" in named) return String((named as { untrusted_text: unknown }).untrusted_text);
  return String(named);
}

export function NumberChart({ value, earlier }: { value: unknown; earlier?: { value: unknown; days: number } }) {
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
        <div className="quiet t-s">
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
      <div className="line-axis quiet t-s">
        <span>{groupText(points[0])}</span>
        <span>{groupText(points[points.length - 1])}</span>
      </div>
    </div>
  );
}

/** Bars for a metric's groups, biggest first, or in order of time when the groups are dates. */
export function Bars({ result }: { result: ChartResult }) {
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
      {(result.groups_total ?? 0) > shown.length + empty ? <p className="quiet t-s mt-2 mb-0">{t("Top {n} of {total}.", { n: shown.length, total: result.groups_total ?? 0 })}</p> : null}
      {empty > 0 ? <p className="quiet t-s mt-1 mb-0">{t("{n} empty omitted", { n: empty })}</p> : null}
    </div>
  );
}

/** A value in the reader's locale, or `fixed` for a spreadsheet. */
export function valueText(value: unknown, fixed = false): string {
  if (value && typeof value === "object" && "amount" in value && "currency" in value) {
    const money = value as { amount: number | string; currency: string };
    return fixed ? `${fixedAmounts.format(Number(money.amount))} ${money.currency}` : formatAmount(money.amount, money.currency);
  }
  if (typeof value === "number") return fixed ? fixedNumbers.format(value) : formatNumber(value);
  if (isWithheld(value)) return fixed ? "Withheld" : t("Withheld");
  if (value === null || value === undefined) return "";
  return String(value);
}

export function TableChart({ result }: { result: ChartResult }) {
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
      {(result.total ?? 0) > 8 ? <p className="quiet t-s mt-2">{t("8 of {total}", { total: formatNumber(result.total ?? 0) })}</p> : null}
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
          <Link className="quiet t-s" href="/decisions">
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
          <div className="quiet t-s mb-1">{t("Waiting on others")}</div>
          <div className="rows">{others.slice(0, 4).map((r) => <RunRow key={r.run} run={r} />)}</div>
        </>
      ) : null}
    </div>
  );
}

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
    <GraphCanvas
      nodes={nodes}
      edges={edges}
      colourOf={(t) => `var(--type-${(order.indexOf(t) % 8) + 1})`}
      onSelect={() => undefined}
      onOpen={(id) => openSheet(id)}
      height={240}
    />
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

/** What a chart read, as rows of text for a spreadsheet. */
export function toCsv(result: ChartResult): string {
  const cell = csvCell;
  if (isAnalysis(result)) return analysisCsv(result, cell);
  if (result.groups) {
    return ["Group,Value", ...result.groups.map((g) => `${cell(groupText(g, true))},${cell(valueText(g.value, true))}`)].join("\n");
  }
  if (result.records) {
    const fields = result.records[0] ? Object.keys(result.records[0].fields) : [];
    return [["Record", ...fields].map(cell).join(","), ...result.records.map((r) => [r.object, ...fields.map((f) => valueText(r.fields[f], true))].map(cell).join(","))].join("\n");
  }
  if (result.flags) {
    return ["Record,Signal,Severity,Opened", ...result.flags.map((f) => [f.object, f.rule ?? "", f.severity, f.opened_at].map(cell).join(","))].join("\n");
  }
  return `Value\n${cell(valueText(result.value, true))}`;
}

/** Bars as a picture, for a slide or a report. */
export function toSvg(title: string, result: ChartResult): string {
  const groups = (result.groups ?? []).filter((g) => amountOf(g.value) !== undefined).slice(0, BARS_SHOWN);
  const escape = (text: string) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const highest = Math.max(...groups.map((g) => Math.abs(amountOf(g.value) ?? 0)), 0);
  const rows = groups
    .map((g, i) => {
      const y = 44 + i * 28;
      const width = highest ? (Math.abs(amountOf(g.value) ?? 0) / highest) * 300 : 0;
      return `<text x="16" y="${y + 13}" font-size="12" fill="#57534e">${escape(groupText(g).slice(0, 30))}</text>
<line x1="220" y1="${y + 9}" x2="${220 + Math.max(width, 2)}" y2="${y + 9}" stroke="#0e6f85" stroke-width="10" stroke-linecap="round"/>
<text x="${230 + width}" y="${y + 13}" font-size="12" fill="#1c1917">${escape(valueText(g.value))}</text>`;
    })
    .join("\n");
  const height = 60 + groups.length * 28;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="680" height="${height}" viewBox="0 0 680 ${height}" font-family="Figtree, sans-serif">
<rect width="680" height="${height}" fill="#ffffff"/>
<text x="16" y="26" font-size="15" font-weight="500" fill="#1c1917">${escape(title)}</text>
${rows}
</svg>`;
}
