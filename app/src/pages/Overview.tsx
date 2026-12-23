// An app's Overview tab: the numbers and queues its app.yaml names, on the board's grid of twelve, read now at
// the reader's clearance over the period they pick, with the app's quick actions in the page's header. A widget over
// what the reader can't read isn't sent at all, and the others in its row come already widened to fill it, so nothing
// here knows what was left out. Every number and point opens its records in Explore, and a row opens the record's
// sheet. A bar filters the tab instead: it's a pill in the filter bar, the widgets it reaches are read again
// narrowed by it, and the filter bar has Clear and Open in Explore. Nothing here knows any app.

import { useState } from "react";
import { IconAlertTriangle, IconArrowUpRight, IconPlus, IconRefresh } from "@tabler/icons-react";
import { tool } from "../api";
import { useLoad } from "../load";
import { navigate, openSheet } from "../router";
import { ago, label, plural, typeLabel, typePlural } from "../format";
import { barFilter, barRows, filterArgs, isPicked, months, pickedOn, setLink, toggled, type OverviewFilter } from "../overview";
import { language, t } from "../i18n";
import { Button, Chip, Dialog, Segmented } from "../ui";
import { ActionForm, outcomeText } from "../components/Actions";
import { Value } from "../components/Value";
import { Chart, type ChartResult } from "../components/Chart";
import { BreakdownTable, changeText, groupText, numberOf, valueText, type Cell, type Point } from "../components/AnalysisCharts";
import type { AnalysisResult } from "../components/BoardAnalysis";
import { buckets } from "../analysis";
import type { AppEntry } from "../apps";

export type QuickAction = { type: string; name: string; meaning?: string };

type Column = { path: string; kind?: string };
type RecordsResult = { error?: string; message?: string; total?: number; records?: { object: string; title: unknown; fields: Record<string, unknown> }[] };
type FlagsResult = { error?: string; message?: string; flags?: { object: string; title: unknown; rule?: string | null; meaning?: string; opened_at: string; value?: unknown }[] };
type Problem = { error: string; message?: string };

export type Widget = {
  kind: string;
  label: string;
  width: number;
  type?: string;
  measure?: string;
  compare?: string;
  by?: string;
  columns?: Column[];
  /** Whether the tab's filters narrowed it. */
  filtered?: boolean;
  result?: AnalysisResult | RecordsResult | FlagsResult | ChartResult | Problem;
  compared?: AnalysisResult | Problem;
};

/** An overview as `overview` reads it. With filters, `narrowed` is each filtered type's records, as a set Explore reads. */
type Overview = {
  name: string;
  label: string;
  period: string;
  periods: string[];
  span: { from: string; to: string };
  quick_actions: QuickAction[];
  widgets: Widget[];
  narrowed?: { type: string; set: string }[];
};

/** An overview entry as the `apps` read sends it: its period and quick actions. Its widgets are read with `overview`. */
export type OverviewEntry = AppEntry & { period?: string; periods?: string[]; quick_actions?: QuickAction[] };

const periodWords = (period: string) => t("Last {n} months", { n: months(period) });

/** Opens a set of a type's records in Explore, as an app's overview carried it there. */
function openSet(type: string | undefined, set: string | null | undefined) {
  if (!type) return;
  navigate(setLink(type, set));
}

function failed(result: unknown): Problem | undefined {
  return result && typeof result === "object" && "error" in result && (result as Problem).error ? (result as Problem) : undefined;
}

/** The app's quick actions, in its page's header: each makes a record, with the same form as everywhere. */
export function QuickActions({ actions, onMade }: { actions: QuickAction[]; onMade: () => void }) {
  const [acting, setActing] = useState<QuickAction>();
  const [outcome, setOutcome] = useState<string>();
  const named = (a: QuickAction) => (a.name === "new" ? t("New {type}", { type: language() === "de" ? typeLabel(a.type) : typeLabel(a.type).toLowerCase() }) : label(a.name));
  return (
    <>
      {outcome ? <span className="meta" role="status">{outcome}</span> : null}
      {actions.map((a, i) => (
        <Button
          key={`${a.type}.${a.name}`}
          variant={i === 0 ? "primary" : "secondary"}
          icon={i === 0 ? undefined : <IconPlus size={16} aria-hidden="true" />}
          title={a.meaning}
          data-action={`${a.type}.${a.name}`}
          onClick={() => {
            setOutcome(undefined);
            setActing(a);
          }}
        >
          {named(a)}
        </Button>
      ))}
      {acting ? (
        <Dialog open onOpenChange={(o) => (o ? null : setActing(undefined))} title={named(acting)}>
          <ActionForm
            type={acting.type}
            action={acting.name}
            onCancel={() => setActing(undefined)}
            onDone={(state) => {
              setActing(undefined);
              setOutcome(outcomeText(state));
              onMade();
            }}
          />
        </Dialog>
      ) : null}
    </>
  );
}

