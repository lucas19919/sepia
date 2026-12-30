// What a list shows and how it's narrowed: its columns, its conditions, and the links it followed to get here. It lives
// in the address, so a list can be linked to, saved, and the back button works. Everything here comes from the model's
// catalog, so it reads the same for any business.

import type { Me, Member, QueryArgs, TypeInfo, Via } from "./api";
import { formatNumber, label, lower, spanWords, typePlural } from "./format";
import { k, t } from "./i18n";
import { plainText } from "./values";

export type Op = "==" | "!=" | ">" | ">=" | "<" | "<=" | "contains" | "in" | "between" | "last_days" | "this_month" | "empty" | "not_empty" | "range" | "is";

/** One condition someone built. A linked record is kept by its address and its title read again wherever it shows, so a
 * condition never names a record to someone who can't read it. */
export type Row = { path: string; op: Op; value: string; currency?: string; values?: string[]; to?: string };

/** Where a set came from when it was carried into Explore: a space, and the record and link it was counted on, if any. */
export type SetFrom = { space: string; object?: string; link?: string };

export type ListState = {
  columns?: string[];
  rows?: Row[];
  /** A condition written by hand, in CEL, added to the rows. */
  cel?: string;
  via?: Via;
  flagged?: string;
  /** Words to find in a record's title, key properties or identifiers. */
  text?: string;
  /** Only these records, by the id in each one's address after its type: a set someone picked, opened as a list. */
  ids?: string[];
  /** Where it was carried in from, which the path at the top of the list says. */
  from?: SetFrom;
  /** The kept list it was opened as, if it was. */
  list?: number;
  /** The column its rows are grouped by. */
  group?: string;
};

/** What a kept list remembers of how it was made and is shown, beside its question. */
export type ListUi = { rows?: Row[]; cel?: string; signals?: boolean; group?: string };

export function readState(search: URLSearchParams): ListState {
  const raw = search.get("q");
  if (!raw) return {};
  try {
    const state = JSON.parse(raw);
    return state && typeof state === "object" ? (state as ListState) : {};
  } catch {
    return {};
  }
}

export function listHref(type: string, state: ListState): string {
  const kept = Object.fromEntries(Object.entries(state).filter(([, v]) => v !== undefined && !(Array.isArray(v) && v.length === 0) && v !== ""));
  const base = `/explore/${encodeURIComponent(type)}`;
  return Object.keys(kept).length ? `${base}?q=${encodeURIComponent(JSON.stringify(kept))}` : base;
}

export function typeNamed(me: Me, name: string): TypeInfo | undefined {
  return me.catalog.types.find((t) => t.name === name);
}

/** What a member holds: a property's type, or what a function returns. */
export function kindOf(m: Member | undefined): string {
  return m?.type ?? m?.returns ?? "";
}

export function isNumericKind(kind: string): boolean {
  return kind === "integer" || kind === "decimal" || kind === "money";
}

/** The column of a record's open signals, which isn't a member of its type. */
export const SIGNALS = "@signals";

/** The columns a read gives as values. A record's signals come beside them. */
export const fieldsOf = (columns: string[]): string[] => columns.filter((path) => path !== SIGNALS);

/** Where the name of the record a `one` link leads to is read, or nothing when the reader can't read it. */
export function linkedName(me: Me, type: TypeInfo, path: string): string | undefined {
  const m = resolve(me, type, path);
  const to = m?.kind === "link" && m.cardinality === "one" && m.to ? typeNamed(me, m.to) : undefined;
  return to && resolve(me, type, `${path}.${to.title}`) ? `${path}.${to.title}` : undefined;
}

/** What a list asks for to show its columns: each of them, and the names of the records they link to. */
export const shownFields = (me: Me, type: TypeInfo, columns: string[]): string[] => [...new Set(fieldsOf(columns).flatMap((path) => [path, linkedName(me, type, path) ?? path]))];

const COUNT = /^count\(([a-z_][a-z0-9_]*)\)$/i;

