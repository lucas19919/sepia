// Home: what waits, what changed, and the person's own charts and lists. Opening it records the visit, so the next one
// counts from the end of this one.

import { Fragment, useState, type ReactNode } from "react";
import { IconChecks, IconX } from "@tabler/icons-react";
import { dashboards, saved, tool, type Board, type ChartData, type KeptList, type Me } from "../api";
import { LIVE_WAITING, waitingRead, type Waiting } from "../decisions";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { formatNumber, formatWhen, label, lower, plural, recordPath, typeLabel, typePlural, whenWords } from "../format";
import { k, t } from "../i18n";
import { setHref } from "../listquery";
import { RETIRED_TYPES } from "../spaces";
import { SheetLink, Value } from "../components/Value";
import { Chart, type ChartResult } from "../components/Chart";
import { DataList, useData } from "../components/DataNow";
import { GroupRow } from "../components/GroupRow";
import { homeValue, ValueFigures, valueShown, type ValueRead } from "../components/Holdout";
import { Button, EmptyState, PageHead } from "../ui";
import { Said } from "./DossierTimeline";
import { ListRow } from "./Explorer";
import { SetupPopup } from "./SetupPopup";
import { Person } from "../people";
import { Loading, LoadingHome } from "../components/Loading";

type Named = { object: string; title: unknown };
type By = { name: string; kind?: string | null };
type SignalGroup = { type: string; kind: string; rule?: string | null; severity: string; meaning?: string | null; count: number; latest: string; ids: string[]; records: Named[] };
type DecidedGroup = {
  verb: "approved" | "declined" | "ran" | "done" | "dropped";
  by: By;
  type: string;
  action?: string;
  rule?: string;
  meaning?: string | null;
  count: number;
  latest: string;
  ids: string[];
  records: Named[];
  said?: unknown;
  /** The one decision or piece of work, when the group is one change. */
  run?: number;
  work?: number;
};
type DataSince = {
  last_synced?: string | null;
  failed: { source: string; at: string }[];
  failed_syncs: number;
  quarantine: { waiting: number; new: number; types: { type: string; waiting: number; new: number }[] };
};
export type Changed = {
  since: string;
  first_visit: boolean;
  signals: { total: number; groups: SignalGroup[]; more?: boolean };
  decided: { total: number; groups: DecidedGroup[]; more?: boolean };
  data?: DataSince;
};

/** Good morning, by the reader's own clock, and their first name if Sepia knows it. */
function greeting(name?: string | null): string {
  const hour = new Date().getHours();
  const hello = hour < 5 || hour >= 18 ? t("Good evening") : hour < 12 ? t("Good morning") : t("Good afternoon");
  const first = name?.trim().split(/\s+/)[0];
  return first ? `${hello}, ${first}` : hello;
}

/** How many things to do Home lists. The rest are a click away in Decisions. */
const SHOWN = 8;

// What Home reads, shared with `ahead.ts`, which starts them when a link to Home is pointed at. What changed since the
// last visit isn't among those: reading it is the visit.
export const homeBoard = (): Promise<Board> => dashboards.layout("home");
export const homeMentions = () => tool("mentions", { limit: 5 });
export const homePinned = () => saved.lists({ pinned: true, counts: true });

/** A few records by name, each opening beside Home, then how many more. */
function Records({ records, count }: { records: Named[]; count: number }) {
  const rest = count - records.length;
  return (
    <>
      {records.map((r, i) => (
        <Fragment key={r.object}>
          {i > 0 ? (i === records.length - 1 && rest <= 0 ? ` ${t("and")} ` : ", ") : null}
          <SheetLink object={r.object}>
            <Value value={r.title ?? r.object} />
          </SheetLink>
        </Fragment>
      ))}
      {rest > 0 ? ` ${t("and {n} more", { n: formatNumber(rest) })}` : null}
    </>
  );
}

/** How many records of a type, opening as a set in Explore when there's more than one. */
function HowMany({ type, ids, count }: { type: string; ids: string[]; count: number }) {
  const words = count === 1 ? `1 ${lower(typeLabel(type))}` : `${formatNumber(count)} ${lower(typePlural(type))}`;
  if (count === 1 || ids.length === 0) return <>{words}</>;
  return <Link href={setHref({ type, ids }, { space: "home" })}>{words}</Link>;
}

