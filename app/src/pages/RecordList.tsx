// A list of one type's records. Its columns, conditions and the links it followed are all in the address, so a set can be
// carried anywhere and read again there.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import { IconAffiliate, IconEye, IconFlag, IconArrowRight, IconBookmark, IconColumns3, IconDots, IconDownload, IconLayoutList, IconPin, IconPinnedFilled, IconRobot, IconRoute, IconShare, IconTrash } from "@tabler/icons-react";
import { saved, tool, type KeptList, type Me, type TypeInfo } from "../api";
import { ModelGraph } from "../components/ModelGraph";
import { Moves, watchedOf } from "../components/Moves";
import { WatchDialog } from "../components/Watch";
import { ColumnPicker } from "../components/ColumnPicker";
import { FollowPicker, followHref } from "../components/Follow";
import { KeepList, ShareList, exportRows, stateOf } from "../components/SavedWork";
import { ListFind } from "../components/ListFind";
import { RecordTable } from "../components/RecordTable";
import { usePhone } from "../phone";
import { SetPath } from "../components/SetPath";
import { BottomSheet, Button, Chip, Dialog, Menu, type MenuItem, NoPage, PageHead, Popover, Problem } from "../ui";
import { describe, useLoad } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { formatNumber, label, lower, plural, typePlural } from "../format";
import { t } from "../i18n";
import { columnLabel, fieldsOf, firstColumns, firstSort, linkChoices, listHref, readState, resolve, SIGNALS, stateQuery, type ListState } from "../listquery";
import { Withheld } from "../components/Value";
import { useCounts } from "../components/ExploreFrame";
import { SheetDrop, useSheetDrop } from "../components/SheetDrop";
import { PdfQueue, sorted, usePdfs } from "../components/PdfDrop";
import { LoadingPage } from "../components/Loading";
import { keepColumns, useBare, useKeptColumns } from "../lists";
import { listPage } from "../reads";

type Pop = "columns" | "follow" | "save";

/** What one of the page's tools opens: from the bottom on a phone, and under the head's More otherwise. */
function Tool({ name, open, onOpenChange, children }: { name: string; open: boolean; onOpenChange: (open: boolean) => void; children: ReactNode }) {
  if (usePhone()) return <BottomSheet open={open} onOpenChange={onOpenChange} label={name}>{children}</BottomSheet>;
  return <Popover fromMenu open={open} onOpenChange={onOpenChange} align="end" width={320} trigger={<span className="tool-at" />}>{children}</Popover>;
}