/** The member a column reads, following `one` links along the way, as in `vessel.owner.name`. */
export function resolve(me: Me, type: TypeInfo, path: string): Member | undefined {
  const counted = path.match(COUNT);
  if (counted) {
    const link = type.members.find((m) => m.name === counted[1] && m.kind === "link");
    return link ? { name: path, kind: "function", returns: "integer", meaning: t("Count of {name}.", { name: lower(label(link.name)) }) } : undefined;
  }
  const steps = path.split(".");
  let at: TypeInfo | undefined = type;
  for (const [i, step] of steps.entries()) {
    const m: Member | undefined = at?.members.find((x) => x.name === step);
    if (!m) return undefined;
    if (i === steps.length - 1) return m;
    if (m.kind !== "link" || m.cardinality !== "one" || !m.to) return undefined;
    at = typeNamed(me, m.to);
  }
  return undefined;
}

/** A column's heading: `vessel.flag_state` reads "Vessel · Flag state", and `count(port_calls)` "Port calls count". */
export function columnLabel(path: string, unit?: string): string {
  const counted = path.match(COUNT);
  if (counted) return t("{name} count", { name: label(counted[1]) });
  const steps = path.split(".");
  return steps.map((s, i) => label(s, i === steps.length - 1 ? unit : undefined)).join(" · ");
}

/** Whether a member gives one value that a column or condition can show. */
function shown(m: Member): boolean {
  if (m.kind === "property") return true;
  return m.kind === "function" && m.returns !== "list";
}

type Choice = { path: string; label: string; group: string };

/** The groups of columns Sepia names itself. Every other group is named after a link in the model. */
export const OWN_GROUPS = new Set<string>([k("Fields"), k("Measures"), k("Counts"), k("Links")]);

/** The columns a type offers: its own values, the values of what its `one` links lead to, and how many of each `many`. */
export function columnChoices(me: Me, type: TypeInfo): Choice[] {
  // A function the model works out for each record is one of its measures, such as days late.
  const own = type.members.filter(shown).map((m) => ({ path: m.name, label: columnLabel(m.name, m.unit), group: m.kind === "function" ? k("Measures") : k("Fields") }));
  const onward: Choice[] = [];
  for (const link of type.members.filter((m) => m.kind === "link")) {
    if (link.cardinality === "many") {
      onward.push({ path: `count(${link.name})`, label: columnLabel(`count(${link.name})`), group: k("Counts") });
      continue;
    }
    const target = link.to ? typeNamed(me, link.to) : undefined;
    if (!target) continue;
    for (const m of target.members.filter(shown)) {
      onward.push({ path: `${link.name}.${m.name}`, label: label(m.name, m.unit), group: label(link.name) });
    }
  }
  return [...own, ...onward];
}

/** The links a list can be followed along, to the records they lead to. */
export function linkChoices(me: Me, type: TypeInfo): Member[] {
  return type.members.filter((m) => m.kind === "link" && m.to && typeNamed(me, m.to));
}

export function opsFor(kind: string): Op[] {
  if (kind === "boolean") return ["=="];
  if (kind === "enum") return ["in", "empty", "not_empty"];
  if (kind === "string" || kind === "text") return ["contains", "==", "!=", "empty", "not_empty"];
  if (kind === "date" || kind === "timestamp") return ["last_days", "this_month", "<", ">", "==", "between", "empty", "not_empty"];
  return ["==", "!=", ">", ">=", "<", "<=", "between", "empty", "not_empty"];
}

const OP_WORDS: Record<Op, string> = {
  "==": k("is"),
  "!=": k("isn't"),
  ">": k("is over"),
  ">=": k("is at least"),
  "<": k("is under"),
  "<=": k("is at most"),
  contains: k("contains"),
  in: k("is one of"),
  between: k("is between"),
  last_days: k("is in the last"),
  this_month: k("is this month"),
  empty: k("is empty"),
  not_empty: k("isn't empty"),
  range: k("is in"),
  is: k("is"),
};

/** How a comparison reads for a date, where "over" and "under" mean after and before. */
export function opWords(op: Op, kind: string): string {
  if (kind === "date" || kind === "timestamp") {
    if (op === ">") return t("is after");
    if (op === "<") return t("is before");
    if (op === "==") return t("is on");
  }
  return t(OP_WORDS[op]);
}