function SignalLine({ group }: { group: SignalGroup }) {
  const what = group.rule ? t("became {rule}", { rule: lower(label(group.rule)) }) : t("was signalled");
  return (
    <li>
      <span className="dot alert" />
      <span data-tip={group.meaning ?? undefined}>
        {group.count === 1 && group.records.length === 1 ? (
          <>
            {typeLabel(group.type)} <Records records={group.records} count={1} /> {what}.
          </>
        ) : (
          <>
            <HowMany type={group.type} ids={group.ids} count={group.count} /> {what}: <Records records={group.records} count={group.count} />.
          </>
        )}
      </span>
      <span className="when">{whenWords(group.latest)}</span>
    </li>
  );
}

const VERB: Record<DecidedGroup["verb"], string> = {
  approved: k("approved {what}"),
  declined: k("declined {what}"),
  ran: k("ran {what}"),
  done: k("handled {what}"),
  dropped: k("dismissed {what}"),
};

function DecidedLine({ group }: { group: DecidedGroup }) {
  const agent = group.by.kind === "agent";
  const what = group.action ? lower(label(group.action)) : group.rule ? t("the {rule} signal", { rule: lower(label(group.rule)) }) : t("work");
  const onItsOwn = group.verb === "ran" && agent ? ` ${t("automatically")}` : "";
  const many = group.ids.length > 1;
  return (
    <li>
      <span className={`dot ${agent ? "agent" : "person"}`} />
      <span data-tip={group.meaning ?? undefined}>
        {agent ? group.by.name : <Person id={group.by.name} />}{" "}
        {group.run !== undefined ? (
          <SheetLink object={`Decision/${group.run}`}>
            {t(VERB[group.verb], { what })}
          </SheetLink>
        ) : (
          <>{t(VERB[group.verb], { what })}</>
        )}
        {onItsOwn}
        {group.records.length > 0 ? (
          <>
            {` ${t("on")} `}
            {many ? (
              <>
                <HowMany type={group.type} ids={group.ids} count={group.ids.length} />:{" "}
              </>
            ) : (
              `${lower(typeLabel(group.type))} `
            )}
            <Records records={group.records} count={group.ids.length} />
          </>
        ) : null}
        {group.count > group.ids.length && group.count > 1 ? ` (${group.count}×)` : null}
        {group.said !== undefined && group.said !== null ? (
          <>
            : "<Value value={group.said} />"
          </>
        ) : null}
        .
      </span>
      <span className="when">{whenWords(group.latest)}</span>
    </li>
  );
}

function DataLine({ data }: { data: DataSince }) {
  const parts: ReactNode[] = [];
  if (data.failed.length > 0) parts.push(t("{sources} failed to sync.", { sources: data.failed.map((f) => label(f.source)).join(", ") }));
  else if (data.failed_syncs > 0) parts.push(t("{syncs} failed.", { syncs: plural(data.failed_syncs, t("sync"), t("syncs")) }));
  if (data.quarantine.new > 0) {
    const types = data.quarantine.types.filter((q) => q.new > 0).map((q) => lower(typePlural(q.type)));
    parts.push(t("{rows} went into quarantine ({types}).", { rows: plural(data.quarantine.new, t("row"), t("rows")), types: types.join(", ") }));
  }
  if (parts.length === 0) return null;
  return (
    <li>
      <span className="dot data" />
      <span>
        {parts.join(" ")} <Link href="/build/data">{t("Open in Build")}</Link>
      </span>
      <span className="when">{data.last_synced ? whenWords(data.last_synced) : ""}</span>
    </li>
  );
}

type Mention = { comment: number; part: string; object: string; title: unknown; by: string; text: unknown; at: string };

