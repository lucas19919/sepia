// One thing to do in Decisions, and everything it's to be done for, as a table. Records with a signal are a list as in
// Explore: found by typing, narrowed by how their values spread, picked, and acted on together. Everything else is a
// table of what waits, each opening beside it, and proposals are approved or declined together, each on its own through
// the guard.

import { useEffect, useMemo, useState, type FormEvent } from "react";
import { IconCheck, IconDots, IconFilter, IconFlag } from "@tabler/icons-react";
import { tool, type ActionParam, type Me, type TypeInfo } from "../api";
import { useOnScreen } from "../copilot";
import { LIVE_WAITING, choicePath, groupPath, groupRead, groupTitle, namedBy, onAGroup, type Group, type GroupRecord, type OneGroup } from "../decisions";
import { formatAmount, formatDate, formatNumber, label, lower, plural, typeLabel, typePlural, whenWords, idOf } from "../format";
import { t } from "../i18n";
import { columnLabel, isNumericKind, kindOf, readState, resolve, setHref, stateQuery, type ListState } from "../listquery";
import { describe, useLoad } from "../load";
import { useNames } from "../people";
import { workThrough } from "../queue";
import { navigate, openSheet, replace, useSearch } from "../router";
import { BulkActionForm } from "../components/Actions";
import { type Choice } from "../components/ChoiceRow";
import { DecisionPanel } from "../components/DecisionPanel";
import { WhyBox } from "../components/Decision";
import { useWaiting } from "../components/DecisionsFrame";
import { valueWords } from "../components/FactView";
import { useFilters } from "../components/Filters";
import { aboutTarget } from "../components/Moves";
import { ListBar, optionsOf, type Picks } from "../components/ListBar";
import { RowsTable, type Col } from "../components/RowsTable";
import { Spreads } from "../components/Spreads";
import { Value } from "../components/Value";
import { Button, Chip, Dialog, EmptyState, Field, Menu, PageHead, TextArea, useToast, type MenuItem } from "../ui";
import { ListSearch, PAGE, RecordTable, listPage } from "./RecordList";
import { plainText } from "../values";
import { usePageKeys } from "../keys";
import { Loading } from "../components/Loading";

export function DecisionGroup({ me, groupKey, onSignedOut }: { me: Me; groupKey: string; onSignedOut: () => void }) {
  const waiting = useWaiting();
  const read = useLoad<OneGroup>(groupRead(groupKey), [groupKey], onSignedOut, { live: LIVE_WAITING });
  const known = waiting.data?.groups.find((g) => g.key === groupKey);
  const group = read.data?.group ?? undefined;
  const reload = () => {
    read.reload();
    waiting.reload();
  };
  const title = groupTitle(group ?? known ?? namedBy(groupKey));
  const type = me.catalog.types.find((x) => x.name === (group?.type ?? namedBy(groupKey).type));
  if (group?.records && type) return <Records me={me} group={group} type={type} records={read.data?.records ?? []} columns={read.data?.columns ?? []} onChanged={reload} onSignedOut={onSignedOut} />;
  if (group) return <Choices me={me} group={group} type={type} choices={read.data?.choices ?? []} onChanged={reload} onSignedOut={onSignedOut} />;
  const { action } = namedBy(groupKey);
  return (
    <div className="page">
      <PageHead title={title} actions={action && !read.data ? <Button variant="primary" disabled>{label(action)}</Button> : undefined} />
      {read.data ? null : <ListBar text="" onText={() => undefined} placeholder={t("Search decisions")} />}
      {read.problem ? <p className="problem">{read.problem}</p> : null}
      <div className="card list-results">
        {read.data ? <EmptyState>{t("Nothing is waiting here.")}</EmptyState> : <Loading as="table" />}
      </div>
    </div>
  );
}