/** Whether an operator needs a value typed or picked. */
export function needsValue(op: Op): boolean {
  return op !== "empty" && op !== "not_empty" && op !== "this_month";
}

/** One row as CEL. A value is always written as a literal, never pasted in, so it can't change the condition. */
export function rowCel(me: Me, type: TypeInfo, row: Row): string | undefined {
  const m = resolve(me, type, row.path);
  if (!m) return undefined;
  const kind = kindOf(m);
  if (row.op === "empty") return `${row.path} == null`;
  if (row.op === "not_empty") return `${row.path} != null`;
  if (row.op === "this_month") return `month(${row.path}) == month(today())`;
  if (row.op === "is") return /^[A-Za-z_][A-Za-z0-9_]*\/.+$/.test(row.value) ? `${row.path} == record(${JSON.stringify(row.value)})` : undefined;
  if (row.op === "range") {
    const bound = (v: string) => (kind === "date" || kind === "timestamp" ? (/^\d{4}-\d{2}-\d{2}$/.test(v) ? `date(${JSON.stringify(v)})` : undefined) : Number.isFinite(Number(v)) && v.trim() !== "" ? String(Number(v)) : undefined);
    const low = bound(row.value);
    const high = bound(row.to ?? "");
    return low && high ? `(${row.path} >= ${low} && ${row.path} < ${high})` : undefined;
  }
  if (row.op === "in") {
    const values = (row.values ?? []).filter((v) => !m.values || m.values.includes(v));
    return values.length ? `(${values.map((v) => `${row.path} == ${JSON.stringify(v)}`).join(" || ")})` : undefined;
  }
  if (row.op === "last_days") {
    const n = Number(row.value);
    return Number.isInteger(n) && n > 0 ? `${row.path} >= add_days(today(), -${n})` : undefined;
  }
  if (row.op === "between") {
    const low = rowCel(me, type, { ...row, op: ">=" });
    const high = rowCel(me, type, { ...row, op: "<=", value: row.to ?? "" });
    return low && high ? `(${low} && ${high})` : undefined;
  }
  if (row.value.trim() === "") return undefined;
  const text = JSON.stringify(row.value);
  if (kind === "boolean") return `${row.path} == ${row.value === "true" ? "true" : "false"}`;
  if (kind === "integer" || kind === "decimal") {
    const n = Number(row.value);
    return Number.isFinite(n) ? `${row.path} ${row.op} ${n}` : undefined;
  }
  if (kind === "money") {
    const n = Number(row.value);
    const currency = (row.currency ?? "").trim().toUpperCase();
    return Number.isFinite(n) && /^[A-Z]{3}$/.test(currency) ? `${row.path} ${row.op} money(${n}, ${JSON.stringify(currency)})` : undefined;
  }
  if (kind === "date" || kind === "timestamp") {
    return /^\d{4}-\d{2}-\d{2}$/.test(row.value) ? `${row.path} ${row.op} date(${text})` : undefined;
  }
  if (row.op === "contains") return `${row.path}.contains(${text})`;
  return `${row.path} ${row.op} ${text}`;
}

/** The comparisons that name one value of a column, which picking from its values makes. */
const PICKS = new Set<Op>(["is", "range", "in", "==", "empty"]);

/** What picking one of a column's values stands for: the value, a range of them, or none. */
export type Pick = { value?: unknown; range?: { from: number | string; to: number | string }; empty?: boolean };

const isAddress = (v: unknown): v is string => typeof v === "string" && /^[A-Za-z_][A-Za-z0-9_]*\/.+$/.test(v);

/** The condition a pick stands for among `rows`, if it's there. */
export function pickedRow(me: Me, type: TypeInfo, rows: Row[], path: string, pick: Pick): Row | undefined {
  const m = resolve(me, type, path);
  const record = isAddress(pick.value) && m?.kind === "link";
  return rows.find((r) => {
    if (r.path !== path) return false;
    if (pick.empty || pick.value === null) return r.op === "empty";
    if (pick.range) return r.op === "range" && r.value === String(pick.range.from) && r.to === String(pick.range.to);
    if (record) return r.op === "is" && r.value === pick.value;
    if (kindOf(m) === "enum") return r.op === "in" && (r.values ?? []).includes(plainText(pick.value));
    return r.op === "==" && r.value === plainText(pick.value);
  });
}

