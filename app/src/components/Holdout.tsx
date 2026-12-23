// Value: one of the model's measures against a baseline from before Sepia, and against what each agent with a
// holdout left alone. Every figure is read through `value` at the reader's clearance, opens its records as a set in
// Explore, and says on hover the read it came from, so it's cited like any other number.

import { tool } from "../api";
import { Link } from "../router";
import { formatDate, label, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { setHref } from "../listquery";
import { valueText } from "./AnalysisCharts";

type Read = { tool: string; args: Record<string, unknown>; part: string };
type Stake = { rule: string; total: unknown; records: number };
export type ValueFigure = { value: unknown; count: number; read: Read; ids?: string[]; more?: boolean; set?: string; from?: string; to?: string; at_stake?: Stake[] | null };
export type AgentValue = { agent: string; share?: number | null; ended?: boolean; since?: string | null; worked: ValueFigure; held_out: ValueFigure; effect?: number };
export type MeasureValue = {
  measure: string;
  type: string;
  withheld?: boolean;
  needs?: { level: string; compartments: string[] };
  meaning?: string;
  returns?: string;
  unit?: string;
  dated_by?: string | null;
  baseline?: { sepia_since?: string; before?: ValueFigure; since?: ValueFigure; undated?: boolean; not_read_yet?: boolean };
  agents?: AgentValue[];
};
export type ValueRead = { counts_only_what_you_may_read: boolean; measures: MeasureValue[]; agents_without_a_measure?: string[] };

/** How many records, as "12 invoices". */
const records = (n: number, type: string) => plural(n, typeLabel(type).toLowerCase(), typePlural(type).toLowerCase());

/** The read a figure came from, in words, for its hover. */
function cited(f: ValueFigure, type: string): string {
  const part = f.read.part === "held_out" ? t("left alone") : f.read.part.replace("baseline.", "").replace("_", " ");
  const said = { records: records(f.count, type), part, n: f.ids?.length ?? 0 };
  return f.more ? t("{records}, read with value ({part}) at your clearance. The first {n} open in Explore", said) : t("{records}, read with value ({part}) at your clearance", said);
}

/** Where a figure's records open: its own set, by its condition or its records. */
function opens(f: ValueFigure, type: string, from: "home"): string | undefined {
  if (f.set) return setHref({ type, filter: f.set }, { space: from });
  if (f.ids && f.ids.length) return setHref({ type, ids: f.ids }, { space: from });
  return undefined;
}

function Cited({ f, m, from }: { f: ValueFigure; m: MeasureValue; from: "home" }) {
  const shown = (
    <>
      {valueText(f.value, m.returns)}
      {m.unit && f.value !== null && f.value !== undefined ? <span className="small muted"> {m.unit}</span> : null}
    </>
  );
  const href = opens(f, m.type, from);
  return (
    <span data-tip={cited(f, m.type)} data-cites={`${f.read.tool}:${f.read.part}`}>
      {href ? <Link className="figure-cell" href={href}>{shown}</Link> : shown}
    </span>
  );
}

/** What's at stake on a group now, under its rule's value, where the reader may read it. */
function stakeWords(stake?: Stake[] | null): string | undefined {
  if (!stake || stake.length === 0) return undefined;
  return stake
    .map((s) => {
      const total = Array.isArray(s.total) ? s.total.map((t) => valueText(t)).join(", ") : valueText(s.total);
      return t("{total} still at stake", { total });
    })
    .join("; ");
}

/** One agent's effect: what it worked against what it left alone. */
function AgentFigures({ a, m, from }: { a: AgentValue; m: MeasureValue; from: "home" }) {
  const boxed = from === "home" ? "figures card" : "figures plain";
  const share = a.share ? `${Math.round(a.share * 100)}%` : undefined;
  const effect = typeof a.effect === "number" ? `${a.effect > 0 ? "+" : a.effect < 0 ? "−" : ""}${valueText(Math.abs(a.effect), "decimal")}${m.unit ? ` ${m.unit}` : ""}` : undefined;
  return (
    <div className={boxed} aria-label={t("{agent} against its holdout", { agent: label(a.agent) })} data-agent={a.agent}>
      <div className="figure">
        <div className="figure-label">{t("Worked by {agent}", { agent: label(a.agent) })}</div>
        <div className="figure-value"><Cited f={a.worked} m={m} from={from} /></div>
        <div className="meta">{records(a.worked.count, m.type)}{stakeWords(a.worked.at_stake) ? ` · ${stakeWords(a.worked.at_stake)}` : ""}</div>
      </div>
      <div className="figure">
        <div className="figure-label">{share ? t("Left alone, {share} at random", { share }) : t("Left alone")}</div>
        <div className="figure-value"><Cited f={a.held_out} m={m} from={from} /></div>
        <div className="meta">{records(a.held_out.count, m.type)}{stakeWords(a.held_out.at_stake) ? ` · ${stakeWords(a.held_out.at_stake)}` : ""}</div>
      </div>
      <div className="figure">
        <div className="figure-label">{t("Its effect")}</div>
        <div className="figure-value" data-effect>{effect ?? "–"}</div>
        <div className="meta">{a.ended ? t("Holdout ended") : a.since ? t("Since {date}", { date: formatDate(a.since.slice(0, 10)) }) : t("Nothing chosen yet")}</div>
      </div>
    </div>
  );
}

/** Before Sepia against since, by the source's own date. */
function Baseline({ m, from }: { m: MeasureValue; from: "home" }) {
  const b = m.baseline;
  if (!b) return null;
  if (b.undated) return <p className="soft small">{t("{things} have no date.", { things: typePlural(m.type) })}</p>;
  if (b.not_read_yet || !b.before || !b.since) return <p className="soft small">{t("Nothing read yet.")}</p>;
  return (
    <div className={from === "home" ? "figures card" : "figures plain"} aria-label={t("Against a baseline")}>
      <div className="figure">
        <div className="figure-label">{t("Before Sepia")}</div>
        <div className="figure-value"><Cited f={b.before} m={m} from={from} /></div>
        <div className="meta">{b.before.from && b.before.to ? t("{from} to {to}", { from: formatDate(b.before.from), to: formatDate(b.since.from ?? b.before.to) }) : ""}{m.dated_by ? `, ${t("by {by}", { by: label(m.dated_by).toLowerCase() })}` : ""}</div>
      </div>
      <div className="figure">
        <div className="figure-label">{t("Since")}</div>
        <div className="figure-value"><Cited f={b.since} m={m} from={from} /></div>
        <div className="meta">{records(b.since.count, m.type)}</div>
      </div>
    </div>
  );
}

/** What Home's Value tile reads, shared with `ahead.ts`. */
export const homeValue = (): Promise<ValueRead> => tool("value", {});

/** The measures with an agent to judge, which is when Home has a Value tile. */
export const valueShown = (read: ValueRead) => (read.measures ?? []).filter((m) => !m.withheld && (m.agents ?? []).length > 0);

/** Each agent with a holdout, judged by its own measure, against what it left alone and before Sepia. */
export function ValueFigures({ read }: { read: ValueRead }) {
  return (
    <>
      {valueShown(read).map((m) => (
        <div key={m.measure} className="stack-3">
          <div className="meta">{label(m.measure.split(".")[1] ?? m.measure)}</div>
          {(m.agents ?? []).map((a) => <AgentFigures key={a.agent} a={a} m={m} from="home" />)}
          <Baseline m={m} from="home" />
        </div>
      ))}
    </>
  );
}