/** What changed, without the signals that are already waiting above it. */
function changeLines(changed: Changed, waiting?: Waiting): ReactNode[] {
  const above = new Set((waiting?.groups ?? []).flatMap((g) => g.rules.map((r) => `${g.type}.${r.rule}`)));
  const d = changed.data;
  return [
    ...changed.decided.groups.map((g) => <DecidedLine key={`${g.verb} ${g.by.name} ${g.type} ${g.action ?? g.rule ?? ""}`} group={g} />),
    ...changed.signals.groups.filter((g) => !above.has(`${g.type}.${g.rule}`)).map((g) => <SignalLine key={`${g.type} ${g.kind} ${g.rule ?? ""} ${g.severity}`} group={g} />),
    ...(d && (d.failed.length || d.failed_syncs || d.quarantine.new) ? [<DataLine key="data" data={d} />] : []),
  ];
}

/** One chart or number from the home board, read at the person's clearance. */
function Pinned({ chart, onRemoved }: { chart: ChartData; onRemoved?: () => void }) {
  const [problem, setProblem] = useState<string>();
  const read = useLoad<{ result?: ChartResult; withheld?: boolean }>(() => dashboards.chart(chart.id), [chart.id]);
  return (
    <section className="card" aria-label={chart.title} data-chart={chart.id}>
      <div className="home-chart-head">
        <h2 data-said>{chart.title}</h2>
        {onRemoved ? <Button variant="ghost" icon={<IconX size={14} aria-hidden="true" />} label={t("Take {name} off Home", { name: chart.title })} onClick={() => dashboards.arrange(chart.id, { remove: true }).then(onRemoved, (e) => setProblem(describe(e)))} /> : null}
      </div>
      <div className="card-body">
        {problem || read.problem ? (
          <p className="explore-none">{problem ?? read.problem}</p>
        ) : !read.data ? (
          <Loading as="chart" />
        ) : read.data.withheld || !read.data.result ? (
          <Value value={{ withheld: true }} />
        ) : (
          <Chart kind={chart.kind} result={read.data.result} source={chart.source} />
        )}
      </div>
    </section>
  );
}

/** Board widgets that say what Home says already, or are only words between others. */
const NOT_SHOWN = ["decisions", "flags", "heading"];
/** Whether a chart only counts a signal's records, which the list of what waits says with what to do about them. */
const countsSignal = (chart: ChartData) => chart.kind === "number" && chart.source?.tool === "query" && !!chart.source.args.flagged;
/** Those that fit beside the page's middle. A wider one goes under it. */
const NARROW = ["number", "bars", "line"];