/** The rows with a pick's condition added, or taken away if it's there already. */
export function togglePick(me: Me, type: TypeInfo, rows: Row[], path: string, pick: Pick): Row[] {
  const on = pickedRow(me, type, rows, path, pick);
  const m = resolve(me, type, path);
  const value = String(pick.value);
  if (on) {
    if (on.op === "in" && (on.values ?? []).length > 1) return rows.map((r) => (r === on ? { ...r, values: (r.values ?? []).filter((v) => v !== value) } : r));
    return rows.filter((r) => r !== on);
  }
  if (pick.empty || pick.value === null) return [...rows, { path, op: "empty", value: "" }];
  if (pick.range) return [...rows, { path, op: "range", value: String(pick.range.from), to: String(pick.range.to) }];
  if (isAddress(pick.value) && m?.kind === "link") return [...rows, { path, op: "is", value }];
  if (kindOf(m) === "enum") {
    const existing = rows.find((r) => r.path === path && r.op === "in");
    if (existing) return rows.map((r) => (r === existing ? { ...r, values: [...(r.values ?? []), value] } : r));
    return [...rows, { path, op: "in", value: "", values: [value] }];
  }
  return [...rows, { path, op: "==", value }];
}

/** The set `state` picks out, kept to those a pick stands for as well. */
export function within(me: Me, type: TypeInfo, state: ListState, path: string, pick: Pick): ListState {
  const cel = togglePick(me, type, [], path, pick).map((r) => rowCel(me, type, r) ?? "false")[0];
  return { ...state, group: undefined, cel: state.cel?.trim() ? `(${state.cel.trim()}) && ${cel}` : cel };
}

/** The rows with a pick as the only value picked of its column. */
export const onlyPick = (me: Me, type: TypeInfo, rows: Row[], path: string, pick: Pick): Row[] =>
  togglePick(me, type, rows.filter((r) => r.path !== path || !PICKS.has(r.op)), path, pick);

/** A month such as `2026-03`, as the range of days a pick of it stands for. */
export function monthRange(month: string): { from: string; to: string } {
  const [year, at] = month.split("-").map(Number);
  return { from: `${month}-01`, to: at === 12 ? `${year + 1}-01-01` : `${year}-${String(at + 1).padStart(2, "0")}-01` };
}

/** The rows that pick values of one column, which a chip shows together. */
export const picksOf = (rows: Row[], path: string): Row[] => rows.filter((r) => r.path === path && PICKS.has(r.op));

/** The whole condition: every finished row, and anything written by hand. Two values picked of one column mean either. */
export function stateFilter(me: Me, type: TypeInfo, state: ListState): string | undefined {
  const rows = state.rows ?? [];
  const cel = (r: Row) => rowCel(me, type, r);
  const parts: string[] = [];
  for (const [i, row] of rows.entries()) {
    if (!PICKS.has(row.op)) parts.push(cel(row) ?? "");
    else if (rows.findIndex((r) => r.path === row.path && PICKS.has(r.op)) === i) {
      const either = picksOf(rows, row.path).map(cel).filter((p): p is string => !!p);
      parts.push(either.length > 1 ? `(${either.join(" || ")})` : (either[0] ?? ""));
    }
  }
  if (state.cel?.trim()) parts.push(`(${state.cel.trim()})`);
  return parts.filter(Boolean).join(" && ") || undefined;
}

/** What `query` is asked for, apart from columns, sorting and paging. */
export function stateQuery(me: Me, type: TypeInfo, state: ListState): QueryArgs {
  return { type: type.name, filter: stateFilter(me, type, state), via: state.via, flagged: state.flagged, text: state.text?.trim() || undefined, ids: state.ids };
}

/** A set's definition, as a list's address keeps it: what picks the records out, and nothing read for the screen. */
export type SetDef = { type: string; filter?: string; via?: Via; flagged?: string; text?: string; ids?: string[] };

