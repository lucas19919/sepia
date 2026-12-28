// A list of one type's records. Its columns, conditions and the links it followed are all in the address, so a set can be
// carried anywhere and read again there.

import { useFramed } from "../components/SpaceFrame";
import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { IconAffiliate, IconEye, IconFlag, IconArrowDown, IconArrowRight, IconArrowUp, IconColumns3, IconDots, IconDownload, IconFilter, IconPin, IconPinnedFilled, IconRobot, IconRoute, IconShare, IconTrash } from "@tabler/icons-react";
import { saved, tool, type KeptList, type Me, type TypeInfo } from "../api";
import { ModelGraph } from "../components/ModelGraph";
import { Moves, aboutTarget, watchedOf } from "../components/Moves";
import { WatchDialog } from "../components/Watch";
import { useOnScreen } from "../copilot";
import { ColumnPicker } from "../components/ColumnPicker";
import { useFilters } from "../components/Filters";
import { FollowPicker, followHref } from "../components/Follow";
import { KeepList, ShareList, exportRows, stateOf } from "../components/SavedWork";
import { PhoneRows } from "../components/PhoneRows";
import { usePhone } from "../phone";
import { SetPath } from "../components/SetPath";
import { Spreads } from "../components/Spreads";
import { BottomSheet, Button, Checkbox, Chip, Dialog, EmptyState, Menu, NoPage, PageHead, Popover, SearchField, type MenuItem } from "../ui";
import { describe, useLoad } from "../load";
import { Link, navigate, openSheet, replace, useSearch, useSheet } from "../router";
import { formatNumber, label, plural, recordPath, typeLabel, typePlural, idOf } from "../format";
import { t } from "../i18n";
import { columnLabel, isNumericKind, kindOf, linkChoices, listHref, readState, resolve, stateQuery, type ListState } from "../listquery";
import { Value, Withheld } from "../components/Value";
import { useCounts } from "../components/ExploreFrame";
import { SheetDrop, useSheetDrop } from "../components/SheetDrop";
import { PdfQueue, sorted, usePdfs } from "../components/PdfDrop";
import { plainText, toggled } from "../values";
import { Bone, Loading, LoadingCells, LoadingPage } from "../components/Loading";
import { PAGE, type Reply, listPage } from "../reads";

/** How long a list waits for all its values before it asks for only the stored ones. */
const FIRST_MS = 250;

/** The most rows one `query` gives, so a list showing more reads them in pages this long, side by side. */
const MOST_A_READ = 200;

export type Listed = { object: string; title: unknown; fields: Record<string, unknown> };

/** A row's name, for a screen reader: its record's title, or its id when the title is withheld. */
const rowName = (r: Listed): string => plainText(r.title) || idOf(r.object);

type ShownColumn = { path: string; number: boolean; unit?: string; values?: string[] };

/** One record's row. It's drawn again only when something of its own changes, so picking one or opening its sheet leaves
 * the others alone. `own` is what its cells show in place of their values, and `whole` whether every value is here. */
const Row = memo(function Row({ r, columns, own, whole, picked, open, held, titleOpensPage, onPick, onOpen }: {
  r: Listed;
  columns: ShownColumn[];
  own?: (ReactNode | undefined)[];
  whole: boolean;
  picked: boolean;
  open: boolean;
  held: boolean;
  titleOpensPage?: boolean;
  onPick: (object: string) => void;
  onOpen: (object: string) => void;
}) {
  return (
    <tr
      className={`clickable${picked ? " picked" : ""}${open ? " in-sheet" : ""}`}
      role="row"
      aria-label={rowName(r)}
      aria-current={open ? "true" : undefined}
      tabIndex={0}
      onClick={(e) => {
        // A record link in a cell opens only its own record, so the row doesn't open on top of it.
        // A menu or form a cell opened is drawn elsewhere on the page, and its clicks aren't the row's.
        if (e.target instanceof Node && !e.currentTarget.contains(e.target)) return;
        if (e.target instanceof Element && e.target.closest("a, button")) return;
        onOpen(r.object);
      }}
      onKeyDown={(e) => {
        if ((e.key === "Enter" || e.key === " ") && e.target === e.currentTarget) {
          e.preventDefault();
          onOpen(r.object);
        }
      }}
    >
      <td className="pick" onClick={(e) => e.stopPropagation()}>
        <Checkbox aria-label={t("Select")} checked={picked} disabled={held} onChange={() => onPick(r.object)} />
      </td>
      <td className="title">
        {titleOpensPage ? (
          <Link href={recordPath(r.object)} data-record={r.object}>
            <Value value={r.title} />
          </Link>
        ) : (
          <Value value={r.title} />
        )}
      </td>
      {columns.map(({ path, number, unit, values }, i) => (
        <td key={path} className={number ? "number" : undefined}>
          {own?.[i] ?? (whole || path in r.fields ? <Value value={r.fields[path]} unit={unit} values={values} /> : <Bone of="value" />)}
        </td>
      ))}
    </tr>
  );
});