export function RecordList({ me, typeName, onSignedOut }: { me: Me; typeName: string; onSignedOut: () => void }) {
  const search = useSearch();
  // One thing open at a time: Columns, Follow link or Save list. The graph opens in a dialog.
  const [pop, setPop] = useState<Pop>();
  const [graph, setGraph] = useState(false);
  const [sharing, setSharing] = useState(false);
  const [watching, setWatching] = useState(false);
  const phone = usePhone();
  const [problem, setProblem] = useState<string>();
  const [total, setTotal] = useState<number>();
  const counts = useCounts();
  // Counts the records made from the list, so the list is read again after each.
  const [made, setMade] = useState(0);
  // A spreadsheet dropped on a type's list goes into that type, and PDFs are read to become records.
  const [dropped, setDropped] = useState<File[]>();
  const pdfs = usePdfs(typeName, me.kind === "person" && me.catalog.types.some((x) => x.name === typeName && !x.builtin));
  const drop = useSheetDrop((files) => {
    const { pdfs: papers, sheets } = sorted(files);
    if (papers.length) pdfs.add(papers);
    if (sheets.length) setDropped(sheets);
  });
  const type = me.catalog.types.find((t) => t.name === typeName);
  const asked = readState(search);
  const person = me.kind === "person";
  // A kept list opens by its id, and its question comes from Sepia, as this reader may read it. An address that holds
  // only the id shows the list as kept; one that holds more is the list as narrowed since.
  const kept = useLoad<KeptList | undefined>(() => (asked.list !== undefined && person ? saved.open(asked.list) : Promise.resolve(undefined)), [asked.list, person], onSignedOut);
  const onlyTheList = asked.list !== undefined && Object.keys(asked).length === 1;
  const state: ListState = onlyTheList && kept.data?.query && !kept.data.withheld ? { ...stateOf(kept.data.query), list: kept.data.id } : asked;
  // A set carried in, or reached by following a link, is noted for Explore's front page: its question, never its rows.
  const query = type ? stateQuery(me, type, state) : undefined;
  const seenKey = query && (state.from || state.via) && state.list === undefined ? JSON.stringify([query, state.from]) : undefined;
  useEffect(() => {
    if (!seenKey || !person || !query) return;
    const { type: t, filter, via, flagged, text, ids } = query;
    tool("seen", { set: { type: t, filter, via, flagged, text, ids }, from: state.from ?? { space: "explore" } }).catch(() => undefined);
    // Once for each set as it's opened.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [seenKey, person]);
  // Narrowing a kept list further makes a new set: it's no longer the list as kept.
  const go = (next: ListState) => {
    setPop(undefined);
    setGraph(false);
    if (!type) return;
    if (next.columns !== state.columns) keepColumns(type.name, next.columns);
    navigate(listHref(type.name, { ...next, list: undefined }));
  };
  // The columns the address names, or those picked here before, or the type's first ones that hold anything.
  const before = useKeptColumns(typeName);
  const bare = useBare(typeName);
  const [named, mine, empty] = [state.columns?.join("|"), before.join("|"), bare.join("|")];
  const chosen = useMemo(() => {
    const found = named ? named.split("|") : type ? mine.split("|").filter((path) => path === SIGNALS || resolve(me, type, path)) : [];
    return found.length ? found : undefined;
  }, [me, type, named, mine]);
  const columns = useMemo(() => {
    const first = type ? firstColumns(type) : [];
    return chosen ?? first.filter((path) => !empty.split("|").includes(path));
  }, [type, chosen, empty]);
  const show = (next: string[] | undefined) => {
    if (!type) return;
    keepColumns(type.name, next);
    replace(listHref(type.name, { ...state, columns: next, list: undefined }));
  };
  const noSignals = !!type && !chosen?.includes(SIGNALS) && counts !== undefined && !counts.signals.some((s) => s.type === type.name && s.total > 0);

  if (!type || !query) {
    return <NoPage title={t("Nothing here")}>{t("No type called {name}.", { name: typeName })}</NoPage>;
  }
  if (state.list !== undefined && (kept.data?.withheld || kept.problem)) {
    return (
      <NoPage title={kept.data?.withheld ? <Withheld /> : t("This list can't be opened")}>
        {kept.data?.withheld ? t("Shared by {name}. Access restricted.", { name: kept.data.owner }) : kept.problem}
      </NoPage>
    );
  }
  if (onlyTheList && !kept.data?.query) return <LoadingPage path={window.location.pathname} />;

  const list = state.list !== undefined ? kept.data : undefined;
  const opener = (p: Pop) => (open: boolean) => setPop(open ? p : undefined);
  const title = list?.title ?? typePlural(type.name);
  // The trail shows the links followed to get here and where the set was carried in from. For one type on its own, the
  // frame's column already says where.
  const carried = !!state.from && state.from.space !== "explore";
  const trail = Boolean(state.via) || carried;
  const by = list && !list.mine ? t("Shared by {name}", { name: list.owner }) : undefined;
  // Sepia's own types list and narrow like any other, but aren't on the model's graph or kept as lists yet.
  const own = !!type.builtin;
  const exportIt = () => exportRows(type, list ? { list: list.id } : { query: { ...query, fields: fieldsOf(columns) } }, title).catch((error) => setProblem(describe(error)));
  // Under More: on a phone the list's columns, the links to follow from it, then the types around this one, taking the list away
  // as a file, being told when it changes, and deleting a kept list.
  const more: MenuItem[] = [...(phone ? [{ label: t("Columns"), icon: <IconColumns3 size={16} />, onSelect: () => setPop("columns") }] : []), { label: t("Follow link"), icon: <IconRoute size={16} />, onSelect: () => setPop("follow") }, "divider"];
  if (!own) more.push({ label: t("Graph"), icon: <IconAffiliate size={16} />, onSelect: () => setGraph(true) }, { label: t("Export CSV"), icon: <IconDownload size={16} />, onSelect: exportIt });
  // A phone's head has room for the list's name and one button.
  const savable = person && !list && !own;
  if (savable && phone) more.unshift({ label: t("Save list"), icon: <IconBookmark size={16} />, onSelect: () => setPop("save") }, "divider");
  if (state.flagged) more.push({ label: t("Assign agent"), icon: <IconRobot size={16} />, onSelect: () => navigate(`/build/agents/new?handles=${encodeURIComponent(`${type.name}.${state.flagged}`)}`) });
  if (person) more.push({ label: t("Watch"), icon: <IconEye size={16} />, onSelect: () => setWatching(true) });
  if (list?.mine) {
    more.push("divider", { label: t("Delete list"), danger: true, icon: <IconTrash size={16} />, onSelect: () => saved.forget(list.id).then(() => navigate("/explore"), (error) => setProblem(describe(error))) });
  }
  // What narrows the set: the conditions and a signal or the records it was picked from. A phone's Filter counts them.
  const narrowed = (state.rows?.length ?? 0) + (state.cel?.trim() ? 1 : 0) + (state.flagged ? 1 : 0) + (state.ids ? 1 : 0);
  const group = phone ? undefined : state.group;
  const ui = { rows: state.rows?.length ? state.rows : undefined, cel: state.rows?.length ? state.cel : undefined, signals: chosen?.includes(SIGNALS) || undefined, group: state.group };

  const keep = (
    <KeepList
      query={{ ...query, fields: chosen && fieldsOf(chosen), ui: Object.values(ui).some(Boolean) ? ui : undefined }}
      onDone={(done) => {
        setPop(undefined);
        if (done) navigate(listHref(type.name, { ...state, from: undefined, list: done.id }));
      }}
    />
  );

  const picker = <ColumnPicker me={me} type={type} columns={noSignals ? columns.filter((path) => path !== SIGNALS) : columns} onChange={show} onReset={chosen ? () => show(undefined) : undefined} />;

  // How many the type holds in all, as the column counts them, so a narrowed set says what it's out of.
  const all = counts?.types[type.name];
  const counted = total === undefined ? undefined : all !== undefined && all !== total ? t("{n} of {all}", { n: formatNumber(total), all: formatNumber(all) }) : formatNumber(total);

  return (
    <div className={`page explore-list list-page${drop.over && !own ? " import-over" : ""}`} {...(own ? {} : drop.props)}>
      {trail ? <SetPath via={state.via} from={state.from} onSignedOut={onSignedOut} /> : null}
      {/* The head is one row: the list's name and how many it holds, the field that finds and narrows, then what can be
          done to the set. On a phone the field takes the row under it. */}
      <PageHead
        title={list ? title : <span data-said>{title}</span>}
        count={counted || undefined}
        mark={
          <>
            {by ? <span className="page-count explore-by">{by}</span> : null}
            <ListFind
              key={type.name}
              me={me}
              type={type}
              state={state}
              narrowed={narrowed + (group ? 1 : 0)}
              onSearch={(text) => replace(listHref(type.name, { ...readState(new URLSearchParams(window.location.search)), text: text || undefined, list: undefined }))}
              onRows={(rows, cel) => go({ ...state, rows, cel: cel ?? state.cel })}
              onSignedOut={onSignedOut}
              lead={
                <>
                  {state.ids ? (
                    <Chip onRemove={() => go({ ...state, ids: undefined })} removeLabel={t("Remove selection filter")}>
                      {/* Not counted: the address may name a record above whoever opens it, and a count would show it's there. */}
                      {t("Selected records")}
                    </Chip>
                  ) : null}
                  {state.flagged ? (
                    <Chip onRemove={() => go({ ...state, flagged: undefined })} removeLabel={t("Remove signal filter")}>
                      <IconFlag size={12} aria-hidden="true" />{label(state.flagged)}
                    </Chip>
                  ) : null}
                  {group ? (
                    <Chip onRemove={() => go({ ...state, group: undefined })} removeLabel={t("Stop grouping")}>
                      <IconLayoutList size={12} aria-hidden="true" />{t("By {name}", { name: lower(columnLabel(group)) })}
                    </Chip>
                  ) : null}
                </>
              }
            />
          </>
        }
        actions={
          <>
            {savable && !phone ? <Popover open={pop === "save"} onOpenChange={opener("save")} align="end" width={320} trigger={<Button>{t("Save list")}</Button>}>{keep}</Popover> : null}
            {person && list ? (
              <Button icon={list.pinned ? <IconPinnedFilled size={14} /> : <IconPin size={14} />} onClick={() => saved.pin(list.id, !list.pinned).then(kept.reload, (error) => setProblem(describe(error)))}>
                {list.pinned ? t("Pinned to Home") : t("Pin to Home")}
              </Button>
            ) : null}
            {person && list?.mine ? <Button icon={<IconShare size={14} />} onClick={() => setSharing(true)}>{t("Share")}</Button> : null}
            <Moves me={me} target={{ kind: "set", type: type.name, query }} row="flex-row list-moves" watch={false} onActed={() => setMade((n) => n + 1)} />
            {phone ? null : <Popover open={pop === "columns"} onOpenChange={opener("columns")} align="end" width={300} trigger={<Button icon={<IconColumns3 size={16} aria-hidden="true" />} label={t("Columns")} />}>{picker}</Popover>}
            <Menu label={t("More")} items={more} trigger={<Button icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} />} />
            {savable && phone ? <Tool name={t("Save list")} open={pop === "save"} onOpenChange={opener("save")}>{keep}</Tool> : null}
            {phone ? <Tool name={t("Columns")} open={pop === "columns"} onOpenChange={opener("columns")}>{picker}</Tool> : null}
            <Tool name={t("Follow link")} open={pop === "follow"} onOpenChange={opener("follow")}>
              <FollowPicker me={me} type={type} query={query} onSignedOut={onSignedOut} onFollow={() => setPop(undefined)} />
            </Tool>
          </>
        }
      />
      {list?.columns_you_cant_read ? (
        <p className="soft small">{t("{count} hidden (restricted).", { count: plural(list.columns_you_cant_read, t("column"), t("columns")) })}</p>
      ) : null}
      <Problem>{problem}</Problem>

      <PdfQueue pdfs={pdfs} me={me} />

      <RecordTable
        key={type.name}
        me={me}
        type={type}
        columns={chosen ?? firstColumns(type)}
        first={!chosen}
        sorted={firstSort(me, type, columns)}
        keys={[type.name, JSON.stringify(query), made]}
        onSignedOut={onSignedOut}
        load={(args) => listPage(query, args)}
        onTotal={setTotal}
        narrow={{ state, go }}
        noSignals={noSignals}
        fill
      />

      {list?.mine ? (
        <ShareList
          list={list.id}
          title={list.title ?? ""}
          open={sharing}
          onOpenChange={(open) => {
            setSharing(open);
            if (!open) kept.reload();
          }}
        />
      ) : null}
      {watching ? <WatchDialog me={me} watched={watchedOf({ kind: "set", type: type.name, query })} onClose={() => setWatching(false)} /> : null}
      {graph ? (
        <Dialog open={graph} onOpenChange={setGraph} title={t("{name} and what they link to", { name: typePlural(type.name) })} wide>
          <TypeGraph
            me={me}
            type={type}
            actions={(picked) =>
              picked.name === type.name ? null : (
                <>
                  {linkChoices(me, type).filter((l) => l.to === picked.name).map((l) => (
                    <Link key={l.name} className="btn" href={followHref(type, query, { steps: [l], to: l.to ?? "" })} title={l.meaning} onClick={() => setGraph(false)}>
                      <IconArrowRight size={14} aria-hidden="true" />{t("{name} of these", { name: label(l.name) })}
                    </Link>
                  ))}
                  <Link className="btn" href={`/explore/${encodeURIComponent(picked.name)}`} onClick={() => setGraph(false)}>{t("All {name}", { name: lower(typePlural(picked.name)) })}</Link>
                </>
              )
            }
          />
        </Dialog>
      ) : null}
      {dropped ? <SheetDrop files={dropped} into={type.name} onClose={() => { setDropped(undefined); setMade((n) => n + 1); }} /> : null}
    </div>
  );
}

/** One type and the types it links to, with how many records each holds. */
function TypeGraph({ me, type, actions }: { me: Me; type: TypeInfo; actions: (picked: TypeInfo) => ReactNode }) {
  return <ModelGraph me={me} focus={type.name} counts={useCounts()?.types} height={360} actions={actions} />;
}
