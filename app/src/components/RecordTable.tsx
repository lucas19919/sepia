// The table every list of records is shown in. Its rows are close together and its values drawn to be compared, and with
// `narrow` it also works on the set it lists: each head opens what its column holds, the line at the foot says what each
// column comes to, and the rows fall into groups. On a phone it's a list, a record a row.

import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from "react";
import * as RadixMenu from "@radix-ui/react-dropdown-menu";
import { IconArrowDown, IconArrowUp, IconBolt, IconChevronRight, IconCopy, IconExternalLink, IconFilter } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { useOnScreen } from "../copilot";
import { formatMoney, formatNumber, idOf, label, monthWords, plural, recordPath, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { firstColumns, monthRange, onlyPick, resolve, shownFields, SIGNALS, stateQuery, within, type Pick } from "../listquery";
import { keepBare, ROW_HEIGHT, useBare, useDensity } from "../lists";
import { useLoad } from "../load";
import { usePhone } from "../phone";
import { PAGE, type Reply } from "../reads";
import { closeSheet, Link, openSheet, swapSheet, useSheet } from "../router";
import { Button, Checkbox, Dialog, EmptyState, Menu, Problem, useToast } from "../ui";
import { amountOf, isWithheld, plainText, toggled } from "../values";
import { ActionForm, outcomeText } from "./Actions";
import { HeadMenu, type Narrow, type Sort } from "./HeadMenu";
import { Bone, Loading } from "./Loading";
import { aboutTarget, Moves } from "./Moves";
import { PhoneRows } from "./PhoneRows";
import { barredOf, Cell, columnOf, Comes, FIGURES, figRoom, figureOf, firstFigure, fitting, GroupCell, groupWords, numberWords, repeats, roomOf, saysOfGroups, scalesOf, shadesOf, shareOf, wordsOf, type Column, type Drawn, type Figure, type Room, type Scale, type Signal, type Total } from "./TableCells";
import { Value, Withheld } from "./Value";

export type Listed = { object: string; title: unknown; fields: Record<string, unknown>; signals?: Signal[] };

/** What a table asks for, a page at a time. `signals` brings each record's open signals with it. */
export type Asked = { fields: string[]; sort?: string; descending?: boolean; limit: number; offset: number; signals?: boolean };

/** How long a list waits for all its values before it asks for only the stored ones. */
const FIRST_MS = 250;
/** The most rows one `query` gives, so a list showing more reads them in pages this long, side by side. */
const MOST_A_READ = 200;
/** How many rows at a time come and go as the list scrolls. */
const STEP = 20;
/** The most groups a list falls into, and how many rows one shows as it opens. */
const MOST_GROUPS = 200;
const OPENED = 6;
/** The room for a row's checkbox, as system.css has it in --pick-w. */
const PICKS = 24;

/** A row's name, for a screen reader: its record's title, or its id when the title is withheld. */
const rowName = (r: Listed): string => plainText(r.title) || idOf(r.object);

/** A row's value for a column. A linked record's comes with its name. */
function valueOf(r: Listed, col: Column): unknown {
  if (col.kind === "signals") return r.signals;
  const value = r.fields[col.path];
  return col.name && typeof value === "string" && col.name in r.fields ? { object: value, title: r.fields[col.name] } : value;
}

/** Columns that took too long to add up in this visit, by their type and name, so they aren't asked for again. */
const SLOW = new Set<string>();
/** The room a list's columns took, the name's first, and which of them keep some for bars. It's kept by its type and
 * columns, so a list opens with them where they were. */
type Rooms = { all: Room[]; barred: string[] };
const ROOM = new Map<string, Rooms>();

/** What each column is summed up by, where someone picked another than its first, kept in this browser. */
const FIGURE = "sepia.list.figures";
const pickedFigures = (): Record<string, Figure> => {
  try {
    return JSON.parse(localStorage.getItem(FIGURE) ?? "{}") as Record<string, Figure>;
  } catch {
    return {};
  }
};

type Totals = { total: number; columns: Record<string, Total>; signals?: Signal[] };
type Grouped = Totals & { groups: Group[]; groups_total: number };
type Group = { value: unknown; title?: unknown; count: number; columns: Record<string, Total>; signals?: Signal[] };

/** The cells dragged over: a column, and the rows from one to another. */
type Dragged = { path: string; from: number; to: number };

/** One record's row. It's drawn again only when something of its own changes, so picking one or opening its sheet leaves
 * the others alone. `own` is what its cells show in place of their values, `whole` whether every value is here, and
 * `same` the columns whose value the row above has too. */
const Row = memo(function Row({ r, at, columns, drawn, own, whole, over, same, on, picked, open, held, titleOpensPage, onPick, onOpen }: {
  r: Listed;
  at: number;
  columns: Column[];
  drawn: Record<string, Drawn>;
  own?: (ReactNode | undefined)[];
  whole: boolean;
  /** Its name takes the room of its group's count too. */
  over?: boolean;
  same: string;
  on?: string;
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
      data-at={at}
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
      <td className="title" colSpan={over ? 2 : undefined} title={plainText(r.title) || undefined}>
        {titleOpensPage ? <Link href={recordPath(r.object)} data-record={r.object}><Value value={r.title} /></Link> : <Value value={r.title} />}
      </td>
      {columns.map((col, i) =>
        own?.[i] ? (
          <td key={col.path} className={col.end ? "n own" : "own"}>{own[i]}</td>
        ) : (
          <Cell key={col.path} col={col} value={valueOf(r, col)} same={same[i] === "1"} drawn={drawn[col.path]!} on={on === col.path} waiting={whole || col.kind === "signals" || col.path in r.fields ? undefined : <Bone of="value" />} />
        ),
      )}
    </tr>
  );
});

/** Which of a row's values the row above has too, a mark for each column. A signal most rows have is as quiet. */
function sameAs(columns: Column[], r: Listed, above: Listed | undefined, common: string | undefined): string {
  return columns
    .map((col) => {
      const v = valueOf(r, col);
      if (col.kind === "signals") return common !== undefined && (v as Signal[] | undefined)?.[0]?.rule === common ? "1" : "0";
      const is = repeats(col, v);
      return is !== undefined && above && repeats(col, valueOf(above, col)) === is ? "1" : "0";
    })
    .join("");
}

/** The signal most of the rows have as their worst, if there's one. */
function commonSignal(rows: Listed[]): string | undefined {
  const counts = new Map<string, number>();
  for (const r of rows) if (r.signals?.[0]) counts.set(r.signals[0].rule, (counts.get(r.signals[0].rule) ?? 0) + 1);
  return [...counts].find(([, n]) => n > rows.length / 2)?.[0];
}

/** The columns kept with the records, when some of a list's others are worked out for each row, which can take a while.
 * Nothing when all are, or when the list is sorted by one that's worked out, so every row has to be anyway. */
function quickOf(me: Me, type: TypeInfo, cols: Column[], sort: Sort | undefined): string[] | undefined {
  const asked = cols.filter((c) => c.kind !== "signals");
  if (asked.every((c) => c.stored) || (sort && resolve(me, type, sort.by)?.kind !== "property")) return undefined;
  return asked.filter((c) => c.stored).flatMap((c) => (c.name ? [c.path, c.name] : [c.path]));
}

/** Rows with only their quick columns, asked for when the whole of them takes longer than a moment. The rest fills in. */
function useFirst(waits: boolean, key: string, load: () => Promise<Reply>): Reply | undefined {
  const [first, setFirst] = useState<{ key: string; reply: Reply }>();
  useEffect(() => {
    if (!waits) return undefined;
    let current = true;
    const timer = window.setTimeout(() => {
      load().then(
        (reply) => current && setFirst({ key, reply }),
        () => undefined,
      );
    }, FIRST_MS);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
    // The key says what's asked.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [waits, key]);
  return waits && first?.key === key ? first.reply : undefined;
}

type AskedTotals = Record<string, unknown> & { type?: string; sort?: string };

/** Adds up one column that's worked out for each record, on its own, so a slow one holds up none of the others. */
function Worked({ type, path, asked, onFound, onSignedOut }: { type: TypeInfo; path: string; asked: AskedTotals; onFound: (path: string, found: Grouped) => void; onSignedOut: () => void }) {
  const query = { ...asked, columns: asked.sort && asked.sort !== path ? [asked.sort, path] : [path] };
  const { data } = useLoad<Grouped>(() => tool("totals", query), [JSON.stringify(query)], onSignedOut, { live: { kinds: ["records", "runs"], types: [type.name] } });
  useLayoutEffect(() => {
    if (!data) return;
    if (data.columns[path]?.too_slow) SLOW.add(`${type.name}.${path}`);
    onFound(path, data);
  }, [data, path, type.name, onFound]);
  return null;
}

/** Whether a column tells no group from another, as each of a group's rows has its own of it. */
const silent = (col: Column, groups: Group[]): boolean =>
  !saysOfGroups(col) && groups.length > 0 && groups.every((g) => (g.columns[col.path]?.different ?? 0) >= g.count);

/** What a set's columns come to: those kept with the records in one question, then each worked-out one as it's ready.
 * `workers` ask for those, so the table has them somewhere in it. */
function useTotals(on: boolean, type: TypeInfo, columns: Column[], asked: AskedTotals, onSignedOut: () => void): { stored?: Totals; all: Record<string, Total>; groups?: Grouped; workers: ReactNode } {
  const known = columns.filter((c) => c.kind !== "signals" && !c.written);
  const stored = known.filter((c) => c.stored).map((c) => c.path);
  const signals = columns.some((c) => c.kind === "signals") || undefined;
  const first = useLoad<Grouped | undefined>(
    () => (on ? tool("totals", { ...asked, columns: stored, signals }) : Promise.resolve(undefined)),
    [on, JSON.stringify(asked), stored.join("|"), signals],
    onSignedOut,
    { live: { kinds: ["records", "runs"], types: [type.name] } },
  );
  const [worked, setWorked] = useState<Record<string, Grouped>>({});
  const [found] = useState(() => (path: string, reply: Grouped) => setWorked((w) => ({ ...w, [path]: reply })));
  const workers = on && first.data ? known.filter((c) => !c.stored && !SLOW.has(`${type.name}.${c.path}`)).map((c) => <Worked key={c.path} type={type} path={c.path} asked={asked} onFound={found} onSignedOut={onSignedOut} />) : null;
  const totals = useMemo(() => {
    const all: Record<string, Total> = { ...first.data?.columns };
    const later = new Map<string, Record<string, Total>>();
    for (const [path, reply] of Object.entries(worked)) {
      all[path] = reply.columns[path] ?? null;
      for (const g of reply.groups ?? []) later.set(JSON.stringify(g.value), { ...later.get(JSON.stringify(g.value)), [path]: g.columns[path] ?? null });
    }
    const groups = first.data?.groups ? { ...first.data, groups: first.data.groups.map((g) => ({ ...g, columns: { ...g.columns, ...later.get(JSON.stringify(g.value)) } })) } : undefined;
    return { stored: first.data, all, groups };
  }, [first.data, worked]);
  return { ...totals, workers };
}

export function RecordTable({ me, type, columns, load, keys, onSignedOut, sortable = true, sorted, titleOpensPage, counted, cell, onOpen, onTotal, picks, named, narrow, fill, noSignals, first: firstOnes }: {
  me: Me;
  type: TypeInfo;
  /** What to show after the title: CEL fields, and `SIGNALS`. The type's first columns when not given. */
  columns?: string[];
  load: (args: Asked) => Promise<Reply>;
  keys: unknown[];
  onSignedOut: () => void;
  sortable?: boolean;
  /** How the rows are sorted until the person sorts them another way. */
  sorted?: Sort;
  /** Each record's title links to its full page, while the rest of its row opens it in the side sheet. */
  titleOpensPage?: boolean;
  /** How the count above the table names the records, one and many. */
  counted?: [string, string];
  /** What a cell shows in place of its value, such as a field changed in place, or nothing to show the value. */
  cell?: (record: Listed, path: string, shown: Listed[]) => ReactNode | undefined;
  /** Opens a record some other way than the side sheet alone, such as a queue, told the order the table is in. */
  onOpen?: (object: string, sort?: Sort) => void;
  /** Told how many records the set holds, for a page that says so in its head; the count above the table then goes. */
  onTotal?: (total: number) => void;
  /** The picked records, when the page holds them and acts on them from its own head instead of the selection bar. */
  picks?: { picked: string[]; onPick: (objects: string[]) => void };
  /** Heads the titles with what the records are, and a linked record's name with its link: Order line, Supplier. */
  named?: boolean;
  /** The set as the page keeps it, and how to change it, which is what the heads, the foot and the groups work on. */
  narrow?: Narrow;
  /** It takes the page's height and scrolls inside it, reading more as it goes, instead of offering Show more. */
  fill?: boolean;
  /** None of the type's records has a signal, so a column for them would be empty. */
  noSignals?: boolean;
  /** Nobody picked the columns, so those that no record of the type fills are left out. */
  first?: boolean;
}) {
  const [sort, setSort] = useState<Sort | undefined>(sorted);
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
  const density = useDensity();
  const ROW = ROW_HEIGHT[density];
  const page = fill && !phone ? 2 * PAGE : PAGE;
  const [shown, setShown] = useState(page);
  const shownColumns = columns?.length ? columns : firstColumns(type).filter((path) => narrow || path !== SIGNALS);
  const columnKey = shownColumns.join("|");
  // What a list is grouped by names its groups, so it has no column of its own.
  const grouping = narrow && !phone ? narrow.state.group : undefined;
  const cols = useMemo<Column[]>(
    () => {
      const all = shownColumns.filter((path) => (path !== SIGNALS || !noSignals) && path !== grouping).map((path) => columnOf(me, type, path, named));
      // Beside the groups' names stands what's said of them. What only an opened group's own rows have comes after.
      const told = (c: Column) => saysOfGroups(c) && !SLOW.has(`${type.name}.${c.path}`);
      return grouping ? [...all.filter(told), ...all.filter((c) => !told(c))] : all;
    },
    // The columns by their names, and the model they're of.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [me.catalog, type, columnKey, named, noSignals, grouping],
  );
  const fields = shownFields(me, type, shownColumns);
  const signals = shownColumns.includes(SIGNALS) || undefined;
  const group = grouping ? columnOf(me, type, grouping, named) : undefined;

  // What's been read, so scrolling on reads only what comes after it. Anything else reads every row again.
  const ask = JSON.stringify([...keys, columnKey, sort]);
  const have = useRef<{ ask: string; shown: number; records: Listed[] }>({ ask: "", shown: 0, records: [] });
  const listed = useLoad<Reply | undefined>(
    () => {
      if (group) return Promise.resolve(undefined);
      const asked = { fields, sort: sort?.by, descending: sort?.descending, signals };
      // One read is given as it came, so its rows are kept and show at once the next time.
      if (shown <= page) return load({ ...asked, limit: page, offset: 0 });
      const kept = have.current.ask === ask && shown > have.current.shown ? have.current.records : [];
      const offsets = Array.from({ length: Math.ceil((shown - kept.length) / MOST_A_READ) }, (_, i) => kept.length + i * MOST_A_READ);
      return Promise.all(offsets.map((offset) => load({ ...asked, limit: Math.min(MOST_A_READ, shown - offset), offset }))).then((pages) => {
        const records = [...kept, ...pages.flatMap((p) => p.records)];
        return { total: pages[0]!.total, returned: records.length, records };
      });
    },
    [ask, shown, group?.path],
    onSignedOut,
    // Rows follow what others change, without a reload.
    { live: { kinds: ["records", "runs"], types: [type.name] } },
  );
  useEffect(() => {
    if (listed.data && !listed.loading) have.current = { ask, shown, records: listed.data.records };
  }, [listed.data, listed.loading, ask, shown]);
  const quick = quickOf(me, type, cols, sort);
  const first = useFirst(!!quick && !group && !listed.data && listed.loading && shown <= MOST_A_READ, ask, () => load({ fields: quick!, sort: sort?.by, descending: sort?.descending, limit: shown, offset: 0, signals }));
  const rows = listed.data ?? first;

  // What the set's columns come to, and its groups where it falls into some.
  const query = narrow ? stateQuery(me, type, narrow.state) : undefined;
  const adds = !!narrow && !phone && !type.builtin;
  const totals = useTotals(adds, type, cols, { ...query }, onSignedOut);
  // Which columns nothing is in is seen on the whole type, and remembered for the next time its list is opened.
  const bare = useBare(type.name);
  const whole = !!firstOnes && !!query && Object.keys(query).every((key) => key === "type" || query[key as keyof typeof query] === undefined);
  const none = whole && totals.stored?.total ? cols.filter((c) => totals.stored!.columns[c.path]?.empty === totals.stored!.total).map((c) => c.path).join("|") : undefined;
  useEffect(() => {
    if (none !== undefined) keepBare(type.name, none ? none.split("|") : []);
  }, [none, type.name]);
  const money = cols.find((c) => c.stored && c.kind === "money")?.path;
  // Groups go by what the list is sorted by, where that's kept with the records, or by what they're worth, or how many.
  const groupSort = group && group.kind !== "date" ? (sort && cols.some((c) => c.path === sort.by && c.stored && (c.kind === "money" || c.kind === "number")) ? sort.by : money) : undefined;
  const grouped = useTotals(!!group && !!query, type, cols, { ...query, by: group?.path, sort: groupSort, limit: MOST_GROUPS }, onSignedOut);

  const [figures, setFigures] = useState(pickedFigures);
  const figureFor = (col: Column): Figure => figures[`${type.name}.${col.path}`] ?? firstFigure(col);
  const pickFigure = (col: Column, figure: Figure) => {
    const next = { ...figures, [`${type.name}.${col.path}`]: figure };
    localStorage.setItem(FIGURE, JSON.stringify(next));
    setFigures(next);
  };

  // The columns share the table's width by what they show. It's measured once, on the first rows, and kept.
  const room = useMemo<Rooms>(() => {
    const key = [density, type.name, grouping ?? "", ...cols.map((c) => c.path)].join("|");
    const known = ROOM.get(key);
    if (known) return known;
    const sample = rows?.records.slice(0, PAGE) ?? [];
    const names = grouped.groups?.groups.slice(0, PAGE).map((g) => plainText(g.title ?? g.value));
    const barred = adds ? barredOf(cols, sample) : [];
    // Letters are as wide as the rows are tall enough for.
    const wide = density === "compact" ? 1 : 13 / 12;
    const all = [
      roomOf(undefined, label(type.title), names ?? sample.map((r) => plainText(r.title)), false),
      ...(grouping ? [roomOf(undefined, typePlural(type.name), [], false)] : []),
      ...cols.map((col) => roomOf(col, col.head, sample.map((r) => wordsOf(col, valueOf(r, col))), barred.includes(col.path))),
    ];
    const found = { all: all.map((r) => ({ ...r, need: Math.round(r.need * wide), least: Math.round(r.least * wide) })), barred };
    if (names?.length || (sample.length && listed.data)) ROOM.set(key, found);
    return found;
  }, [cols, rows, listed.data, grouped.groups, grouping, type, adds, density]);

  // How each column's values are drawn, which waits for what the whole set comes to: the bars then grow to their size.
  const large = useRef(new Map<string, boolean>());
  const drawn = useMemo<Record<string, Drawn>>(() => {
    const scales = scalesOf(cols, totals.all, room.barred);
    return Object.fromEntries(
      cols.map((col) => {
        const key = `${type.name}.${col.path}`;
        const of = totals.all[col.path];
        if (col.kind === "money" && (rows?.records.some((r) => Math.abs(amountOf(r.fields[col.path]) ?? 0) >= 1000) || Math.abs(Number(of?.max ?? 0)) >= 1000)) large.current.set(key, true);
        const exact = !large.current.get(key);
        const scale = scales[col.path];
        const fig = scale ? figRoom([of?.max, of?.min].map((n) => numberWords(Number(n ?? 0), of?.currency ?? undefined, exact))) : undefined;
        return [col.path, { scale, fig, shades: shadesOf(of), exact }];
      }),
    );
  }, [cols, totals.all, rows, type.name, room.barred]);

  // Bars grow in once, and not again as rows scroll into sight.
  const [grown, setGrown] = useState(false);
  const barred = Object.values(drawn).some((d) => d.scale);
  useEffect(() => {
    if (!barred) return;
    const over = window.setTimeout(() => setGrown(true), 400);
    return () => window.clearTimeout(over);
  }, [barred]);

  const sortBy = (path: string, end: boolean) => {
    // What someone wrote, such as a decision's note, can hold what the reader may not read, so it isn't sorted by.
    if (!sortable || resolve(me, type, path)?.written || path === SIGNALS) return;
    setSort((s) => (s?.by === path ? { by: path, descending: !s.descending } : { by: path, descending: end }));
  };
  // What a row does, as the table is now, though a row keeps the same functions.
  const now = useRef({ pick: (_: string) => undefined as void, open: (_: string) => undefined as void });
  now.current = {
    pick: (object) => setPicked(toggled(picked, object)),
    // The open record's row closes it again. With one open, another takes its place.
    open: (object) => {
      if (inSheet === object) closeSheet();
      else if (onOpen) onOpen(object, sort);
      else if (inSheet) swapSheet(object);
      else openSheet(object);
    },
  };
  const [does] = useState(() => ({ pick: (object: string) => now.current.pick(object), open: (object: string) => now.current.open(object) }));

  const total = group ? grouped.groups?.total : rows?.total;
  useEffect(() => {
    if (total !== undefined) onTotal?.(total);
    // Only when the count changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [total]);

  // The columns are shared out over the room there is, again when it changes, as a record opens beside the list.
  const [across, setAcross] = useState(0);
  useLayoutEffect(() => {
    const box = grid.current;
    if (!box) return undefined;
    const measure = () => setAcross(box.clientWidth);
    measure();
    const sized = new ResizeObserver(measure);
    sized.observe(box);
    return () => sized.disconnect();
  }, [phone, total === 0]);

  // The rows in sight, and some either side of them. The rest are only the room they take.
  const grid = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState(0);
  const records = rows?.records ?? [];
  const windowed = !!fill && !group && records.length > 6 * STEP;
  const from = windowed ? Math.max(0, (at - 1) * STEP) : 0;
  const to = windowed ? Math.min(records.length, (at + 2) * STEP + Math.ceil((grid.current?.clientHeight ?? 900) / ROW)) : records.length;
  const more = !!listed.data && listed.data.total > listed.data.returned;
  const scrolled = () => {
    const box = grid.current;
    if (!box || !fill || group) return;
    const next = Math.floor(box.scrollTop / ROW / STEP);
    if (next !== at) setAt(next);
    if (more && !listed.loading && box.scrollTop + box.clientHeight > box.scrollHeight - 40 * ROW) setShown(listed.data!.returned + MOST_A_READ);
  };
  // Another set starts at its top, with as few rows as at first.
  const setKey = JSON.stringify([...keys, sort, group?.path]);
  const before = useRef(setKey);
  useLayoutEffect(() => {
    if (before.current === setKey) return;
    before.current = setKey;
    setShown(page);
    setAt(0);
    if (grid.current) grid.current.scrollTop = 0;
  }, [setKey, page]);

  // With a record open beside the list, the arrow keys go on to the next one.
  const step = useRef((_: number) => false);
  step.current = (by) => {
    const i = records.findIndex((r) => r.object === inSheet);
    const next = i < 0 ? undefined : records[i + by];
    if (!next) return i >= 0;
    swapSheet(next.object);
    const box = grid.current;
    if (box && fill) {
      const top = (i + by) * ROW;
      if (top < box.scrollTop) box.scrollTop = top;
      else if (top + 4 * ROW > box.scrollTop + box.clientHeight) box.scrollTop = top + 4 * ROW - box.clientHeight;
    }
    return true;
  };
  useEffect(() => {
    if (!inSheet || phone) return;
    const key = (e: KeyboardEvent) => {
      if ((e.key !== "ArrowDown" && e.key !== "ArrowUp") || e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
      if (e.target instanceof Element && e.target.closest("input, textarea, select, [contenteditable], [role=menu], [role=listbox], .ui-dialog")) return;
      if (step.current(e.key === "ArrowDown" ? 1 : -1)) e.preventDefault();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [inSheet, phone]);

  // Numbers dragged over are added up at the foot until something else is clicked.
  const [dragged, setDragged] = useState<Dragged>();
  const drag = useRef<{ from?: Dragged; moved: boolean }>({ moved: false });
  const cellAt = (e: MouseEvent): { path: string; at: number } | undefined => {
    const td = e.target instanceof Element ? e.target.closest<HTMLTableCellElement>("td[data-n]") : null;
    const tr = td?.closest<HTMLTableRowElement>("tr[data-at]");
    return td && tr ? { path: cols[td.cellIndex - 2]!.path, at: Number(tr.dataset.at) } : undefined;
  };
  const down = (e: MouseEvent) => {
    if (e.button !== 0) return;
    const found = !group ? cellAt(e) : undefined;
    // The click that lets go of what was dragged over does nothing else.
    drag.current = { from: found && { path: found.path, from: found.at, to: found.at }, moved: !!dragged };
    if (dragged) setDragged(undefined);
  };
  const move = (e: MouseEvent) => {
    const start = drag.current.from;
    if (!start || e.buttons !== 1) return;
    const over = cellAt(e);
    if (!over || over.path !== start.path || (over.at === start.from && !drag.current.moved)) return;
    drag.current.moved = true;
    window.getSelection()?.removeAllRanges();
    setDragged({ path: start.path, from: Math.min(start.from, over.at), to: Math.max(start.from, over.at) });
  };
  const clicked = (e: MouseEvent) => {
    if (!drag.current.moved) return;
    drag.current.moved = false;
    e.stopPropagation();
  };

  const [asked, setAsked] = useState<{ x: number; y: number; r: Listed; col?: Column }>();
  const [acting, setActing] = useState<{ object: string; action: string }>();
  const toast = useToast();
  const menuAt = (e: MouseEvent) => {
    const td = e.target instanceof Element ? e.target.closest<HTMLTableCellElement>("td") : null;
    const r = records[Number(td?.closest<HTMLTableRowElement>("tr[data-at]")?.dataset.at ?? NaN)];
    if (!td || !r) return;
    e.preventDefault();
    setAsked({ x: e.clientX, y: e.clientY, r, col: cols[td.cellIndex - 2] });
  };

  const isEmpty = total === 0;
  const narrowed = !!query && [query.filter, query.flagged, query.text, query.ids, query.via].some(Boolean);
  const manyLabel = counted?.[1] ?? t("records");
  const common = useMemo(() => commonSignal(rows?.records ?? []), [rows]);
  const titled: Column = { path: type.title, kind: "text", head: named || /^(label|title)$/.test(type.title) ? typeLabel(type.name) : label(type.title), whole: false, end: false, stored: true, written: false };
  const hide = narrow && !narrow.fixed && ((path: string) => narrow.go({ ...narrow.state, columns: shownColumns.filter((p) => p !== path && !(firstOnes && bare.includes(p))), group: narrow.state.group === path ? undefined : narrow.state.group }));
  // With a record open beside the list, only the columns that fit are drawn. The record has the rest.
  const leads = group ? 2 : 1;
  const inside = Math.max(0, across - PICKS);
  // Of groups, only the columns that say something about at least one of them are.
  const said = cols.filter((c) => !(firstOnes && bare.includes(c.path)) && !(group && (silent(c, grouped.groups?.groups ?? []) || SLOW.has(`${type.name}.${c.path}`))));
  const rooms = [...room.all.slice(0, leads), ...said.map((c) => room.all[leads + cols.indexOf(c)]!)];
  const seen = inSheet && fill && across ? said.slice(0, Math.max(1, fitting(rooms, inside) - leads)) : said;
  const shares = shareOf(rooms.slice(0, leads + seen.length), inside);
  const colgroup = (
    <colgroup>
      <col className="pick" />
      {shares.map((w, i) => <col key={i ? (seen[i - leads]?.path ?? "count") : "title"} style={{ width: w }} />)}
    </colgroup>
  );
  const head = (col: Column, title?: boolean) => {
    // Groups are in the order of what they come to, and the rows' own order is only seen in an opened one.
    const on = group ? groupSort === col.path : sort?.by === col.path;
    const down = !!group || !!sort?.descending;
    const has = !title && (col.kind === "signals" ? !!narrow?.state.flagged : (narrow?.state.rows ?? []).some((r) => r.path === col.path));
    const canSort = sortable && !col.written && col.kind !== "signals";
    const words = (
      <>
        <span>{title && group ? group.head : col.head}</span>
        {col.unit ? <small>{col.unit}</small> : null}
        {on ? down ? <IconArrowDown size={12} aria-hidden="true" /> : <IconArrowUp size={12} aria-hidden="true" /> : null}
        {has ? <i className="has" title={t("Narrowed")} /> : null}
      </>
    );
    return (
      <th key={col.path} className={[title ? "title" : "", col.end ? "n" : "", on ? "sorted" : ""].filter(Boolean).join(" ") || undefined} aria-sort={on ? (down ? "descending" : "ascending") : undefined}>
        {narrow ? (
          <HeadMenu me={me} type={type} col={col} title={title} narrow={narrow} sort={sort} onSort={canSort ? setSort : undefined} onHide={title || !hide || cols.length < 2 ? undefined : () => hide(col.path)} signals={totals.stored?.signals} weigh={money}>
            <button type="button" title={col.meaning} data-said>{words}</button>
          </HeadMenu>
        ) : canSort ? (
          <button type="button" title={col.meaning} data-said onClick={() => sortBy(col.path, col.end)}>{words}</button>
        ) : (
          <span title={col.meaning} data-said>{words}</span>
        )}
      </th>
    );
  };

  if (phone || (isEmpty && !narrow)) {
    return (
      <>
        {onTotal ? null : <div className="quiet small mb-2 table-count-bar">{rows ? plural(rows.total, counted?.[0] ?? t("record"), manyLabel) : "\u00A0"}</div>}
        <Problem>{listed.problem}</Problem>
        {isEmpty ? (
          <EmptyState data-empty-table={type.name}>{t("No {many} yet.", { many: manyLabel })}</EmptyState>
        ) : !rows && listed.loading ? (
          <Loading as="table" n={8} card />
        ) : (
          <PhoneRows
            rows={records}
            rowKey={(r) => r.object}
            rowName={rowName}
            title={(r) => <Value value={r.title} />}
            values={(r) =>
              cols.filter((c) => c.kind !== "signals").map((col) => {
                const v = valueOf(r, col);
                // A yes or no is its own name when it's yes, and nothing when it's no.
                if (typeof v === "boolean") return { key: col.path, label: col.head, shown: v ? col.head : null };
                return { key: col.path, label: col.head, number: col.kind === "number" || col.kind === "money", named: col.kind === "date", shown: v === null || v === undefined || v === "" ? null : <Value value={v} unit={col.unit} values={col.values} /> };
              })
            }
            picks={{ picked, onPick: setPicked }}
            held={held}
            open={inSheet}
            onOpen={(r) => does.open(r.object)}
            sort={sortable ? { by: sort?.by, descending: sort?.descending, options: [titled, ...cols].filter((c) => !c.written && c.kind !== "signals").map((c) => ({ key: c.path, label: c.path === type.title ? label(type.title) : c.head })), onSort: (path) => sortBy(path, cols.find((c) => c.path === path)?.end ?? false) } : undefined}
          />
        )}
        {picked.length > 0 && !picks ? <Picked me={me} type={type} picked={picked} held={held} onPick={setPicked} onHeld={setHeld} onActed={listed.reload} /> : null}
        {more ? <MoreRows listed={listed.data!} loading={listed.loading} onMore={() => setShown(listed.data!.returned + PAGE)} /> : null}
      </>
    );
  }

  const sums = dragged ? records.slice(dragged.from, dragged.to + 1).map((r) => r.fields[dragged.path]).filter((v) => amountOf(v) !== undefined) : [];
  const table = (
    <div ref={grid} className={["list-grid", fill ? "" : "table-wrap", grown ? "" : "growing"].filter(Boolean).join(" ")} onScroll={scrolled} onMouseDown={down} onMouseMove={move} onClickCapture={clicked} onContextMenu={menuAt} role="presentation">
      <table style={{ width: PICKS + shares.reduce((a, b) => a + b, 0) }} aria-rowcount={total}>
        {colgroup}
        <thead>
          <tr>
            <th className={picked.length ? "pick on" : "pick"}>
              {records.length && !group ? (
                <Checkbox aria-label={t("Select all shown")} disabled={held} checked={records.every((r) => picked.includes(r.object)) ? true : picked.length ? "mixed" : false} onChange={(on) => setPicked(on ? records.map((r) => r.object) : [])} />
              ) : null}
            </th>
            {head(titled, true)}
            {group ? <th className={groupSort ? "n" : "n sorted"} aria-sort={groupSort ? undefined : "descending"}><span><span data-said>{typePlural(type.name)}</span>{groupSort ? null : <IconArrowDown size={12} aria-hidden="true" />}</span></th> : null}
            {seen.map((col) => head(col))}
          </tr>
        </thead>
        <tbody className={picked.length ? "picking" : undefined}>
          {group && narrow ? (
            <Groups me={me} type={type} by={group} found={grouped.groups} cols={seen} colgroup={colgroup} figureFor={figureFor} drawn={drawn} narrow={narrow} sort={sort} open={inSheet} picked={picked} held={held} titleOpensPage={titleOpensPage} onPick={does.pick} onOpen={does.open} onSignedOut={onSignedOut} />
          ) : !rows ? (
            listed.loading ? Array.from({ length: 24 }, (_, i) => (
              <tr key={i} className="loading" data-loading aria-hidden="true">
                <td className="pick" />
                <td className="title"><Bone of="name" /></td>
                {seen.map((col) => <td key={col.path} className={col.end ? "n" : undefined}><Bone of="value" /></td>)}
              </tr>
            )) : null
          ) : (
            <>
              {from > 0 ? <tr className="pad" aria-hidden="true"><td colSpan={seen.length + 2} style={{ height: from * ROW }} /></tr> : null}
              {records.slice(from, to).map((r, i) => (
                <Row
                  key={r.object}
                  r={r}
                  at={from + i}
                  columns={seen}
                  drawn={drawn}
                  own={cell && seen.map((col) => cell(r, col.path, records))}
                  whole={rows === listed.data}
                  same={sameAs(seen, r, records[from + i - 1], common)}
                  on={dragged && from + i >= dragged.from && from + i <= dragged.to ? dragged.path : undefined}
                  picked={picked.includes(r.object)}
                  open={inSheet === r.object}
                  held={held}
                  titleOpensPage={titleOpensPage}
                  onPick={does.pick}
                  onOpen={does.open}
                />
              ))}
              {to < records.length ? <tr className="pad" aria-hidden="true"><td colSpan={seen.length + 2} style={{ height: (records.length - to) * ROW }} /></tr> : null}
            </>
          )}
        </tbody>
        {adds && !isEmpty ? (
          <tfoot>
            <tr>
              <td className="pick" />
              {sums.length > 1 && dragged ? (
                <Added cols={seen} path={dragged.path} values={sums} />
              ) : (
                <>
                  <td className="title">{group && grouped.groups ? formatNumber(grouped.groups.groups_total) : null}</td>
                  {group ? <td className="n">{total === undefined ? null : formatNumber(total)}</td> : null}
                  {seen.map((col, i) => {
                    const of = totals.all[col.path];
                    const says = <Comes col={col} total={of} count={totals.stored?.total ?? 0} figure={figureFor(col)} signals={totals.stored?.signals} room={shares[i + leads]} />;
                    const several = (of?.kind === "number" || of?.kind === "money") && of.max != null;
                    return (
                      <td key={col.path} className={col.end ? "n" : undefined} data-total={col.path}>
                        {several ? (
                          <Menu
                            align="end"
                            side="top"
                            label={col.head}
                            trigger={<button type="button">{says}</button>}
                            items={FIGURES.map(({ figure, name }) => ({ label: name(), hint: figureOf(of, figure) ?? "—", onSelect: () => pickFigure(col, figure) }))}
                          />
                        ) : says}
                      </td>
                    );
                  })}
                </>
              )}
            </tr>
          </tfoot>
        ) : null}
      </table>
      {isEmpty ? <p className="list-none" data-empty-table={type.name}>{narrowed ? t("Nothing matches.") : t("No {many} yet.", { many: manyLabel })}</p> : null}
    </div>
  );

  return (
    <>
      {onTotal ? null : <div className="quiet small mb-2 table-count-bar">{rows ? plural(rows.total, counted?.[0] ?? t("record"), manyLabel) : "\u00A0"}</div>}
      <Problem>{listed.problem}</Problem>
      {table}
      {totals.workers}
      {grouped.workers}
      {picked.length > 0 && !picks ? <Picked me={me} type={type} picked={picked} held={held} onPick={setPicked} onHeld={setHeld} onActed={listed.reload} /> : null}
      {more && !fill ? <MoreRows listed={listed.data!} loading={listed.loading} onMore={() => setShown(listed.data!.returned + PAGE)} /> : null}
      {asked ? (
        <CellMenu
          {...asked}
          type={type}
          onClose={() => setAsked(undefined)}
          onOnly={narrow && asked.col ? (pick) => narrow.go({ ...narrow.state, rows: onlyPick(me, type, narrow.state.rows ?? [], asked.col!.path, pick) }) : undefined}
          onOpen={() => (inSheet === asked.r.object ? undefined : does.open(asked.r.object))}
          onAct={(action) => setActing({ object: asked.r.object, action })}
        />
      ) : null}
      {acting ? (
        <Dialog open onOpenChange={(open) => (open ? undefined : setActing(undefined))} title={label(acting.action)}>
          <ActionForm
            object={acting.object}
            action={acting.action}
            onCancel={() => setActing(undefined)}
            onDone={(state) => {
              setActing(undefined);
              toast({ text: outcomeText(state) });
              listed.reload();
            }}
          />
        </Dialog>
      ) : null}
    </>
  );
}

/** What can be done to the records picked, over the foot of the list. */
function Picked({ me, type, picked, held, onPick, onHeld, onActed }: { me: Me; type: TypeInfo; picked: string[]; held: boolean; onPick: (objects: string[]) => void; onHeld: (held: boolean) => void; onActed: () => void }) {
  return (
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
      trail={<Button className="quiet-on-dark" disabled={held} onClick={() => onPick([])}>{t("Clear")}</Button>}
      onActed={onActed}
      onRunning={onHeld}
      onClosed={() => onPick([])}
    />
  );
}

function MoreRows({ listed, loading, onMore }: { listed: Reply; loading: boolean; onMore: () => void }) {
  return (
    <div className="table-foot">
      <span className="quiet small">{t("{n} of {all}", { n: formatNumber(listed.returned), all: formatNumber(listed.total) })}</span>
      <Button onClick={onMore} disabled={loading}>{t("Show more")}</Button>
    </div>
  );
}

/** The numbers dragged over, in the foot's place: how many and their average, then their sum under their own column. */
function Added({ cols, path, values }: { cols: Column[]; path: string; values: unknown[] }) {
  const at = cols.findIndex((c) => c.path === path);
  const currencies = new Set(values.map((v) => (v && typeof v === "object" && "currency" in v ? String(v.currency) : "")));
  const currency = currencies.size === 1 ? [...currencies][0]! : undefined;
  const sum = values.reduce<number>((a, v) => a + (amountOf(v) ?? 0), 0);
  const say = (n: number) => (currency ? formatMoney(n, currency, true) : formatNumber(n));
  return (
    <>
      <td className="title added" colSpan={at + 1}>{t("{n} selected", { n: formatNumber(values.length) })}{currency === undefined ? null : <small>{t("average {n}", { n: say(sum / values.length) })}</small>}</td>
      <td className="n lit" data-added>{currency === undefined ? null : say(sum)}</td>
      {at < cols.length - 1 ? <td colSpan={cols.length - at - 1} /> : null}
    </>
  );
}

/** What a right click on a cell offers: only the rows with its value, its words to take along, and what can be done to its
 * record. */
function CellMenu({ x, y, r, col, type, onClose, onOnly, onOpen, onAct }: { x: number; y: number; r: Listed; col?: Column; type: TypeInfo; onClose: () => void; onOnly?: (pick: Pick) => void; onOpen: () => void; onAct: (action: string) => void }) {
  const value = col ? valueOf(r, col) : r.title;
  const words = col ? wordsOf(col, value) : rowName(r);
  const short = words.length > 32 ? `${words.slice(0, 30)}…` : words;
  const link = value && typeof value === "object" && "object" in value ? String(value.object) : undefined;
  const pick: Pick | undefined = !col || !words || col.written ? undefined : col.kind === "link" ? link ? { value: link } : undefined : ["enum", "yes_no"].includes(col.kind) || (col.kind === "date" && /^\d{4}-\d{2}-\d{2}$/.test(String(value))) || (col.kind === "number" && col.whole) ? { value } : undefined;
  const items: { icon: ReactNode; words: string; does: () => void }[][] = [
    [
      ...(pick && onOnly ? [{ icon: <IconFilter size={16} />, words: t("Only {name}", { name: short }), does: () => onOnly(pick) }] : []),
      ...(words ? [{ icon: <IconCopy size={16} />, words: t("Copy {what}", { what: short }), does: () => void navigator.clipboard?.writeText(words).catch(() => undefined) }] : []),
    ],
    [
      ...type.actions.filter((a) => a.target !== "none").map((a) => ({ icon: <IconBolt size={16} />, words: label(a.name), does: () => onAct(a.name) })),
      { icon: <IconExternalLink size={16} />, words: t("Open"), does: onOpen },
    ],
  ];
  return (
    <RadixMenu.Root open modal={false} onOpenChange={(open) => (open ? undefined : onClose())}>
      <RadixMenu.Trigger asChild><span className="cell-menu-at" style={{ left: x, top: y }} /></RadixMenu.Trigger>
      <RadixMenu.Portal>
        <RadixMenu.Content className="ui-popover ui-menu" align="start" sideOffset={2} collisionPadding={8} aria-label={rowName(r)}>
          {items.map((part, i) => (
            <div key={i ? "record" : "value"} role="group">
              {i && items[0]!.length ? <RadixMenu.Separator className="ui-divider" /> : null}
              {part.map((item) => (
                <RadixMenu.Item key={item.words} className="ui-option" onSelect={item.does}>
                  <span className="ui-option-icon">{item.icon}</span>
                  <span className="ui-option-text">{item.words}</span>
                </RadixMenu.Item>
              ))}
            </div>
          ))}
        </RadixMenu.Content>
      </RadixMenu.Portal>
    </RadixMenu.Root>
  );
}

type GroupsProps = {
  me: Me;
  type: TypeInfo;
  by: Column;
  found?: Grouped;
  cols: Column[];
  colgroup: ReactNode;
  figureFor: (col: Column) => Figure;
  drawn: Record<string, Drawn>;
  narrow: Narrow;
  sort?: Sort;
  open?: string;
  picked: string[];
  held: boolean;
  titleOpensPage?: boolean;
  onPick: (object: string) => void;
  onOpen: (object: string) => void;
  onSignedOut: () => void;
};

/** How a group is headed: its record, its choice, its month, or that its rows have none. */
function groupName(by: Column, g: Group): ReactNode {
  if (isWithheld(g.value)) return <Withheld />;
  if (g.value === null || g.value === undefined || g.value === "") return <span className="none">{t("Empty")}</span>;
  if (typeof g.value === "boolean") return `${by.head}: ${g.value ? t("yes") : t("no")}`;
  if (by.kind === "date") return monthWords(String(g.value));
  return by.kind === "enum" ? label(plainText(g.value)) : plainText(g.title ?? g.value) || idOf(plainText(g.value));
}

/** What picks a group's rows out, or nothing where its value is withheld. */
function groupPick(by: Column, g: Group): Pick | undefined {
  if (isWithheld(g.value)) return undefined;
  if (g.value === null || g.value === undefined || g.value === "") return { empty: true };
  return by.kind === "date" ? { range: monthRange(String(g.value)) } : { value: typeof g.value === "object" ? plainText(g.value) : g.value };
}

/** The set in groups, each a line that says what its rows come to and opens in place. */
function Groups({ found, ...rest }: GroupsProps) {
  const { by, cols, figureFor, drawn } = rest;
  const [opened, setOpened] = useState<string[]>([]);
  // The bars of a group's sums are beside those of the other groups, and the averages of the same size as the rows'.
  const scales = useMemo(() => {
    const at: Record<string, { scale: Scale; fig: number }> = {};
    for (const col of cols) {
      if (!drawn[col.path]?.scale) continue;
      const sizes = (found?.groups ?? []).map((g) => Number(g.columns[col.path]?.[figureFor(col)] ?? 0));
      const [low, high] = [Math.min(0, ...sizes), Math.max(0, ...sizes)];
      const currency = found?.groups[0]?.columns[col.path]?.currency;
      if (low !== high) at[col.path] = { scale: { below: -low, above: high }, fig: figRoom([...new Set(sizes)].map((n) => groupWords(n, currency))) };
    }
    return at;
  }, [cols, drawn, found, figureFor]);
  if (!found) {
    return Array.from({ length: 12 }, (_, i) => (
      <tr key={i} className="group loading" data-loading aria-hidden="true">
        <td className="pick" />
        <td className="title"><Bone of="name" /></td>
        <td className="n"><Bone of="value" /></td>
        {cols.map((col) => <td key={col.path} className={col.end ? "n" : undefined}><Bone of="value" /></td>)}
      </tr>
    ));
  }
  return (
    <>
      {found.groups.map((g) => {
        const key = JSON.stringify(g.value ?? null);
        const pick = groupPick(by, g);
        const open = opened.includes(key);
        const flip = () => (pick ? setOpened(toggled(opened, key)) : undefined);
        return (
          <GroupRows key={key} {...rest} count={g.count} pick={pick} open={open}>
            <tr
              className={`group${open ? " open" : ""}`}
              data-group={key}
              tabIndex={0}
              aria-expanded={open}
              onClick={flip}
              onKeyDown={(e) => {
                if (e.key !== "Enter" && e.key !== " ") return;
                e.preventDefault();
                flip();
              }}
            >
              <td className="pick">{pick ? <IconChevronRight size={12} aria-hidden="true" /> : null}</td>
              <td className="title"><span data-said>{groupName(by, g)}</span></td>
              <td className="n">{formatNumber(g.count)}</td>
              {cols.map((col) => <GroupCell key={col.path} col={col} total={g.columns[col.path]} count={g.count} figure={figureFor(col)} signals={g.signals} scale={scales[col.path]?.scale} fig={scales[col.path]?.fig} />)}
            </tr>
          </GroupRows>
        );
      })}
      {found.groups_total > found.groups.length ? <tr className="more-rows"><td className="pick" /><td colSpan={cols.length + 2}>{t("{n} more", { n: formatNumber(found.groups_total - found.groups.length) })}</td></tr> : null}
    </>
  );
}

/** A group's line, and under it its first rows once it's open, which slide out and in. */
function GroupRows({ me, type, by, cols, colgroup, drawn, narrow, sort, open: inSheet, picked, held, titleOpensPage, onPick, onOpen, onSignedOut, count, pick, open, children }: Omit<GroupsProps, "found" | "open"> & { open: boolean; count: number; pick?: Pick; children: ReactNode; inSheet?: string }) {
  const [shown, setShown] = useState(OPENED);
  const [was, setWas] = useState(false);
  useEffect(() => {
    if (open) return setWas(true);
    const over = window.setTimeout(() => setWas(false), 280);
    return () => window.clearTimeout(over);
  }, [open]);
  const query = pick && (open || was) ? { ...stateQuery(me, type, within(me, type, narrow.state, by.path, pick)), fields: shownFields(me, type, cols.map((c) => c.path)), sort: sort?.by, descending: sort?.descending, signals: cols.some((c) => c.kind === "signals") || undefined, limit: shown, offset: 0 } : undefined;
  const key = JSON.stringify(query);
  const read = useLoad<Reply | undefined>(() => (query ? tool("query", query) : Promise.resolve(undefined)), [key], onSignedOut, { live: { kinds: ["records", "runs"], types: [type.name] } });
  const quick = quickOf(me, type, cols, sort);
  const first = useFirst(!!quick && !!query && !read.data && read.loading, key, () => tool("query", { ...query, fields: quick }));
  const found = read.data ?? first;
  const rows = found?.records ?? [];
  return (
    <>
      {children}
      <tr className="group-rows" aria-hidden={!open}>
        <td colSpan={cols.length + 3}>
          <div className={open && found ? "group-fold on" : "group-fold"}>
            <div>
              {query ? (
                <table>
                  {colgroup}
                  <tbody className={picked.length ? "picking" : undefined}>
                    {rows.map((r, i) => (
                      <Row key={r.object} r={r} at={-1} columns={cols} drawn={drawn} whole={found === read.data} over same={sameAs(cols, r, i ? rows[i - 1] : r, undefined)} picked={picked.includes(r.object)} open={inSheet === r.object} held={held} titleOpensPage={titleOpensPage} onPick={onPick} onOpen={onOpen} />
                    ))}
                    {count > rows.length && rows.length ? (
                      <tr className="more-rows">
                        <td className="pick" />
                        <td colSpan={cols.length + 2}><button type="button" disabled={read.loading || shown >= MOST_A_READ} onClick={() => setShown(Math.min(MOST_A_READ, shown === OPENED ? PAGE : shown + PAGE))}>{t("{n} more", { n: formatNumber(count - rows.length) })}</button></td>
                      </tr>
                    ) : null}
                  </tbody>
                </table>
              ) : null}
            </div>
          </div>
        </td>
      </tr>
    </>
  );
}
