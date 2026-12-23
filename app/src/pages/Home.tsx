// Home is the person's own board of tiles: what needs them, their records, what changed since they were last here, the
// data and its last sync, the numbers and charts pinned to it, the comments that mention them, their lists, and what
// agents achieved. Each tile moves, resizes and comes off (HomeBoard.tsx), and how a person leaves it is kept for them.
//
// Opening Home records the visit, so the next one counts from the end of this one. What changed is read through the
// guard as the person, so nothing about a record they can't read is listed or counted. One decision opens as its own
// dossier, `Decision/<run>`, beside Home.

import { Fragment, useRef, useState, type ReactNode } from "react";
import { IconUpload } from "@tabler/icons-react";
import { dashboards, saved, tool, type Board, type ChartData, type KeptList, type Me } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { formatNumber, formatStamp, formatWhen, label, lower, plural, recordPath, typeLabel, typePlural } from "../format";
import { k, t } from "../i18n";
import { setHref } from "../listquery";
import { RETIRED_TYPES } from "../spaces";
import { SheetLink, Value } from "../components/Value";
import { Chart, type ChartResult } from "../components/Chart";
import { ChoiceRow, type Queue } from "../components/ChoiceRow";
import { DataList, SyncNow, useData } from "../components/DataNow";
import { useTypeCounts } from "../components/ExploreFrame";
import { homeValue, ValueFigures, valueShown, type ValueRead } from "../components/Holdout";
import { SHEETS, SheetDrop } from "../components/SheetDrop";
import { useTypeGlyphs } from "../components/TypeIcon";
import { Button } from "../ui";
import { Said } from "./DossierTimeline";
import { ListRow } from "./Explorer";
import { HomeBoard, homeLayout, type Kept, type Size, type TileSpec } from "./HomeBoard";
import { SetupPopup } from "./SetupPopup";
import { Person } from "../people";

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

/** How many choices Home shows, most at stake first. The rest are a click away in Decisions. */
const SHOWN_CHOICES = 8;
/** How many lines, and how many types, a medium tile holds. */
const FEW = 2;
const FEW_TYPES = 6;

// What Home reads, shared with `ahead.ts`, which starts them when a link to Home is pointed at. What changed since the
// last visit isn't among those: reading it is the visit.
export const homeQueue = () => tool("decisions", { limit: SHOWN_CHOICES });
export const homeBoard = (): Promise<Board> => dashboards.layout("home");
export const homeMentions = () => tool("mentions", { limit: 5 });
export const homePinned = () => saved.lists({ pinned: true, counts: true });

const stamp = (at: string) => new Date(at.replace(" ", "T").replace(/\+00$/, "Z"));

/** A time today as its hour, yesterday as "Yesterday", and before that as its date. */
function whenWords(at: string): string {
  const then = stamp(at);
  const now = new Date();
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(now) - day(then)) / 86_400_000);
  if (days <= 0) return formatWhen(then, { hour: "2-digit", minute: "2-digit" });
  if (days === 1) return t("Yesterday");
  return formatWhen(then, { day: "numeric", month: "short" });
}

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

/** What a tile says when it has nothing, in a few words. */
const Nothing = ({ children }: { children: ReactNode }) => <p className="hb-nothing">{children}</p>;

const ownTypes = (me: Me) => me.catalog.types.filter((type) => !type.builtin && !RETIRED_TYPES.includes(type.name));