/** Drops the work on records that need nothing, with why, so their signal closes. */
function Dismiss({ work, n, onDone, onClose }: { work: number[]; n: number; onDone: () => void; onClose: () => void }) {
  const [why, setWhy] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const send = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    let failed: unknown;
    for (const id of work) {
      await tool("close_work", { id, outcome: why.trim(), dropped: true }).catch((error) => (failed = error));
    }
    setBusy(false);
    onDone();
    if (failed) return setProblem(describe(failed));
    toast({ text: t("Dismissed {n}.", { n: formatNumber(n) }) });
    onClose();
  };
  return (
    <Dialog open onOpenChange={(open) => (open || busy ? undefined : onClose())} title={t("Dismiss {n}", { n: formatNumber(n) })}>
      <form className="ui-form" onSubmit={send}>
        <Field label={t("Reason")}>
          <TextArea rows={2} value={why} maxLength={2000} onChange={(e) => setWhy(e.target.value)} autoFocus />
        </Field>
        {problem ? <p className="problem mb-0" role="alert">{problem}</p> : null}
        <div className="btn-row">
          <Button type="submit" variant="primary" disabled={busy || !why.trim()}>{busy ? t("Working…") : t("Dismiss")}</Button>
          <Button onClick={onClose} disabled={busy}>{t("Cancel")}</Button>
        </div>
      </form>
    </Dialog>
  );
}

/** The column a list of records to act on starts sorted by: the last one that says what's at stake. */
function mostFirst(me: Me, type: TypeInfo, columns: string[]): { by: string; descending: boolean } | undefined {
  const kinds = [...(columns.length ? columns : type.key_properties)].reverse().map((path) => ({ path, kind: kindOf(resolve(me, type, path)) }));
  const by = kinds.find((c) => c.kind === "money") ?? kinds.find((c) => isNumericKind(c.kind));
  return by ? { by: by.path, descending: true } : undefined;
}

/** The first rows of a list of records to act on, as its table asks for them, for `ahead.ts`. */
export function groupRows(me: Me, { group, records, columns }: OneGroup): (() => Promise<unknown>) | undefined {
  const type = me.catalog.types.find((t) => t.name === group?.type);
  if (!group?.records || !type || !records?.length) return undefined;
  const sort = mostFirst(me, type, columns ?? []);
  const args = { fields: columns?.length ? columns : type.key_properties, sort: sort?.by, descending: sort?.descending, limit: PAGE, offset: 0 };
  return () => listPage(stateQuery(me, type, { ids: records.map((r) => idOf(r.object)) }), args);
}

