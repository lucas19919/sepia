// An app's board: a type's records in columns by
// one of its enums. Each column's head counts its records and works out the entry's `sum` for them, both read through
// the guard, so they cover everything the reader may read and nothing above them. A card shows its title, its first
// link and its money, the days since it reached its column (red when it's late) and the initials of whose it is. A
// dropped card proposes the entry's move at once, through its action, its approvals and the outbox; one that waits for
// approval stays in its column, marked with where it's going and how many have approved, and opens its form only when
// it asks for more than the column. Records that aren't open show for the last 30 days, as a filter the reader can take
// off. Nothing here knows what a record is.

import { useState, type ReactNode } from "react";
import { IconArrowRight, IconLayoutKanban, IconTable } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import type { AppEntry } from "../apps";
import type { Live } from "../events";
import { describe, useLoad } from "../load";
import { Link, openSheet, replace, useSearch, useSheet } from "../router";
import { label } from "../format";
import { stateQuery, type ListState } from "../listquery";
import { t } from "../i18n";
import { Badge, Chip, Dialog, Segmented } from "../ui";
import { FilterBar } from "../components/Filters";
import { ActionForm } from "../components/Actions";
import { Value } from "../components/Value";
import { isoDay } from "../components/QuickEdit";
import type { Listed } from "./RecordList";
import { initials } from "./ThreadShared";

/** How many cards a column shows at first, and how many more each "more" adds. */
const CARDS = 20;
/** How far back a board shows records that aren't open any more, until the reader takes that filter off. */
const RECENT_DAYS = 30;

/** A move waiting for approval: where it goes, and how many have approved of how many it needs. */
type Waiting = { run: number; to: string; approved: number; needed: number };
type Column = { stage: string; total: number; records: Listed[] };

/** The moves waiting for approval on a type's records, by record, from `proposals` as the reader may see them. */
async function waitingMoves(type: string, action: string, param: string): Promise<Record<string, Waiting>> {
  const read = (await tool("proposals", { state: "waiting", type }).catch(() => ({ runs: [] }))) as {
    runs?: { run: number; action: string; object?: string; params?: Record<string, unknown>; decisions?: { decision: string }[]; approvals_still_needed?: number }[];
  };
  const out: Record<string, Waiting> = {};
  for (const r of read.runs ?? []) {
    const to = r.params?.[param];
    if (r.action !== action || !r.object || typeof to !== "string") continue;
    const approved = (r.decisions ?? []).filter((d) => d.decision === "approved").length;
    out[r.object] = { run: r.run, to, approved, needed: approved + (r.approvals_still_needed ?? 0) };
  }
  return out;
}

/** Whole days from a date to today, on the reader's own calendar, or nothing if it isn't a date they may read. */
function daysSince(value: unknown): number | undefined {
  if (typeof value !== "string" || value.length < 10) return undefined;
  const [y, m, d] = value.slice(0, 10).split("-").map(Number);
  if (!y || !m || !d) return undefined;
  const today = new Date();
  const from = new Date(y, m - 1, d);
  return Math.max(0, Math.round((new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime() - from.getTime()) / 86_400_000));
}

/** A value to show, or nothing when it's empty or withheld. */
const shown = (v: unknown) => (v === null || v === undefined || v === "" || (typeof v === "object" && "withheld" in (v as object)) ? undefined : v);

/** A Kanban board: a type's records in columns by an enum. Each column's
 * head counts its records and works out the entry's `sum` for them through the guard, so both cover everything the
 * reader may read and nothing above them. A card shows its title, its first link and its money, the days since it
 * reached its column and whose it is. A dropped card proposes the move at once, and one waiting for approval stays
 * where it is, marked with where it's going. Records that aren't open show for the last 30 days, as a filter the
 * reader can take off. */