export function OverviewView({ app, entry, made, onSignedOut }: { app: string; entry: OverviewEntry; made: number; onSignedOut: () => void }) {
  const [period, setPeriod] = useState(entry.period ?? "12m");
  const [filters, setFilters] = useState<OverviewFilter[]>([]);
  const args = filters.length ? { filters: filterArgs(filters) } : {};
  // Its numbers and queues follow what others change, without a reload.
  const read = useLoad<Overview>(() => tool("overview", { app, entry: entry.name, period, ...args }) as Promise<Overview>, [app, entry.name, period, made, JSON.stringify(args)], onSignedOut, {
    live: { kinds: ["records", "decisions", "runs"] },
  });
  const periods = entry.periods ?? ["6m", "12m", "24m"];
  const toggle = (f: OverviewFilter) => setFilters((now) => toggled(now, f));
  const narrowed = read.data?.narrowed ?? [];
  return (
    <div className="overview" data-period={period} data-filters={filters.length}>
      <div className="overview-bar">
        <Segmented size="s" aria-label={t("Period")} value={period} onChange={setPeriod} options={periods.map((p) => ({ value: p, label: periodWords(p) }))} />
        <span className="grow" />
        <span className="meta">{t("Read now, at your clearance")}</span>
      </div>
      {filters.length ? (
        <div className="overview-filters" role="group" aria-label={t("Filters")}>
          {filters.map((f) => (
            <Chip key={`${f.type}.${f.path}=${JSON.stringify(f.value)}`} active onRemove={() => toggle(f)} removeLabel={t("Remove {filter}", { filter: f.label })}>
              <span data-said>{f.label}</span>
            </Chip>
          ))}
          <Button size="s" variant="ghost" onClick={() => setFilters([])}>
            {t("Clear")}
          </Button>
          <span className="grow" />
          {narrowed.map((n) => (
            <Button key={n.type} size="s" variant="ghost" icon={<IconArrowUpRight size={14} aria-hidden="true" />} onClick={() => openSet(n.type, n.set)}>
              {narrowed.length > 1 ? t("Open {types} in Explore", { types: typePlural(n.type) }) : t("Open in Explore")}
            </Button>
          ))}
        </div>
      ) : null}
      {read.problem ? (
        <p className="problem">{read.problem}</p>
      ) : !read.data ? (
        <div className="board-grid" aria-busy="true">
          {[3, 3, 3, 3, 6, 6].map((w, i) => (
            <div key={i} className="chart-card" style={{ gridColumn: `span ${w}` }}>
              <div className={`skeleton ${w === 3 ? "short" : ""}`} aria-label={t("Loading")} />
            </div>
          ))}
        </div>
      ) : (
        <div className="board-grid">
          {read.data.widgets.map((w, i) => (
            <WidgetCard key={`${i}-${w.label}`} widget={w} period={read.data?.period ?? period} onRetry={read.reload} filters={filters} onFilter={toggle} />
          ))}
        </div>
      )}
    </div>
  );
}

/** The tab's filters, and what a bar calls to put one on or take it off. */
type Filtering = { filters: OverviewFilter[]; onFilter: (f: OverviewFilter) => void };

function WidgetCard({ widget, period, onRetry, filters, onFilter }: { widget: Widget; period: string; onRetry: () => void } & Filtering) {
  const heading = widget.kind === "heading";
  const problem = failed(widget.result) ?? failed(widget.compared);
  // With filters on, a widget they don't reach says so, except the chart they were picked on, which shows its picks.
  const unreached = filters.length > 0 && !heading && !widget.filtered && pickedOn(filters, widget.type, widget.by).length === 0;
  return (
    <section
      className={`chart-card overview-card${heading ? " heading-card" : ""}`}
      style={{ gridColumn: `span ${widget.width}` }}
      data-widget={widget.kind}
      data-filtered={widget.filtered ? "" : undefined}
      aria-label={t(widget.label)}
    >
      <div className="chart-head">
        <span className="chart-title">{t(widget.label)}</span>
        {unreached ? <span className="meta">{t("Not filtered")}</span> : null}
      </div>
      {heading ? null : problem ? (
        <div className="widget-problem">
          <IconAlertTriangle size={15} aria-hidden="true" />
          <span className="grow">{problem.message ?? t("Couldn't be read.")}</span>
          <Button size="s" variant="ghost" icon={<IconRefresh size={14} />} onClick={onRetry}>
            {t("Try again")}
          </Button>
        </div>
      ) : (
        <WidgetBody widget={widget} period={period} filters={filters} onFilter={onFilter} />
      )}
    </section>
  );
}