/** Records to act on, as a list in Explore, with what they wait for as the page's main button. */
function Records({ me, group, type, records, columns, onChanged, onSignedOut }: { me: Me; group: Group; type: TypeInfo; records: GroupRecord[]; columns: string[]; onChanged: () => void; onSignedOut: () => void }) {
  const search = useSearch();
  const state = readState(search);
  const [rail, setRail] = useState(false);
  const [total, setTotal] = useState<number>();
  const [chosen, setChosen] = useState<string[]>([]);
  const [acting, setActing] = useState<{ action: TypeInfo["actions"][number]; objects: string[] }>();
  const [dismissing, setDismissing] = useState<{ work: number[]; n: number }>();

  // The group's own records, or those with one of its signals. The address names the signal, never a record.
  const inIt = useMemo(() => records.filter((r) => !state.flagged || r.rules.includes(state.flagged)), [records, state.flagged]);
  const ids = inIt.map((r) => idOf(r.object));
  const inside: ListState = { rows: state.rows, cel: state.cel, text: state.text, ids };
  const query = stateQuery(me, type, inside);
  const here = new Set(inIt.map((r) => r.object));
  const picked = chosen.filter((object) => here.has(object));
  const go = (next: ListState) => {
    const kept = { rows: next.rows?.length ? next.rows : undefined, cel: next.cel || undefined, text: next.text || undefined, flagged: next.flagged };
    replace(Object.values(kept).some(Boolean) ? `${groupPath(group.key)}?q=${encodeURIComponent(JSON.stringify(kept))}` : groupPath(group.key));
  };
  const filters = useFilters({ me, type, rows: state.rows ?? [], cel: state.cel ?? "", onChange: (rows, cel) => go({ ...state, rows, cel }), addLabel: t("Condition") });

  // A link to one record's signal opens the record.
  const linked = search.get("choice");
  const sort = mostFirst(me, type, columns);
  const work = (at: string, by = sort) => void workThrough(query, { mode: {}, quick: [], featured: group.action ?? undefined }, by, at);
  useEffect(() => {
    if (!linked || !records.length) return;
    const id = Number(linked.match(/^work:(\d+)$/)?.[1]);
    const record = records.find((r) => r.work.includes(id)) ?? (records.length === 1 ? records[0] : undefined);
    replace(groupPath(group.key));
    if (record) work(record.object);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [linked, records.length]);

  const actions = type.actions.filter((a) => a.target !== "none");
  const main = actions.find((a) => a.name === group.action);
  const none = picked.length === 0;
  useOnScreen(aboutTarget({ kind: "set", type: type.name, ...(none ? { query } : { objects: picked }) }));
  const workOn = records.filter((r) => picked.includes(r.object)).flatMap((r) => r.work);
  const handles = group.rules.map((r) => `handles=${encodeURIComponent(`${type.name}.${r.rule}`)}`).join("&");
  const more: MenuItem[] = [
    ...actions.filter((a) => a !== main).map((action) => ({ label: label(action.name), disabled: none, onSelect: () => setActing({ action, objects: picked }) })),
    ...(actions.length > (main ? 1 : 0) ? (["divider"] as MenuItem[]) : []),
    { label: t("Open in Explore"), disabled: none, onSelect: () => navigate(setHref({ type: type.name, ids: picked.map(idOf) }, { space: "decisions" })) },
    { label: t("Dismiss"), disabled: workOn.length === 0, onSelect: () => setDismissing({ work: workOn, n: picked.length }) },
    ...(me.kind === "person" && handles ? (["divider", { label: t("Assign agent"), onSelect: () => navigate(`/build/agents/new?${handles}`) }] as MenuItem[]) : []),
  ];
  const narrowed = (state.rows?.length ?? 0) + (state.cel?.trim() ? 1 : 0) + (state.flagged ? 1 : 0);
  const all = `${formatNumber(group.count)}${group.more ? "+" : ""}`;

  return (
    <div className="page explore-list" data-group-page={group.key}>
      <PageHead
        title={groupTitle(group)}
        count={total !== undefined && total !== group.count ? t("{n} of {all}", { n: formatNumber(total), all }) : all}
        actions={
          <>
            {main ? <Button variant="primary" disabled={none} onClick={() => setActing({ action: main, objects: picked })} data-main>{label(main.name)}{none ? null : ` · ${formatNumber(picked.length)}`}</Button> : null}
            <Menu label={t("More")} items={more} trigger={<Button icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} />} />
          </>
        }
      />
      <div className="explore-bar">
        <ListSearch key={group.key} type={type} value={state.text ?? ""} onSearch={(text) => go({ ...readState(new URLSearchParams(window.location.search)), text })} />
        <Button className="explore-tool" aria-pressed={rail} aria-label={t("Filter")} onClick={() => setRail(!rail)}>
          <IconFilter size={14} aria-hidden="true" />
          <span className="explore-tool-label">{t("Filter")}</span>
          {narrowed ? <span className="explore-badge num" aria-hidden="true">{narrowed}</span> : null}
        </Button>
        <div className="explore-chips list-filters">
          {state.flagged ? (
            <Chip onRemove={() => go({ ...state, flagged: undefined })} removeLabel={t("Remove signal filter")}>
              <IconFlag size={13} aria-hidden="true" />{label(state.flagged)}
            </Chip>
          ) : null}
          {filters.chips}
          {filters.clear}
        </div>
      </div>
      <div className={`explore-body${rail ? " open" : ""}`}>
        {rail ? (
          <aside className="card explore-rail" aria-label={t("Filter")}>
            <div className="explore-rail-head">
              <h2>{t("Filter")}</h2>
              {filters.adder}
            </div>
            {group.rules.length > 1 ? (
              <section className="explore-spread">
                <h2>{t("Signals")}</h2>
                <div className="spread-bars">
                  {group.rules.map((r) => (
                    <button key={r.rule} type="button" className={state.flagged === r.rule ? "on" : undefined} aria-pressed={state.flagged === r.rule} onClick={() => go({ ...state, flagged: state.flagged === r.rule ? undefined : r.rule })}>
                      <i style={{ width: `${(r.count / group.count) * 100}%` }} />
                      <span>{label(r.rule)}</span>
                      <span className="spread-count">{formatNumber(r.count)}</span>
                    </button>
                  ))}
                </div>
              </section>
            ) : null}
            <Spreads me={me} type={type} state={inside} onRows={(rows) => go({ ...state, rows })} onSignedOut={onSignedOut} rail />
          </aside>
        ) : null}
        <div className="card list-results">
          <RecordTable
            key={group.key}
            me={me}
            type={type}
            columns={columns}
            named
            keys={[group.key, JSON.stringify(query)]}
            onSignedOut={onSignedOut}
            load={(args) => (ids.length ? listPage(query, args) : Promise.resolve({ total: 0, returned: 0, records: [] }))}
            sorted={sort}
            counted={[lower(typeLabel(type.name)), lower(typePlural(type.name))]}
            onTotal={setTotal}
            picks={{ picked, onPick: setChosen }}
            onOpen={(object, by) => work(object, by)}
          />
        </div>
      </div>
      {acting ? (
        <Dialog open onOpenChange={(open) => (open ? undefined : setActing(undefined))} title={`${label(acting.action.name)} · ${plural(acting.objects.length, lower(typeLabel(type.name)), lower(typePlural(type.name)))}`}>
          <BulkActionForm
            plain
            objects={acting.objects}
            action={acting.action}
            onDone={() => {
              setChosen([]);
              onChanged();
            }}
            onCancel={() => setActing(undefined)}
          />
        </Dialog>
      ) : null}
      {dismissing ? <Dismiss {...dismissing} onDone={() => { setChosen([]); onChanged(); }} onClose={() => setDismissing(undefined)} /> : null}
    </div>
  );
}