export function RecordTable({ me, type, columns, load, keys, onSignedOut, sortable = true, sorted, titleOpensPage, counted, cell, onOpen, onTotal, picks, named }: {
  me: Me;
  type: TypeInfo;
  /** CEL fields to show after the title. The type's key properties when not given. */
  columns?: string[];
  load: (args: { fields: string[]; sort?: string; descending?: boolean; limit: number; offset: number }) => Promise<Reply>;
  keys: unknown[];
  onSignedOut: () => void;
  sortable?: boolean;
  /** How the rows are sorted until the person sorts them another way. */
  sorted?: { by: string; descending: boolean };
  /** Each record's title links to its full page, while the rest of its row opens it in the side sheet. */
  titleOpensPage?: boolean;
  /** How the count above the table names the records, one and many. */
  counted?: [string, string];
  /** What a cell shows in place of its value, such as a field changed in place, or nothing to show the value. */
  cell?: (record: Listed, path: string, shown: Listed[]) => ReactNode | undefined;
  /** Opens a record some other way than the side sheet alone, such as a queue, told the order the table is in. */
  onOpen?: (object: string, sort?: { by: string; descending: boolean }) => void;
  /** Told how many records the set holds, for a page that says so in its head; the count above the table then goes. */
  onTotal?: (total: number) => void;
  /** The picked records, when the page holds them and acts on them from its own head instead of the selection bar. */
  picks?: { picked: string[]; onPick: (objects: string[]) => void };
  /** Heads the titles with what the records are, and a linked record's name with its link: Order line, Supplier. */
  named?: boolean;
}) {
  const [sort, setSort] = useState<{ by: string; descending: boolean } | undefined>(sorted);
  const [own, setOwn] = useState<string[]>([]);
  const picked = picks?.picked ?? own;
  const setPicked = picks?.onPick ?? setOwn;
  // Ask in the top bar is about the picked records, when there are any.
  useOnScreen(!picks && picked.length ? aboutTarget({ kind: "set", type: type.name, objects: picked }) : undefined);
  // While an action runs on the picked records, the picks are held: they can't change or be cleared until it's done.
  const [held, setHeld] = useState(false);
  // The record open in the side sheet, which its row shows.
  const inSheet = useSheet();
  const phone = usePhone();
  const [shown, setShown] = useState(PAGE);
  const shownColumns = columns?.length ? columns : type.key_properties;
  const listed = useLoad<Reply>(
    () => {
      const asked = { fields: shownColumns, sort: sort?.by, descending: sort?.descending };
      // One read is given as it came, so its rows are kept and show at once the next time.
      if (shown <= MOST_A_READ) return load({ ...asked, limit: shown, offset: 0 });
      // Past one read's worth, the rows come in pages read side by side, as far as the reader's rows go.
      const offsets = Array.from({ length: Math.ceil(shown / MOST_A_READ) }, (_, i) => i * MOST_A_READ);
      return Promise.all(offsets.map((offset) => load({ ...asked, limit: Math.min(MOST_A_READ, shown - offset), offset }))).then((pages) => {
        const records = pages.flatMap((p) => p.records);
        return { total: pages[0].total, returned: records.length, records };
      });
    },
    [...keys, shownColumns.join("|"), sort?.by, sort?.descending, shown],
    onSignedOut,
    // Rows follow what others change, without a reload.
    { live: { kinds: ["records", "runs"], types: [type.name] } },
  );
  // What's worked out for each row can take a while. The names and stored values come first then, and the rest fills in.
  const stored = shownColumns.filter((path) => !path.includes(".") && resolve(me, type, path)?.kind === "property");
  const waits = !listed.data && listed.loading && shown <= MOST_A_READ && stored.length < shownColumns.length && (!sort || resolve(me, type, sort.by)?.kind === "property");
  const [first, setFirst] = useState<Reply>();
  useEffect(() => {
    if (!waits) return setFirst(undefined);
    let current = true;
    const timer = window.setTimeout(() => {
      load({ fields: stored, sort: sort?.by, descending: sort?.descending, limit: shown, offset: 0 }).then(
        (reply) => current && setFirst(reply),
        () => undefined,
      );
    }, FIRST_MS);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
    // It's the read above, asked again for less.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [waits, ...keys]);
  const rows = listed.data ?? (waits ? first : undefined);
  const numeric = (path: string) => isNumericKind(kindOf(resolve(me, type, path)));
  const sortBy = (path: string) => {
    // What someone wrote, such as a decision's note, can hold what the reader may not read, so it isn't sorted by.
    if (!sortable || resolve(me, type, path)?.written) return;
    setSort((s) => (s?.by === path ? { by: path, descending: !s.descending } : { by: path, descending: numeric(path) }));
  };
  const drawn = useMemo<ShownColumn[]>(
    () => shownColumns.map((path) => ({ path, number: numeric(path), unit: resolve(me, type, path)?.unit, values: resolve(me, type, path)?.values })),
    // The columns by their names, and the model they're of.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [me.catalog, type, shownColumns.join("|")],
  );
  // What a row does, as the table is now, though a row keeps the same functions.
  const now = useRef({ pick: (_: string) => {}, open: (_: string) => {} });
  now.current = {
    pick: (object) => setPicked(toggled(picked, object)),
    open: (object) => (onOpen ? onOpen(object, sort) : openSheet(object)),
  };
  const [does] = useState(() => ({ pick: (object: string) => now.current.pick(object), open: (object: string) => now.current.open(object) }));
  const headOf = (path: string) => {
    const m = resolve(me, type, path);
    const link = named && path.includes(".") ? path.slice(0, path.lastIndexOf(".")) : undefined;
    const to = link ? me.catalog.types.find((x) => x.name === resolve(me, type, link)?.to) : undefined;
    return to && path.endsWith(`.${to.title}`) ? label(link!.split(".").pop()!) : columnLabel(path, m?.unit);
  };
  const arrow = (path: string) =>
    sort?.by === path ? (sort.descending ? <IconArrowDown size={12} aria-hidden="true" /> : <IconArrowUp size={12} aria-hidden="true" />) : null;

  const total = rows?.total;
  useEffect(() => {
    if (total !== undefined) onTotal?.(total);
    // Only when the count changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [total]);
  const isEmpty = rows !== undefined && rows.records.length === 0;
  const manyLabel = counted?.[1] ?? t("records");

  return (
    <>
      {onTotal ? null : (
        <div className="quiet small mb-2 table-count-bar">
          {rows ? plural(rows.total, counted?.[0] ?? t("record"), manyLabel) : "\u00A0"}
        </div>
      )}
      {listed.problem ? <p className="problem">{listed.problem}</p> : null}
      {isEmpty ? (
        <EmptyState data-empty-table={type.name}>{t("No {many} yet.", { many: manyLabel })}</EmptyState>
      ) : phone && !rows && listed.loading ? (
        <Loading as="table" n={8} card />
      ) : phone ? (
        <PhoneRows
          rows={rows?.records ?? []}
          rowKey={(r) => r.object}
          rowName={rowName}
          title={(r) => <Value value={r.title} />}
          values={(r) =>
            shownColumns.map((path) => {
              const m = resolve(me, type, path);
              const v = r.fields[path];
              const kind = kindOf(m);
              // A yes or no is its own name when it's yes, and nothing when it's no.
              if (typeof v === "boolean") return { key: path, label: headOf(path), shown: v ? headOf(path) : null };
              return { key: path, label: headOf(path), number: numeric(path), named: kind === "date" || kind === "timestamp", shown: v === null || v === undefined || v === "" ? null : <Value value={v} unit={m?.unit} values={m?.values} /> };
            })
          }
          picks={{ picked, onPick: setPicked }}
          held={held}
          open={inSheet}
          onOpen={(r) => does.open(r.object)}
          sort={sortable ? { by: sort?.by, descending: sort?.descending, options: [type.title, ...shownColumns].filter((path) => !resolve(me, type, path)?.written).map((path) => ({ key: path, label: path === type.title ? label(type.title) : headOf(path) })), onSort: sortBy } : undefined}
        />
      ) : (
      <div className="table-wrap">
        <table className="table data">
          <thead>
            <tr>
              <th className="pick">
                {rows?.records.length ? (
                  <Checkbox
                    aria-label={t("Select all shown")}
                    disabled={held}
                    checked={rows.records.every((r) => picked.includes(r.object)) ? true : picked.length ? "mixed" : false}
                    onChange={(on) => setPicked(on ? rows.records.map((r) => r.object) : [])}
                  />
                ) : null}
              </th>
              <th className={`title${sortable ? " sortable" : ""}`} onClick={() => sortBy(type.title)}>
                {named ? typeLabel(type.name) : label(type.title)} {arrow(type.title)}
              </th>
              {shownColumns.map((path) => {
                const m = resolve(me, type, path);
                return (
                  <th
                    key={path}
                    data-said
                    className={`${sortable ? "sortable" : ""}${sort?.by === path ? " sorted" : ""}${numeric(path) ? " number" : ""}`}
                    title={m?.meaning}
                    onClick={() => sortBy(path)}
                  >
                    {headOf(path)} {arrow(path)}
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody>
            {!rows && listed.loading ? <LoadingCells picks numbers={shownColumns.map(numeric)} /> : null}
            {rows?.records.map((r) => (
              <Row
                key={r.object}
                r={r}
                columns={drawn}
                own={cell && shownColumns.map((path) => cell(r, path, rows.records))}
                whole={rows === listed.data}
                picked={picked.includes(r.object)}
                open={inSheet === r.object}
                held={held}
                titleOpensPage={titleOpensPage}
                onPick={does.pick}
                onOpen={does.open}
              />
            ))}
          </tbody>
        </table>
      </div>
      )}
      {picked.length > 0 && !picks ? (
        <Moves
          me={me}
          target={{ kind: "set", type: type.name, objects: picked }}
          row="selection-bar"
          lead={
            <>
              <span>{t("{n} selected", { n: picked.length })}</span>
              <span className="grow" />
            </>
          }
          trail={<Button className="quiet-on-dark" disabled={held} onClick={() => setPicked([])}>{t("Clear")}</Button>}
          onActed={() => listed.reload()}
          onRunning={setHeld}
          onClosed={() => setPicked([])}
        />
      ) : null}
      {listed.data && listed.data.total > listed.data.returned ? (
        <div className="table-foot">
          <span className="quiet small">{t("{n} of {all}", { n: formatNumber(listed.data.returned), all: formatNumber(listed.data.total) })}</span>
          <Button onClick={() => setShown(listed.data!.returned + PAGE)} disabled={listed.loading}>
            {t("Show more")}
          </Button>
        </div>
      ) : null}
    </>
  );
}

type Pop = "columns" | "follow" | "save";

/** One of the toolbar's tools and what it opens. On a phone the button is under the page's More, and what it opens comes
 * up from the bottom. */
function Tool({ name, icon, align, open, onOpenChange, children }: { name: string; icon: ReactNode; align?: "end"; open: boolean; onOpenChange: (open: boolean) => void; children: ReactNode }) {
  if (usePhone()) return <BottomSheet open={open} onOpenChange={onOpenChange} label={name}>{children}</BottomSheet>;
  return (
    <Popover open={open} onOpenChange={onOpenChange} align={align} width={320} trigger={<Button className="explore-tool" icon={icon}>{name}</Button>}>
      {children}
    </Popover>
  );
}

/** Whether a list's Filter rail, how its values spread beside its rows, is open: the person's last choice, kept in
 * this browser. */
const RAIL = "sepia.list.spreads";

export function RecordList({ me, typeName, onSignedOut }: { me: Me; typeName: string; onSignedOut: () => void }) {
  const framed = useFramed();
  const search = useSearch();
  // One popover at a time: Columns, Follow link or Save list. The graph opens in a dialog.
  const [pop, setPop] = useState<Pop>();
  const [graph, setGraph] = useState(false);
  const [sharing, setSharing] = useState(false);
  const [watching, setWatching] = useState(false);
  const phone = usePhone();
  const [problem, setProblem] = useState<string>();
  const [rail, setRailOpen] = useState(() => localStorage.getItem(RAIL) === "open");
  const setRail = (open: boolean) => {
    localStorage.setItem(RAIL, open ? "open" : "closed");
    setRailOpen(open);
  };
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
    if (type) navigate(listHref(type.name, { ...next, list: undefined }));
  };
  const filters = useFilters({ me, type: type ?? me.catalog.types[0], rows: state.rows ?? [], cel: state.cel ?? "", onChange: (rows, cel) => go({ ...state, rows, cel }), addLabel: t("Condition") });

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
  const trail = Boolean(state.via) || carried || !framed;
  const by = list && !list.mine ? t("Shared by {name}", { name: list.owner }) : undefined;
  // Sepia's own types list and narrow like any other, but aren't on the model's graph or kept as lists yet.
  const own = !!type.builtin;
  const exportIt = () => exportRows(type, list ? { list: list.id } : { query: { ...query, fields: state.columns } }, title).catch((error) => setProblem(describe(error)));
  // Under More: on a phone the toolbar's own tools, then the types around this one, taking the list away as a file, being
  // told when it changes, and deleting a kept list.
  const more: MenuItem[] = type.builtin ? [] : [{ label: t("Graph"), icon: <IconAffiliate size={15} />, onSelect: () => setGraph(true) }, { label: t("Export CSV"), icon: <IconDownload size={15} />, onSelect: exportIt }];
  if (state.flagged) more.push({ label: t("Assign agent"), icon: <IconRobot size={15} />, onSelect: () => navigate(`/build/agents/new?handles=${encodeURIComponent(`${type.name}.${state.flagged}`)}`) });
  if (person) more.push({ label: t("Watch"), icon: <IconEye size={15} />, onSelect: () => setWatching(true) });
  if (phone) more.unshift({ label: t("Follow link"), icon: <IconRoute size={15} />, onSelect: () => setPop("follow") }, { label: t("Columns"), icon: <IconColumns3 size={15} />, onSelect: () => setPop("columns") }, "divider");
  if (list?.mine) {
    more.push("divider", { label: t("Delete list"), danger: true, icon: <IconTrash size={15} />, onSelect: () => saved.forget(list.id).then(() => navigate("/explore"), (error) => setProblem(describe(error))) });
  }
  // What narrows the set: the conditions and a signal or the records it was picked from. Filter counts them.
  const narrowed = (state.rows?.length ?? 0) + (state.cel?.trim() ? 1 : 0) + (state.flagged ? 1 : 0) + (state.ids ? 1 : 0);

  // How many the type holds in all, as the column counts them, so a narrowed set says what it's out of.
  const all = counts?.types[type.name];
  const counted = total === undefined ? undefined : all !== undefined && all !== total ? t("{n} of {all}", { n: formatNumber(total), all: formatNumber(all) }) : formatNumber(total);

  return (
    <div className={drop.over && !own ? "page explore-list import-over" : "page explore-list"} {...(own ? {} : drop.props)}>
      {trail ? <SetPath type={type.name} via={state.via} from={state.from} root={!framed} onSignedOut={onSignedOut} /> : null}
      {/* The head is one row: the list's name and how many it holds, then what can be done to the set. */}
      <PageHead
        title={list ? title : <span data-said>{title}</span>}
        count={counted || undefined}
        mark={by ? <span className="page-count explore-by">{by}</span> : null}
        actions={
          <>
            {person && !list && !own ? (
              <Popover
                open={pop === "save"}
                onOpenChange={opener("save")}
                align="end"
                width={320}
                trigger={<Button>{t("Save list")}</Button>}
              >
                <KeepList
                  query={{ ...query, fields: state.columns, ui: state.rows?.length ? { rows: state.rows, cel: state.cel } : undefined }}
                  onDone={(done) => {
                    setPop(undefined);
                    if (done) navigate(listHref(type.name, { ...state, from: undefined, list: done.id }));
                  }}
                />
              </Popover>
            ) : null}
            {person && list ? (
              <Button icon={list.pinned ? <IconPinnedFilled size={14} /> : <IconPin size={14} />} onClick={() => saved.pin(list.id, !list.pinned).then(kept.reload, (error) => setProblem(describe(error)))}>
                {list.pinned ? t("Pinned to Home") : t("Pin to Home")}
              </Button>
            ) : null}
            {person && list?.mine ? <Button icon={<IconShare size={14} />} onClick={() => setSharing(true)}>{t("Share")}</Button> : null}
            <Moves me={me} target={{ kind: "set", type: type.name, query }} row="flex-row list-moves" watch={false} onActed={() => setMade((n) => n + 1)} />
            {more.length ? <Menu label={t("More")} items={more} trigger={<Button icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} />} /> : null}
          </>
        }
      />
      {list?.columns_you_cant_read ? (
        <p className="soft small">{t("{count} hidden (restricted).", { count: plural(list.columns_you_cant_read, t("column"), t("columns")) })}</p>
      ) : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}

      {/* One row that never wraps: finding, narrowing and following on the left, the conditions as chips, and the
          columns at its end. */}
      <div className="explore-bar">
        <ListSearch key={type.name} type={type} value={state.text ?? ""} onSearch={(text) => replace(listHref(type.name, { ...readState(new URLSearchParams(window.location.search)), text: text || undefined, list: undefined }))} />
        <Button className="explore-tool" aria-pressed={rail} aria-label={t("Filter")} title={t("How values spread")} onClick={() => setRail(!rail)}>
          <IconFilter size={14} aria-hidden="true" />
          <span className="explore-tool-label">{t("Filter")}</span>
          {narrowed ? <span className="explore-badge num" aria-hidden="true">{narrowed}</span> : null}
        </Button>
        <Tool name={t("Follow link")} icon={<IconRoute size={14} aria-hidden="true" />} open={pop === "follow"} onOpenChange={opener("follow")}>
          <FollowPicker me={me} type={type} query={query} onSignedOut={onSignedOut} onFollow={() => setPop(undefined)} />
        </Tool>
        <div className="explore-chips list-filters">
          {state.ids ? (
            <Chip onRemove={() => go({ ...state, ids: undefined })} removeLabel={t("Remove selection filter")}>
              {/* Not counted: the address may name a record above whoever opens it, and a count would show it's there. */}
              {t("Selected records")}
            </Chip>
          ) : null}
          {state.flagged ? (
            <Chip onRemove={() => go({ ...state, flagged: undefined })} removeLabel={t("Remove signal filter")}>
              <IconFlag size={13} aria-hidden="true" />{t("Signal: {name}", { name: label(state.flagged).toLowerCase() })}
            </Chip>
          ) : null}
          {filters.chips}
          {filters.clear}
        </div>
        <Tool name={t("Columns")} icon={<IconColumns3 size={14} aria-hidden="true" />} align="end" open={pop === "columns"} onOpenChange={opener("columns")}>
          <ColumnPicker me={me} type={type} columns={state.columns ?? type.key_properties} onCancel={() => setPop(undefined)} onApply={(columns) => go({ ...state, columns })} />
        </Tool>
      </div>

      <PdfQueue pdfs={pdfs} me={me} />

      <div className={`explore-body${rail ? " open" : ""}`}>
        {rail ? (
          <aside className="card explore-rail" aria-label={t("How values spread")}>
            <div className="explore-rail-head">
              <h2>{t("How values spread")}</h2>
              {filters.adder}
            </div>
            <Spreads me={me} type={type} state={state} onRows={(rows) => go({ ...state, rows })} onSignedOut={onSignedOut} rail />
          </aside>
        ) : null}
        <div className="card list-results">
          <RecordTable me={me} type={type} columns={state.columns} keys={[type.name, JSON.stringify(query), made]} onSignedOut={onSignedOut} load={(args) => listPage(query, args)} onTotal={setTotal} />
        </div>
      </div>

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
                  <Link className="btn" href={`/explore/${encodeURIComponent(picked.name)}`} onClick={() => setGraph(false)}>{t("All {name}", { name: typePlural(picked.name).toLowerCase() })}</Link>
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

/** Finds records of a type by the words in their title, key properties or identifiers, as the person types. */
export function ListSearch({ type, value, onSearch }: { type: TypeInfo; value: string; onSearch: (text: string) => void }) {
  const [typed, setTyped] = useState(value);
  useEffect(() => {
    if (typed === value) return;
    const wait = window.setTimeout(() => onSearch(typed.trim()), 300);
    return () => window.clearTimeout(wait);
    // Only when the typing changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [typed]);
  return <SearchField value={typed} onChange={setTyped} placeholder={t("Search {name}", { name: typePlural(type.name).toLowerCase() })} />;
}