/** Each type with how many of its records the person may read, opening it in Explore. */
function YourRecords({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const counts = useTypeCounts(me, onSignedOut);
  const glyphOf = useTypeGlyphs(me);
  const types = ownTypes(me);
  if (!types.length) return <Nothing>{t("No records yet.")}{me.may_manage ? <> <Link href="/build/apps">{t("Add an app")}</Link></> : null}</Nothing>;
  const sorted = counts.data ? [...types].sort((a, b) => (counts.data![b.name] ?? 0) - (counts.data![a.name] ?? 0)) : types;
  return (
    <div className="hb-types">
      {sorted.map((type) => {
        const Glyph = glyphOf(type.name);
        const n = counts.data?.[type.name];
        return (
          <Link key={type.name} className="hb-type" href={`/explore/${encodeURIComponent(type.name)}`} data-type={type.name}>
            <Glyph size={16} className="icon" aria-hidden="true" />
            <span className="grow">{typePlural(type.name)}</span>
            <b className="num">{n === undefined ? "" : formatNumber(n)}</b>
          </Link>
        );
      })}
    </div>
  );
}

const changeLines = (c: Changed) => c.signals.groups.length + c.decided.groups.length + (c.data && (c.data.failed.length || c.data.failed_syncs || c.data.quarantine.new) ? 1 : 0);

function Changes({ changed }: { changed?: Changed }) {
  if (!changed) return <div className="skeleton tall" aria-label={t("Loading")} />;
  if (!changeLines(changed)) return <Nothing>{t("No recent changes.")}</Nothing>;
  return (
    <>
      <ul className="timeline">
        {changed.decided.groups.map((g) => <DecidedLine key={`${g.verb} ${g.by.name} ${g.type} ${g.action ?? g.rule ?? ""}`} group={g} />)}
        {changed.signals.groups.map((g) => <SignalLine key={`${g.type} ${g.kind} ${g.rule ?? ""} ${g.severity}`} group={g} />)}
        {changed.data ? <DataLine data={changed.data} /> : null}
      </ul>
      {changed.signals.more || changed.decided.more ? <p className="meta">{t("Showing latest changes.")}</p> : null}
    </>
  );
}

/** One chart or number from the home board, read at the person's clearance. */
function Pinned({ chart }: { chart: ChartData }) {
  const read = useLoad<{ result?: ChartResult; withheld?: boolean }>(() => dashboards.chart(chart.id), [chart.id]);
  if (read.problem) return <Nothing>{read.problem}</Nothing>;
  if (!read.data) return <div className="skeleton" aria-label={t("Loading")} />;
  if (read.data.withheld || !read.data.result) return <Value value={{ withheld: true }} />;
  return <Chart kind={chart.kind} result={read.data.result} source={chart.source} />;
}

/** Board widgets that are tiles of their own already, or only words between others. */
const NOT_TILES = ["decisions", "heading"];

/** Brings a spreadsheet in from Home's Data tile. */
function Import({ onDone }: { onDone: () => void }) {
  const choose = useRef<HTMLInputElement>(null);
  const [files, setFiles] = useState<File[]>();
  return (
    <>
      <Button size="s" variant="ghost" icon={<IconUpload size={14} aria-hidden="true" />} onClick={() => choose.current?.click()}>{t("Import")}</Button>
      <input
        ref={choose}
        type="file"
        hidden
        multiple
        accept={SHEETS}
        aria-label={t("Spreadsheet (CSV, Excel)")}
        onChange={(e) => {
          const chosen = Array.from(e.target.files ?? []);
          e.target.value = "";
          if (chosen.length) setFiles(chosen);
        }}
      />
      {files ? <SheetDrop files={files} onClose={() => { setFiles(undefined); onDone(); }} /> : null}
    </>
  );
}

export function Home({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const person = me.kind === "person";
  const none = () => Promise.resolve(undefined);
  const queue = useLoad<Queue | undefined>(person ? homeQueue : none, [person], onSignedOut);
  // Opening Home is a visit, so the next one counts from here.
  const changed = useLoad<Changed | undefined>(() => (person ? tool("what_changed", { visit: true }) : Promise.resolve(undefined)), [person], onSignedOut);
  const layout = useLoad<{ tiles: Kept[] | null } | undefined>(person ? homeLayout : none, [person], onSignedOut);
  const board = useLoad<Board | undefined>(person ? homeBoard : none, [person], onSignedOut);
  const mentions = useLoad<{ mentions: Mention[] } | undefined>(person ? homeMentions : none, [person], onSignedOut);
  const lists = useLoad<{ lists: KeptList[] } | undefined>(person ? homePinned : none, [person], onSignedOut);
  const value = useLoad<ValueRead | undefined>(person ? homeValue : none, [person], onSignedOut);
  // Only whoever looks after the data is told how it stands.
  const data = useData(onSignedOut, Boolean(changed.data?.data));
  const today = formatWhen(new Date(), { weekday: "long", day: "numeric", month: "long" });
  if (!person) {
    return (
      <div className="pv">
        <div className="pv-head"><h1>{t("Home")}</h1></div>
        <p className="pv-quiet">{t("Not available for agent accounts.")}</p>
      </div>
    );
  }

  const q = queue.data;
  const shown = q?.choices.slice(0, SHOWN_CHOICES) ?? [];
  const since = changed.data ? whenWords(changed.data.since) : "";
  const charts = (board.data?.charts ?? []).filter((c) => !c.withheld && !NOT_TILES.includes(c.kind));
  const numbers = charts.filter((c) => c.kind === "number");
  const hasData = Boolean(data.found);
  const ofChart = (c: ChartData, size: Size): TileSpec => ({ id: `chart:${c.id}`, name: c.title, said: true, size, body: <Pinned chart={c} />, on: c.kind !== "flags" });
  // A tile is as large as what it holds needs, until the person sizes it.
  const tiles: TileSpec[] = [
    {
      id: "needs", name: t("Needs you"), size: shown.length > FEW ? "l" : "m", count: q ? `${formatNumber(q.total)}${q.more ? "+" : ""}` : undefined,
      end: <Link href="/decisions">{t("All decisions")}</Link>,
      flush: shown.length > 0,
      body: !q ? <div className="skeleton tall" aria-label={t("Loading")} /> : shown.length ? <div className="rows">{shown.map((c) => <ChoiceRow key={c.key} choice={c} />)}</div> : <Nothing>{t("No open decisions.")}</Nothing>,
    },
    { id: "records", name: t("Records"), size: ownTypes(me).length > FEW_TYPES ? "l" : "m", end: <Link href="/explore">{t("Explore")}</Link>, flush: true, body: <YourRecords me={me} onSignedOut={onSignedOut} /> },
    {
      id: "changed", name: t("What changed"), size: changed.data && changeLines(changed.data) > FEW ? "l" : "m",
      count: !changed.data ? undefined : changed.data.first_visit ? t("In the last day") : since === t("Yesterday") ? t("Since yesterday") : t("Since {when}", { when: since }),
      body: <Changes changed={changed.data} />,
    },
    ...(hasData
      ? [{
          id: "data", name: t("Data"), size: "m", flush: true,
          end: <><Import onDone={data.reload} />{data.found!.sources.length ? <SyncNow variant="ghost" syncing={data.syncing} onSync={() => void data.sync()} /> : null}</>,
          body: (
            <>
              {data.problem ? <p className="problem small" role="alert">{data.problem}</p> : null}
              <div className="rows">
                <DataList found={data.found!} empty={<Nothing>{t("Nothing connected yet.")} <Link href="/build/data">{t("Connect a system")}</Link></Nothing>} />
                {changed.data?.data && changed.data.data.quarantine.waiting > 0 ? (
                  <Link className="row data-row" href="/build/data">
                    <span className="dot decide" aria-hidden="true" />
                    <div className="grow row-title">{t("{rows} in quarantine", { rows: plural(changed.data.data.quarantine.waiting, t("row"), t("rows")) })}</div>
                  </Link>
                ) : null}
              </div>
            </>
          ),
        } satisfies TileSpec]
      : []),
    ...numbers.map((c) => ofChart(c, numbers.length === 1 ? "m" : "s")),
    ...charts.filter((c) => c.kind !== "number").map((c) => ofChart(c, c.kind === "bars" || c.kind === "line" ? "m" : "l")),
    ...(mentions.data?.mentions.length
      ? [{
          id: "mentions", name: t("Mentioned you"), size: "m" as Size, flush: true,
          body: (
            <div className="rows" aria-label={t("Comments that mention you")}>
              {mentions.data.mentions.map((m) => (
                <Link key={m.comment} className="row" href={recordPath(m.object)} data-mention={m.part}>
                  <div className="grow">
                    <div className="row-title"><Value value={m.title} /></div>
                    <div className="row-sub"><Person id={m.by} />: <Said text={m.text} /></div>
                  </div>
                  <span className="meta">{formatStamp(m.at)}</span>
                </Link>
              ))}
            </div>
          ),
        }]
      : []),
    ...(lists.data?.lists.length
      ? [{ id: "lists", name: t("Your lists"), size: "m" as Size, flush: true, body: <div className="rows" aria-label={t("Lists pinned to Home")}>{lists.data.lists.map((l) => <ListRow key={l.id} list={l} />)}</div> }]
      : []),
    ...(value.data && valueShown(value.data).length ? [{ id: "value", name: t("Value"), size: "l" as Size, body: <ValueFigures read={value.data} /> }] : []),
  ];
  // Every tile is known before the board is laid out, so none jumps as another arrives.
  const ready = [queue, changed, layout, board, mentions, lists, value].every((r) => r.data !== undefined || r.problem) && (!changed.data?.data || data.found || data.restricted || data.problem);
  const problem = queue.problem ?? changed.problem;
  return (
    <div className="pv home-front" data-loaded={ready ? "" : undefined}>
      <HomeBoard title={t("Home")} count={today} tiles={tiles} kept={layout.data?.tiles ?? null} ready={Boolean(ready)} problem={problem} />
      <SetupPopup me={me} />
    </div>
  );
}