/** A value as text, to find and sort by. */
function plain(value: unknown): string {
  if (value && typeof value === "object") {
    if ("amount" in value) return `${value.amount} ${"currency" in value ? value.currency : ""}`;
    if ("title" in value) return plain(value.title);
  }
  return plainText(value);
}

/** What a choice is about, in a cell: its record by its title, or that it makes a new one. */
function About({ choice }: { choice: Choice }) {
  if (choice.object) return <span><Value value={choice.record ?? idOf(choice.object)} /></span>;
  if (choice.type) return <>{t("A new {type}", { type: lower(typeLabel(choice.type)) })}</>;
  return null;
}

const amountOf = (c: Choice) => (c.stake.amount ? Number(c.stake.amount.amount) : undefined);
const sinceCol: Col<Choice> = { key: "since", label: "", number: true, cell: (c) => whenWords(c.since), by: (c) => c.since };

/** How many columns a table of proposals shows beside its record, so it reads like any other list. */
const BESIDE = 3;

/** The columns for proposals of one action: the record, what each would be run with, then what's worth knowing of the
 * record until there are enough to tell them apart, and what it's worth. */
function proposalCols(me: Me, type: TypeInfo | undefined, group: Group, choices: Choice[], known: Map<string, Record<string, unknown>>): Col<Choice>[] {
  const params: ActionParam[] = (type?.actions.find((a) => a.name === group.action)?.params ?? []).filter((p) => p.type !== "text" && choices.some((c) => c.params?.[p.name] !== undefined && c.params[p.name] !== null));
  // The one that says what it's worth goes last, as in every table here.
  const worth = choices.find((c) => c.stake.amount_from?.startsWith("params."))?.stake.amount_from?.slice(7);
  const given: Col<Choice>[] = params.filter((p) => p.name !== worth).slice(0, BESIDE).map((p) => ({
    key: p.name,
    label: label(p.name, p.unit ?? undefined),
    said: true,
    number: isNumericKind(p.type),
    cell: (c) => <Value value={c.params?.[p.name]} values={p.values} />,
    by: (c) => {
      const v = c.params?.[p.name];
      return typeof v === "number" ? v : v && typeof v === "object" && "amount" in v ? Number((v as { amount: unknown }).amount) : plain(v) || undefined;
    },
  }));
  const names = new Set([...params.map((p) => p.name), type?.title ?? ""]);
  const own: Col<Choice>[] = (type?.key_properties ?? []).filter((path) => !names.has(path) && [...known.values()].some((r) => r[path] !== null && r[path] !== undefined)).slice(0, Math.max(0, BESIDE - given.length)).map((path) => {
    const member = resolve(me, type!, path);
    return {
      key: path,
      label: columnLabel(path, member?.unit),
      said: true,
      number: isNumericKind(kindOf(member)),
      cell: (c) => <Value value={known.get(c.object ?? "")?.[path]} unit={member?.unit} values={member?.values} />,
      by: (c) => {
        const v = known.get(c.object ?? "")?.[path];
        return typeof v === "number" ? v : plain(v) || undefined;
      },
    };
  });
  const value: Col<Choice>[] = choices.some((c) => c.stake.amount)
    ? [{ key: "value", label: worth ? label(worth) : t("Value"), number: true, cell: (c) => (c.stake.amount ? formatAmount(c.stake.amount.amount, c.stake.amount.currency) : null), by: amountOf }]
    : [{ ...sinceCol, label: t("Since") }];
  return [{ key: "about", label: group.type ? typeLabel(group.type) : t("About"), cell: (c) => <About choice={c} />, by: (c) => plain(c.record) }, ...given, ...own, ...value];
}