export function BoardView({ me, type, entry, made, state, setState, table, onSignedOut }: {
  me: Me;
  type: TypeInfo;
  entry: AppEntry;
  made: number;
  state: ListState;
  setState: (next: ListState) => void;
  /** The same records as a table, for the switcher, with how many changes the board has made. */
  table: (made: number) => ReactNode;
  onSignedOut: () => void;
}) {
  const [mode, setMode] = useState<"board" | "table">("board");
  const search = useSearch();
  const sheet = useSheet();
  const [refresh, setRefresh] = useState(0);
  const [dragging, setDragging] = useState<string>();
  const [overCol, setOverCol] = useState<string>();
  const [moveProblem, setMoveProblem] = useState<string>();
  const [formMove, setFormMove] = useState<{ object: string; to: string }>();
  const [more, setMore] = useState<Record<string, number>>({});
  const groupField = entry.group_by!.path;
  const rawValues = entry.group_by!.values;
  const stages: string[] = Array.isArray(rawValues) ? rawValues : rawValues ? Object.keys(rawValues) : [];
  const columns = entry.columns ?? [];
  const linked = columns.find((c) => c.kind === "link" && !c.many && c.path !== groupField)?.path;
  const money = columns.find((c) => c.kind === "money")?.path;
  const fields = Array.from(new Set([groupField, linked, money, entry.owner, entry.since, entry.late].filter((f): f is string => Boolean(f))));
  const ma = entry.move_action;
  const param = ma?.param ?? groupField;

  // Records that aren't open show for the last 30 days by when they reached their column, until the reader says all.
  const recentOnly = Boolean(entry.open && entry.since) && search.get("closed") !== "all";
  const base = stateQuery(me, type, state);
  const recent = `${entry.open} || ${entry.since} >= date(${JSON.stringify(isoDay(new Date(Date.now() - RECENT_DAYS * 86_400_000)))})`;
  const query = { ...base, filter: recentOnly ? (base.filter ? `(${base.filter}) && (${recent})` : recent) : base.filter };
  // A sum is a measure over the column's condition, so a set carried in some other way isn't summed.
  const summed = entry.sum && !(query.via || query.flagged || query.text || query.ids?.length) ? entry.sum : undefined;
  const live: Live = { kinds: ["records", "runs"], types: [type.name] };

  // Each column is read on its own, so its count is every record in it the reader may read, not those on one page.
  const loadBoard = async (): Promise<{ columns: Column[]; sums: Record<string, unknown> }> => {
    if (mode !== "board") return { columns: [], sums: {} };
    const [read, sums] = await Promise.all([
      Promise.all(
        stages.map(async (stage) => {
          const inColumn = `${groupField} == ${JSON.stringify(stage)}`;
          const got = (await tool("query", {
            ...query,
            filter: query.filter ? `(${query.filter}) && ${inColumn}` : inColumn,
            fields,
            sort: entry.sort?.by,
            descending: entry.sort ? entry.sort.descending : undefined,
            limit: CARDS + (more[stage] ?? 0),
          })) as { total: number; records: Listed[] };
          return { stage, total: got.total, records: got.records };
        }),
      ),
      summed
        ? (tool("metric", { name: summed, filter: query.filter, group_by: groupField }) as Promise<{ groups?: { group: unknown; value: unknown }[] }>).catch(() => ({ groups: [] }))
        : Promise.resolve({ groups: [] }),
    ]);
    return { columns: read, sums: Object.fromEntries((sums.groups ?? []).filter((g) => typeof g.group === "string").map((g) => [g.group as string, g.value])) };
  };
  const board = useLoad<{ columns: Column[]; sums: Record<string, unknown> }>(
    mode === "board" ? { key: `app board ${type.name} ${JSON.stringify(query)} ${fields.join(",")} ${JSON.stringify(more)} ${summed ?? ""}`, load: loadBoard } : loadBoard,
    [mode, type.name, JSON.stringify(query), made, refresh, fields.join("|"), JSON.stringify(more), summed],
    onSignedOut,
    // Cards move when others change them, without a reload.
    { live },
  );
  const waiting = useLoad<Record<string, Waiting>>(
    () => (ma && mode === "board" ? waitingMoves(type.name, ma.name, param) : Promise.resolve({})),
    [mode, type.name, ma?.name, param, made, refresh],
    onSignedOut,
    { live },
  );

  // A drop proposes the move at once: it's done, or it waits for approval with the card where it is. Only a move that
  // asks for more than the column opens its form.
  const move = async (object: string, fromStage: string | undefined, toStage: string) => {
    if (!ma || fromStage === toStage || waiting.data?.[object]) return;
    setMoveProblem(undefined);
    if (ma.form) {
      setFormMove({ object, to: toStage });
      return;
    }
    try {
      await tool("run_action", { object, action: ma.name, params: { [param]: toStage }, reason: t("Moved to {stage} on board", { stage: label(toStage) }), key: crypto.randomUUID() });
    } catch (error) {
      setMoveProblem(describe(error));
    }
    setRefresh((n) => n + 1);
  };

  const switcher = (
    <Segmented
      aria-label={t("Display")}
      value={mode}
      onChange={setMode}
      options={[
        { value: "board", label: <span className="app-tab"><IconLayoutKanban size={15} aria-hidden="true" />{t("Kanban")}</span> },
        { value: "table", label: <span className="app-tab"><IconTable size={15} aria-hidden="true" />{t("Table")}</span> },
      ]}
    />
  );

  if (mode === "table") {
    return (
      <div>
        <div className="board-bar">{switcher}</div>
        {table(made + refresh)}
      </div>
    );
  }

  const showClosed = (all: boolean) => {
    const params = new URLSearchParams(window.location.search);
    if (all) params.set("closed", "all");
    else params.delete("closed");
    const rest = params.toString();
    replace(`${window.location.pathname}${rest ? `?${rest}` : ""}`);
  };
  const recentLabel = t("Closed in the last {n} days", { n: RECENT_DAYS });

  return (
    <section aria-label={t(entry.label)} data-view="board">
      <div className="board-top">
        <div className="list-filters mb-4 grow">
          {entry.open && entry.since ? (
            recentOnly ? (
              <Chip active onRemove={() => showClosed(true)} removeLabel={t("Show all")}>
                {recentLabel}
              </Chip>
            ) : (
              <Chip onClick={() => showClosed(false)}>{recentLabel}</Chip>
            )
          ) : null}
          <FilterBar me={me} type={type} rows={state.rows ?? []} cel={state.cel ?? ""} onChange={(rows, cel) => setState({ ...state, rows, cel })} />
        </div>
        {switcher}
      </div>
      {board.problem ? <p className="problem mb-3">{board.problem}</p> : null}
      {moveProblem ? <p className="problem mb-3" role="alert">{moveProblem}</p> : null}
      <div className="board-columns" data-board-group={groupField}>
        {(board.data?.columns ?? stages.map((stage) => ({ stage, total: 0, records: [] }))).map(({ stage, total, records }) => {
          const sum = shown(board.data?.sums[stage]);
          return (
            <div
              key={stage}
              className={`board-col${overCol === stage ? " over" : ""}`}
              data-stage={stage}
              onDragOver={(e) => {
                if (!ma) return;
                e.preventDefault();
                if (overCol !== stage) setOverCol(stage);
              }}
              onDragLeave={() => {
                if (overCol === stage) setOverCol(undefined);
              }}
              onDrop={(e) => {
                e.preventDefault();
                setOverCol(undefined);
                setDragging(undefined);
                const raw = e.dataTransfer.getData("application/x-sepia-record");
                if (!raw) return;
                try {
                  const parsed = JSON.parse(raw) as { object: string; from?: string };
                  void move(parsed.object, parsed.from, stage);
                } catch {
                  // Something else was dropped here, which isn't a card.
                }
              }}
            >
              <div className="board-col-head">
                <span className="board-col-title">{label(stage)}</span>
                <span className="board-col-count" data-count={total}>{board.data ? total : ""}</span>
                {sum !== undefined ? (
                  <span className="board-col-sum">
                    <Value value={sum} />
                  </span>
                ) : null}
              </div>
              <div className="board-cards">
                {board.data && records.length === 0 ? <p className="board-empty quiet t-s">{t("No records")}</p> : null}
                {records.map((r) => (
                  <BoardCard
                    key={r.object}
                    r={r}
                    type={type}
                    entry={entry}
                    stage={stage}
                    linked={linked}
                    money={money}
                    waiting={waiting.data?.[r.object]}
                    on={sheet === r.object}
                    dragging={dragging === r.object}
                    onDrag={setDragging}
                  />
                ))}
                {total > records.length ? (
                  <button type="button" className="board-more" onClick={() => setMore((m) => ({ ...m, [stage]: (m[stage] ?? 0) + CARDS }))}>
                    {t("{n} more", { n: total - records.length })}
                  </button>
                ) : null}
              </div>
            </div>
          );
        })}
      </div>
      {formMove && ma ? (
        <Dialog open onOpenChange={(o) => (o ? null : setFormMove(undefined))} title={label(ma.name)}>
          <ActionForm
            object={formMove.object}
            action={ma.name}
            initialParams={{ [param]: formMove.to }}
            onCancel={() => setFormMove(undefined)}
            onDone={() => {
              setFormMove(undefined);
              setRefresh((n) => n + 1);
            }}
          />
        </Dialog>
      ) : null}
    </section>
  );
}