export function Home({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const person = me.kind === "person";
  const none = () => Promise.resolve(undefined);
  const waiting = useLoad<Waiting | undefined>(person ? waitingRead : none, [person], onSignedOut, { live: LIVE_WAITING });
  // Opening Home is a visit, so the next one counts from here.
  const changed = useLoad<Changed | undefined>(() => (person ? tool("what_changed", { visit: true }) : Promise.resolve(undefined)), [person], onSignedOut);
  const board = useLoad<Board | undefined>(person ? homeBoard : none, [person], onSignedOut);
  const mentions = useLoad<{ mentions: Mention[] } | undefined>(person ? homeMentions : none, [person], onSignedOut);
  const lists = useLoad<{ lists: KeptList[] } | undefined>(person ? homePinned : none, [person], onSignedOut);
  const value = useLoad<ValueRead | undefined>(person ? homeValue : none, [person], onSignedOut);
  // Only whoever looks after the data is told how it stands.
  const data = useData(onSignedOut, Boolean(changed.data?.data));
  if (!person) {
    return (
      <div className="page">
        <PageHead title={t("Home")} />
        <EmptyState>{t("Not available for agent accounts.")}</EmptyState>
      </div>
    );
  }

  const groups = waiting.data?.groups ?? [];
  const lines = changed.data ? changeLines(changed.data, waiting.data) : [];
  const since = changed.data ? whenWords(changed.data.since) : "";
  const charts = (board.data?.charts ?? []).filter((c) => !c.withheld && !NOT_SHOWN.includes(c.kind) && !countsSignal(c));
  const narrow = charts.filter((c) => NARROW.includes(c.kind));
  const removed = board.data?.can_edit ? board.reload : undefined;
  const pinned = lists.data?.lists ?? [];
  const sources = data.found?.sources.length || data.found?.imports?.length ? data.found : undefined;
  const hasTypes = me.catalog.types.some((type) => !type.builtin && !RETIRED_TYPES.includes(type.name));
  // Everything is known before it's shown, so nothing jumps as another part arrives.
  const ready = [waiting, changed, board, mentions, lists, value].every((r) => r.data !== undefined || r.problem) && (!changed.data?.data || data.found || data.restricted || data.problem);
  const problem = waiting.problem ?? changed.problem;
  const beside = narrow.length > 0 || pinned.length > 0 || !!sources;
  return (
    <div className="page home-front" data-loaded={ready ? "" : undefined}>
      <PageHead title={greeting(me.name)} count={formatWhen(new Date(), { weekday: "long", day: "numeric", month: "long" })} />
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {!ready ? (
        <LoadingHome />
      ) : (
        <div className={`page-columns${beside ? "" : " alone"}`}>
          <div className="stack-5">
            <section className="card explore-types" aria-label={t("Waiting for you")}>
              {groups.slice(0, SHOWN).map((g) => <GroupRow key={g.key} me={me} group={g} />)}
              {groups.length > SHOWN ? <Link className="home-all" href="/decisions">{t("All {n}", { n: formatNumber(groups.length) })}</Link> : null}
              {groups.length === 0 ? (
                hasTypes ? (
                  <EmptyState icon={<IconChecks size={28} />}>{t("Nothing is waiting for you.")}</EmptyState>
                ) : (
                  <EmptyState action={me.may_manage ? <Link className="btn" href="/build/apps">{t("Add an app")}</Link> : undefined}>{t("No records yet.")}</EmptyState>
                )
              ) : null}
            </section>
            {lines.length ? (
              <section className="card" aria-label={t("What changed")}>
                <h2>{changed.data!.first_visit ? t("In the last day") : since === t("Yesterday") ? t("Since yesterday") : t("Since {when}", { when: since })}</h2>
                <div className="card-body">
                  <ul className="timeline">{lines}</ul>
                  {changed.data!.signals.more || changed.data!.decided.more ? <p className="meta">{t("Showing latest changes.")}</p> : null}
                </div>
              </section>
            ) : null}
            {mentions.data?.mentions.length ? (
              <section className="card" aria-label={t("Comments that mention you")}>
                <h2>{t("Mentioned you")}</h2>
                <div className="rows">
                  {mentions.data.mentions.map((m) => (
                    <Link key={m.comment} className="row" href={recordPath(m.object)} data-mention={m.part}>
                      <div className="grow">
                        <div className="row-title"><Value value={m.title} /></div>
                        <div className="row-sub"><Person id={m.by} />: <Said text={m.text} /></div>
                      </div>
                      <span className="meta">{whenWords(m.at)}</span>
                    </Link>
                  ))}
                </div>
              </section>
            ) : null}
            {charts.filter((c) => !NARROW.includes(c.kind)).map((c) => <Pinned key={c.id} chart={c} onRemoved={removed} />)}
            {value.data && valueShown(value.data).length ? (
              <section className="card" aria-label={t("Value")}>
                <h2>{t("Value")}</h2>
                <div className="card-body"><ValueFigures read={value.data} /></div>
              </section>
            ) : null}
          </div>
          {beside ? (
            <aside className="stack-5">
              {narrow.map((c) => <Pinned key={c.id} chart={c} onRemoved={removed} />)}
              {pinned.length ? (
                <section className="card explore-side" aria-label={t("Lists pinned to Home")}>
                  <div className="explore-part">
                    <h2>{t("Your lists")}</h2>
                    {pinned.map((l) => <ListRow key={l.id} list={l} />)}
                  </div>
                </section>
              ) : null}
              {sources ? (
                <section className="card explore-side" aria-label={t("Data")}>
                  <div className="explore-part">
                    <h2>{t("Data")}</h2>
                    <div className="rows"><DataList found={sources} /></div>
                  </div>
                </section>
              ) : null}
            </aside>
          ) : null}
        </div>
      )}
      <SetupPopup me={me} />
    </div>
  );
}