/** The columns for every other kind of choice. */
function kindCols(group: Group, nameOf: (id?: string | null) => string): Col<Choice>[] {
  const about: Col<Choice> = { key: "about", label: group.type ? typeLabel(group.type) : t("Record"), cell: (c) => <About choice={c} />, by: (c) => plain(c.record) };
  const title: Col<Choice> = { key: "title", label: t("Title"), cell: (c) => <span data-said><Value value={c.title} /></span>, by: (c) => plain(c.title) };
  const from: Col<Choice> = { key: "from", label: t("From"), cell: (c) => (c.from?.kind === "person" ? nameOf(c.from.name) : (c.from?.name ?? null)), by: (c) => c.from?.name ?? undefined };
  const since: Col<Choice> = { ...sinceCol, label: t("Since") };
  const document: Col<Choice> = { key: "document", label: t("Document"), cell: (c) => <Value value={c.document?.title} />, by: (c) => plain(c.document?.title) };
  const [one, two] = [0, 1].map((i): Col<Choice> => ({ key: `record${i}`, label: i ? t("And") : t("Record"), cell: (c) => <Value value={c.records?.[i]?.title ?? c.records?.[i]?.object} />, by: (c) => plain(c.records?.[i]?.title) }));
  switch (group.kind) {
    case "differs":
      return [
        about,
        { key: "property", label: t("Value"), said: false, cell: (c) => <span data-said>{label(c.property ?? "", c.unit ?? undefined)}</span>, by: (c) => c.property },
        { key: "says", label: t("Document says"), cell: (c) => valueWords(c.says, c.unit) },
        { key: "holds", label: t("Record says"), cell: (c) => valueWords(c.holds, c.unit) },
        document,
        since,
      ];
    case "new_values":
      return [about, document, { key: "count", label: t("New values"), number: true, cell: (c) => formatNumber(c.count ?? 1), by: (c) => c.count ?? 1 }, since];
    case "duplicate":
    case "match":
      return [one, two, { key: "score", label: t("Score"), number: true, cell: (c) => `${Math.round((c.score ?? 0) * 100)}%`, by: (c) => c.score }, since];
    case "files":
      return [
        { ...title, label: t("File") },
        { key: "type", label: t("Type"), cell: (c) => typeLabel(c.type ?? ""), by: (c) => c.type },
        { ...about, key: "record", cell: (c) => <Value value={c.record} /> },
        { key: "checks", label: t("To check"), number: true, cell: (c) => (c.checks ? formatNumber(c.checks) : null), by: (c) => c.checks ?? 0 },
        { key: "value", label: t("Value"), number: true, cell: (c) => (c.stake.amount ? formatAmount(c.stake.amount.amount, c.stake.amount.currency) : null), by: amountOf },
        since,
      ];
    case "data":
    case "backup":
      return [{ ...title, label: t("Problem"), cell: (c) => <Value value={c.title} /> }, since];
    case "model_change":
      return [{ ...title, label: t("Change") }, since];
    case "erasure":
      return [about, { key: "phase", label: t("What to do"), cell: (c) => (c.phase === "kept" ? t("Erase what was kept by law") : t("Erase personal data")), by: (c) => c.phase }, from, since];
    case "grant":
      return [title, about, from, since];
    case "settle":
      return [{ ...title, label: t("Action"), cell: (c) => label(c.action ?? ""), by: (c) => c.action }, about, from, since];
    default:
      // A signal on a group of records, or a task.
      return [...(group.rule ? [about] : [{ ...title, label: t("Task") }, { ...about, label: t("Record") }]), ...(group.rule ? [] : [from]), { key: "due", label: t("Due"), number: true, cell: (c) => (c.due_at ? <span className={c.late ? "late" : undefined}>{formatDate(c.due_at)}</span> : null), by: (c) => c.due_at }, since];
  }
}