function WidgetBody({ widget, period, filters, onFilter }: { widget: Widget; period: string } & Filtering) {
  switch (widget.kind) {
    case "number":
      return <NumberWidget result={widget.result as AnalysisResult} period={period} />;
    case "bars":
      return <BarsWidget result={widget.result as AnalysisResult} compared={widget.compared as AnalysisResult | undefined} widget={widget} filters={filters} onFilter={onFilter} />;
    case "line":
      return <LineWidget result={widget.result as AnalysisResult} compared={widget.compared as AnalysisResult | undefined} widget={widget} period={period} />;
    case "table":
      return <TableWidget result={widget.result as AnalysisResult} widget={widget} period={period} />;
    case "records":
      return <RecordsWidget result={widget.result as RecordsResult} widget={widget} />;
    case "flags":
      return <FlagsWidget result={widget.result as FlagsResult} />;
    case "decisions":
      return <Chart kind="decisions" result={(widget.result ?? {}) as ChartResult} />;
    default:
      return null;
  }
}

function NumberWidget({ result, period }: { result: AnalysisResult; period: string }) {
  const now = result.total?.now;
  if (!now) return <p className="soft small">{t("Nothing to show.")}</p>;
  const then = result.total?.then;
  const change = then ? changeText(now.value, then.value, result.returns) : undefined;
  return (
    <div className="overview-number">
      <button type="button" className="chart-number" title={t("Open these records")} onClick={() => openSet(result.type, now.set)}>
        {valueText(now.value, result.returns)}
        {result.unit && now.value !== null && now.value !== undefined ? <span className="small muted"> {result.unit}</span> : null}
      </button>
      <span className="meta">
        {result.period ? periodWords(period) : plural(now.count, t("record"), t("records"))}
        {change ? ` · ${t("{change} on the {n} months before", { change, n: months(period) })}` : ""}
      </span>
    </div>
  );
}

/** Bars, highest first, each filtering the tab by its group, or taking its filter off again; a group that can't be a
 * filter, such as a withheld one, opens its records instead. With bars picked, the others are quieter. With a measure to
 * compare, each bar is drawn over the other's, as hours logged over the hours budgeted, and one past it shows so. */
function BarsWidget({ result, compared, widget, filters, onFilter }: { result: AnalysisResult; compared?: AnalysisResult; widget: Widget } & Filtering) {
  const rows = barRows(result.groups ?? [], compared?.groups);
  if (rows.length === 0) return <p className="quiet small">{t("Nothing to show.")}</p>;
  const type = widget.type ?? result.type;
  const picked = pickedOn(filters, type, widget.by);
  const by = label(widget.by?.split(".").pop() ?? "");
  return (
    <div>
      <div className={`bars${picked.length ? " picking" : ""}`}>
        {rows.map((r) => {
          const filter = barFilter(type, widget.by, r.group.group, `${by}: ${groupText(r.group)}`);
          const on = isPicked(picked, r.group.group);
          return (
            <button
              type="button"
              key={r.key}
              className={`bar-row overview-bar-row${on ? " picked" : ""}`}
              title={filter ? (on ? t("Remove this filter") : t("Filter the tab by this")) : t("Open these records")}
              aria-pressed={filter ? on : undefined}
              onClick={() => (filter ? onFilter(filter) : openSet(result.type, r.now.set))}
            >
              <span className="bar-label" data-said>{groupText(r.group)}</span>
              <span className="bar-track overview-stack">
                {r.plan ? <span className="bar two" style={{ width: `${r.planWidth}%` }} /> : null}
                <span className={`bar${r.over ? " over" : ""}`} style={{ width: `${r.width}%` }} />
              </span>
              <span className="bar-value">
                {valueText(r.now.value, result.returns)}
                {r.plan ? ` / ${valueText(r.plan.value, compared?.returns)}` : ""}
                {result.unit ? ` ${result.unit}` : ""}
              </span>
            </button>
          );
        })}
      </div>
      {compared ? (
        <div className="overview-legend">
          <span><i className="key" />{label(measureName(widget.measure))}</span>
          <span><i className="key two" />{label(measureName(widget.compare))}</span>
          <span><i className="key over" />{t("Over")}</span>
        </div>
      ) : null}
    </div>
  );
}

const measureName = (measure?: string) => measure?.split(".")[1] ?? "";