/** One card: its title, its first link, its money, the days since it reached its column (red when it's late) and the
 * initials of whose it is. A move waiting for approval is marked on it, with where it's going. */
function BoardCard({ r, type, entry, stage, linked, money, waiting, on, dragging, onDrag }: {
  r: Listed;
  type: TypeInfo;
  entry: AppEntry;
  stage: string;
  linked?: string;
  money?: string;
  waiting?: Waiting;
  on: boolean;
  dragging: boolean;
  onDrag: (object: string | undefined) => void;
}) {
  const id = r.object.slice(r.object.indexOf("/") + 1);
  const sub = linked ? shown(r.fields[linked]) : undefined;
  const amount = money ? shown(r.fields[money]) : undefined;
  const owner = entry.owner ? shown(r.fields[entry.owner]) : undefined;
  const days = entry.since ? daysSince(r.fields[entry.since]) : undefined;
  const late = entry.late ? r.fields[entry.late] === true : false;
  const movable = Boolean(entry.move_action) && !waiting;
  return (
    <div
      className={`board-card${dragging ? " dragging" : ""}${waiting ? " pending" : ""}${on ? " on" : ""}`}
      data-record={r.object}
      data-waiting={waiting ? waiting.to : undefined}
      draggable={movable}
      onDragStart={(e) => {
        onDrag(r.object);
        e.dataTransfer.setData("application/x-sepia-record", JSON.stringify({ object: r.object, from: stage }));
        e.dataTransfer.effectAllowed = "move";
      }}
      onDragEnd={() => onDrag(undefined)}
      onClick={(e) => {
        if (!(e.target instanceof Element && e.target.closest("a, button"))) openSheet(r.object);
      }}
    >
      <Link className="board-card-title" href={`/explore/${encodeURIComponent(type.name)}/${encodeURIComponent(id)}`}>
        <Value value={r.title} />
      </Link>
      {sub !== undefined ? (
        <span className="board-card-sub">
          <Value value={sub} />
        </span>
      ) : null}
      {amount !== undefined || days !== undefined || owner !== undefined ? (
        <div className="board-card-foot">
          {amount !== undefined ? <Value value={amount} /> : null}
          <span className="grow" />
          {days !== undefined ? (
            <span className={`board-card-age${late ? " quiet" : ""}`} title={t("In {stage} for {n} days", { stage: label(stage), n: days })}>
              {t("{n} d", { n: days })}
            </span>
          ) : null}
          {owner !== undefined ? (
            <span className="owner" title={String(owner)}>
              {initials(String(owner))}
            </span>
          ) : null}
        </div>
      ) : null}
      {waiting ? (
        <div className="board-card-wait mt-2">
          <Badge tone="decide">
            <IconArrowRight className="icon" aria-hidden="true" />
            {t("{stage} · {n} of {total} approved", { stage: label(waiting.to), n: waiting.approved, total: waiting.needed })}
          </Badge>
        </div>
      ) : null}
    </div>
  );
}