/** What a choice can be found by. */
const wordsOf = (c: Choice, known?: Record<string, unknown>) =>
  [c.title, c.record, c.from?.name, c.document?.title, c.object && idOf(c.object), ...(c.records ?? []).map((r) => r.title), ...Object.values(c.params ?? {}), ...Object.values(known ?? {})].map(plain).join(" ").toLowerCase();

type Decided = { decided: number; refused: number; each: { id: number; error?: string; message?: string }[] };
/** The most decisions one call takes. */
const AT_ONCE = 100;

/** Everything waiting of one kind, a row each, with the one that's open beside the table. */
function Choices({ me, group, type, choices, onChanged, onSignedOut }: { me: Me; group: Group; type?: TypeInfo; choices: Choice[]; onChanged: () => void; onSignedOut: () => void }) {
  const search = useSearch();
  const nameOf = useNames();
  const toast = useToast();
  const [text, setText] = useState("");
  const [picks, setPicks] = useState<Picks>({});
  const [busy, setBusy] = useState(false);
  const [declining, setDeclining] = useState(false);
  const [problem, setProblem] = useState<string>();
  const approving = group.kind === "approve";
  const files = group.kind === "files";

  // Every proposal starts picked, and every file with nothing on it to look at. One that arrives while the page is open
  // doesn't, so nothing is approved unseen.
  const [chosen, setChosen] = useState<string[]>(() => choices.filter((c) => !files || (c.complete && !c.checks)).map((c) => c.key));

  // What the records themselves say, to tell alike proposals apart.
  const objects = [...new Set(choices.flatMap((c) => (c.object ? [c.object] : [])))];
  const about = useLoad<{ records: { object: string; fields: Record<string, unknown> }[] }>(
    () => (approving && type && objects.length ? tool("query", { type: type.name, ids: objects.map(idOf), fields: type.key_properties, limit: 200 }) : Promise.resolve({ records: [] })),
    [group.key, objects.join("|")],
    onSignedOut,
  );
  const known = new Map((about.data?.records ?? []).map((r) => [r.object, r.fields]));

  const from = (c: Choice) => c.from?.name ?? undefined;
  const typeOf = (c: Choice) => c.object?.split("/")[0] ?? c.records?.[0]?.object.split("/")[0] ?? c.type;
  const has = (id: string, value?: string) => !picks[id]?.length || (value !== undefined && picks[id].includes(value));
  const shown = choices.filter((c) => has("from", from(c)) && has("type", typeOf(c)) && has("late", c.late ? "late" : "on_time") && text.toLowerCase().split(/\s+/).every((w) => wordsOf(c, known.get(c.object ?? "")).includes(w)));
  const picked = shown.filter((c) => chosen.includes(c.key));

  const linked = search.get("choice");
  const open = choices.find((c) => c.key === linked);
  useOnScreen(open?.opens.run !== undefined ? { kind: "record", object: `Decision/${open.opens.run}` } : open?.opens.work !== undefined ? { kind: "decision", work: open.opens.work, title: plain(open.title) } : undefined);
  const close = () => replace(groupPath(group.key));
  const show = (c: Choice) => {
    if (c.opens.change) return navigate(`/build/changes/${encodeURIComponent(c.opens.change)}`);
    // A signal someone raised by hand has no page of its own: its record is what there is to see.
    if (c.kind === "handle" && c.opens.work === undefined && c.object && !onAGroup(c.object)) return openSheet(c.object);
    const to = choicePath(group.key, c.key);
    if (open) replace(to);
    else navigate(to);
  };

  // Once one is decided, the one after it opens, or the one before if it was the last.
  const decided = (key: string) => {
    const at = shown.findIndex((c) => c.key === key);
    const next = shown[at + 1] ?? shown[at - 1];
    if (next) replace(choicePath(group.key, next.key));
    else replace(choices.length > 1 ? groupPath(group.key) : "/decisions");
    onChanged();
  };

  // J and K, or the arrows, move through the table while one is open beside it.
  usePageKeys((key) => {
    const by = key === "j" || (open && key === "arrowdown") ? 1 : key === "k" || (open && key === "arrowup") ? -1 : 0;
    if (!by || shown.length === 0) return false;
    const at = shown.findIndex((c) => c.key === open?.key);
    const next = shown[Math.max(0, Math.min(shown.length - 1, at + by))];
    if (next.key !== open?.key) {
      show(next);
      document.querySelector(`[data-choice="${CSS.escape(next.key)}"]`)?.scrollIntoView({ block: "nearest" });
    }
    return true;
  });

  const decide = async (decision: "approve" | "decline", note?: string) => {
    const ids = picked.flatMap((c) => (c.opens.run === undefined ? [] : [c.opens.run]));
    const total = { decided: 0, refused: 0, why: "" };
    setBusy(true);
    setProblem(undefined);
    try {
      for (let i = 0; i < ids.length; i += AT_ONCE) {
        const done = (await tool("decide_batch", { ids: ids.slice(i, i + AT_ONCE), decision, ...(note ? { note } : {}) })) as Decided;
        total.decided += done.decided;
        total.refused += done.refused;
        total.why ||= done.each.find((e) => e.error)?.message ?? "";
      }
      setDeclining(false);
      toast({ text: decision === "approve" ? t("{n} approved", { n: formatNumber(total.decided) }) : t("{n} declined", { n: formatNumber(total.decided) }) });
      if (total.refused) setProblem(`${t("{n} couldn't be decided.", { n: formatNumber(total.refused) })} ${total.why}`);
      else if (ids.length === choices.length) replace("/decisions");
      else if (open) close();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
      onChanged();
    }
  };

  // Each on its own, since one that's refused shouldn't hold up the rest.
  const complete = picked.filter((c) => c.complete);
  const makeAll = async () => {
    setBusy(true);
    setProblem(undefined);
    const refused: string[] = [];
    for (const c of complete) await tool("make_from_file", { id: c.opens.file }).catch((error) => refused.push(describe(error)));
    setBusy(false);
    toast({ text: t("{n} accepted", { n: formatNumber(complete.length - refused.length) }) });
    if (refused.length) setProblem(`${t("{n} couldn't be accepted.", { n: formatNumber(refused.length) })} ${refused[0]}`);
    else if (complete.length === choices.length) replace("/decisions");
    else if (open) close();
    onChanged();
  };

  const cols = approving ? proposalCols(me, type, group, choices, known) : kindCols(group, nameOf);
  const count = `${formatNumber(group.count)}${group.more ? "+" : ""}`;
  return (
    <div className="page explore-list" data-group-page={group.key}>
      <PageHead
        title={groupTitle(group)}
        count={shown.length !== choices.length ? t("{n} of {all}", { n: formatNumber(shown.length), all: count }) : count}
        actions={
          <>
            {approving ? <Button disabled={busy || picked.length === 0} onClick={() => setDeclining(true)}>{t("Decline")}</Button> : null}
            {approving || files ? (
              <Button variant="primary" disabled={busy || (approving ? picked : complete).length === 0} onClick={() => void (approving ? decide("approve") : makeAll())} data-main>
                <IconCheck size={16} aria-hidden="true" />
                {approving ? t("Approve {n}", { n: formatNumber(picked.length) }) : t("Accept {n}", { n: formatNumber(complete.length) })}
              </Button>
            ) : null}
          </>
        }
      />
      <ListBar
        text={text}
        onText={setText}
        placeholder={group.type ? t("Search {name}", { name: lower(typePlural(group.type)) }) : t("Search {name}", { name: lower(groupTitle(group)) })}
        picks={picks}
        onPicks={setPicks}
        groups={[
          { id: "from", name: t("From"), options: optionsOf(choices, from, (name) => (choices.find((c) => from(c) === name)?.from?.kind === "person" ? nameOf(name) : name)) },
          { id: "type", name: t("About"), options: optionsOf(choices, typeOf, typePlural) },
          { id: "late", name: t("Due"), options: optionsOf(choices, (c) => (c.late ? "late" : "on_time"), (v) => (v === "late" ? t("Late") : t("On time"))) },
        ]}
      />
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="card list-results">
        <RowsTable
          rows={shown}
          cols={cols}
          rowKey={(c) => c.key}
          rowName={(c) => plain(c.record) || plain(c.title) || c.key}
          open={open?.key}
          onOpen={show}
          picks={approving || files ? { picked: chosen, onPick: setChosen } : undefined}
          held={busy}
          attr="data-choice"
          empty={t("Nothing matches.")}
        />
        {choices.length < group.count ? <div className="table-foot"><span className="quiet small">{t("{n} of {all}", { n: formatNumber(choices.length), all: count })}</span></div> : null}
      </div>
      {declining ? (
        <Dialog open onOpenChange={(o) => (o || busy ? undefined : setDeclining(false))} title={t("Decline {n}", { n: formatNumber(picked.length) })}>
          <WhyBox asks={t("Reason for declining")} send={t("Decline")} busy={busy} onSend={(why) => void decide("decline", why)} onCancel={() => setDeclining(false)} />
        </Dialog>
      ) : null}
      {open ? <DecisionPanel me={me} choice={open} onClose={close} onDecided={() => decided(open.key)} onChanged={onChanged} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}