/** A line over the period's months, its points opening each month's records. A measure to compare is drawn under it. */
function LineWidget({ result, compared, widget, period }: { result: AnalysisResult; compared?: AnalysisResult; widget: Widget; period: string }) {
  const over = result.over_time;
  if (!over) return <p className="quiet small">{t("Nothing to show.")}</p>;
  // A month with nothing in it has no point of its own, so it's drawn at nothing, with no records to open.
  const steps = buckets(over.step, { from: over.from, to: over.to });
  const filled = (given: Point[] = []) => steps.map((at) => given.find((p) => p.at === at) ?? { at, value: 0, count: 0, set: null });
  const points = filled(over.total);
  if (points.length < 2) return <p className="quiet small">{t("Nothing to show.")}</p>;
  const second = compared?.over_time ? filled(compared.over_time.total) : [];
  // As wide as its card, a hundred to a column, and as tall whatever its width, so a wide line keeps its shape.
  const [W, H, pad] = [100 * widget.width, 150, 8];
  const most = Math.max(1, ...points.map((p) => numberOf(p.value) ?? 0), ...second.map((p) => numberOf(p.value) ?? 0)) * 1.1;
  const x = (i: number) => pad + (i / (points.length - 1)) * (W - pad * 2);
  const y = (v: unknown) => H - pad - ((numberOf(v) ?? 0) / most) * (H - pad * 2);
  const path = (ps: Point[]) => ps.map((p, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(p.value).toFixed(1)}`).join(" ");
  const month = (at: string) => new Date(`${at}T00:00:00Z`).toLocaleDateString(language() === "de" ? "de-DE" : "en-GB", { month: "short", year: "2-digit", timeZone: "UTC" });
  return (
    <div>
      <svg className="chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={t(widget.label)}>
        {[0.25, 0.5, 0.75].map((f) => (
          <line key={f} className="grid" x1="0" x2={W} y1={H * f} y2={H * f} />
        ))}
        {second.length === points.length ? <path className="line" d={path(second)} /> : null}
        <path className="line on" d={path(points)} />
        {points.map((p, i) => (
          <circle key={p.at} className="pt on" cx={x(i)} cy={y(p.value)} r={3.5} onClick={p.set ? () => openSet(result.type, p.set) : undefined}>
            <title>{`${month(p.at)}: ${valueText(p.value, result.returns)}`}</title>
          </circle>
        ))}
      </svg>
      <div className="overview-legend">
        <span>{month(points[0].at)}</span>
        {compared ? (
          <>
            <span><i className="key" />{label(measureName(widget.measure))}</span>
            <span><i className="key two" />{label(measureName(widget.compare))}</span>
          </>
        ) : null}
        <span className="grow" />
        <span>{periodWords(period)}</span>
      </div>
    </div>
  );
}

function TableWidget({ result, widget, period }: { result: AnalysisResult; widget: Widget; period: string }) {
  if (!result.groups || !result.total) return <p className="quiet small">{t("Nothing to show.")}</p>;
  return (
    <BreakdownTable
      groups={result.groups}
      total={result.total}
      returns={result.returns}
      heading={widget.by ? label(widget.by.split(".").pop() ?? widget.by) : ""}
      nowWords={result.period ? periodWords(period) : t("Now")}
      noun={typePlural(result.type)}
      onPick={(p: { cell: Cell }) => openSet(result.type, p.cell.set)}
    />
  );
}

/** Records, each opening its sheet, with the columns the reader may read under its title. */
function RecordsWidget({ result, widget }: { result: RecordsResult; widget: Widget }) {
  const records = result.records ?? [];
  if (records.length === 0) return <p className="quiet small">{t("None right now.")}</p>;
  const columns = (widget.columns ?? []).map((c) => c.path);
  return (
    <div className="rows overview-rows">
      {records.map((r) => (
        <button type="button" key={r.object} className="row" onClick={() => openSheet(r.object)}>
          <span className="grow">
            <span className="row-title" data-said><Value value={r.title} /></span>
            <span className="row-sub" data-said>
              {columns.map((c, i) => (
                <span key={c}>
                  {i ? " · " : ""}
                  <Value value={r.fields[c]} />
                </span>
              ))}
            </span>
          </span>
        </button>
      ))}
      {(result.total ?? 0) > records.length ? (
        <button type="button" className="link-button small" onClick={() => openSet(widget.type, undefined)}>
          {t("{n} of {total}", { n: records.length, total: result.total ?? 0 })}
        </button>
      ) : null}
    </div>
  );
}

/** The open signals of a rule, each opening its record's sheet. */
function FlagsWidget({ result }: { result: FlagsResult }) {
  const flags = result.flags ?? [];
  if (flags.length === 0) return <p className="quiet small">{t("None right now.")}</p>;
  return (
    <div className="rows overview-rows">
      {flags.map((f) => (
        <button type="button" key={`${f.object}-${f.rule ?? ""}`} className="row" title={f.meaning} onClick={() => openSheet(f.object)}>
          <span className="grow">
            <span className="row-title" data-said><Value value={f.title} /></span>
            <span className="row-sub">
              <span className="kind alert">{f.rule ? label(f.rule) : t("Raised by hand")}</span> · {ago(f.opened_at)}
            </span>
          </span>
          {f.value !== undefined && f.value !== null ? <span className="amount"><Value value={f.value} /></span> : null}
        </button>
      ))}
    </div>
  );
}