/** Where a set opens: its list in Explore. `from` says where it was carried from, so the list can say so and Explore's
 * front page can show it as carried in. */
export function setHref(set: SetDef, from?: SetFrom): string {
  return listHref(set.type, { cel: set.filter, via: set.via, flagged: set.flagged, text: set.text, ids: set.ids, from });
}

/** The columns a list shows until someone picks others: the records it belongs to, its signals, when it has rules that
 * raise them, then the type's key properties. */
export function firstColumns(type: TypeInfo): string[] {
  const ones = type.builtin ? [] : type.members.filter((m) => m.kind === "link" && m.cardinality === "one" && m.to).map((m) => m.name);
  const signals = !type.builtin && type.rules?.length ? [SIGNALS] : [];
  return [...new Set([...ones.slice(0, 2), ...signals, ...type.key_properties.filter((path) => path !== type.title)])];
}

/** How a list is in order until someone sorts it: the newest first where its columns have a date, or by name. */
export function firstSort(me: Me, type: TypeInfo, columns: string[]): { by: string; descending: boolean } {
  const date = columns.find((path) => path !== SIGNALS && !path.includes(".") && ["date", "timestamp"].includes(kindOf(resolve(me, type, path))) && resolve(me, type, path)?.kind === "property");
  return date ? { by: date, descending: true } : { by: type.title, descending: false };
}

/** A condition as a chip reads: "Country is DE", "Status is open or done", "Placed in the last 30 days". */
export function rowWords(me: Me, type: TypeInfo, row: Row): string {
  const m = resolve(me, type, row.path);
  const kind = kindOf(m);
  const name = columnLabel(row.path);
  const shown = (v: string) => (kind === "boolean" ? (v === "true" ? t("yes") : t("no")) : kind === "money" && row.currency ? `${v} ${row.currency.toUpperCase()}` : v);
  if (row.op === "in") return t("{name} is {values}", { name, values: (row.values ?? []).join(` ${t("or")} `) });
  if (row.op === "range") return t("{name} is {values}", { name, values: rangeWords(kind, row.value, row.to ?? "") });
  if (row.op === "between") return t("{name} is {from} to {to}", { name, from: shown(row.value), to: shown(row.to ?? "") });
  if (row.op === "last_days") return row.value === "1" ? t("{name} in the last {n} day", { name, n: row.value }) : t("{name} in the last {n} days", { name, n: row.value });
  if (!needsValue(row.op)) return `${name} ${opWords(row.op, kind)}`;
  return `${name} ${opWords(row.op, kind)} ${shown(row.value)}`;
}

/** How a range from a spread reads: whole numbers end one before the next range starts, so 1 to 2 reads "1". */
export function rangeWords(kind: string, from: string, to: string): string {
  if (kind === "date" || kind === "timestamp") return spanWords(from, to);
  const [first, end] = [Number(from), Number(to)];
  const last = kind === "integer" ? end - 1 : end;
  return last === first ? formatNumber(first) : `${formatNumber(first)} – ${formatNumber(last)}`;
}

/** Whether a condition is finished enough to filter by. */
export function rowReady(me: Me, type: TypeInfo, row: Row): boolean {
  return rowCel(me, type, row) !== undefined;
}

/** A new condition on a column, with the comparison that column usually wants. */
export function newRow(me: Me, type: TypeInfo, path: string): Row {
  const kind = kindOf(resolve(me, type, path));
  const op = opsFor(kind)[0];
  return { path, op, value: op === "last_days" ? "30" : kind === "boolean" ? "true" : "", values: op === "in" ? [] : undefined };
}

/** The sets a list came through, first to last. */
export function hops(via?: Via): Via[] {
  const all: Via[] = [];
  for (let at = via; at; at = at.via) all.unshift(at);
  return all;
}

/** How a step in the trail reads: "Invoices (overdue)" or "Port calls (filtered)". */
export function hopLabel(hop: Via): string {
  const how = hop.flagged ? ` (${lower(label(hop.flagged))})` : hop.filter || hop.text ? ` (${t("filtered")})` : "";
  return `${typePlural(hop.type)}${how}`;
}
