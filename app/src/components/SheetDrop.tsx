// One drop for spreadsheets: one or many CSV or Excel files, from Build's Import or dropped on Ontology or a type's list, open this
// dialog. Sepia plans each file itself with the engine's `import` tool given the file and no type: the type it fits best,
// by its columns and its name, with the dry run into it, or else a new type drafted from it. The type is the dialog's
// title, and choosing another is behind one click. Into a type that's there, the matched columns are a quiet list and
// only a column that matches nothing asks anything: Ignore, or Add as a field, a small change that only adds, approved
// and published here as the person imports. A new type's draft has its fields, their kinds, a link it noticed and who can
// read it, which goes into the type before it's approved. Several files are a queue, each ready or needing a look, and
// Import all brings the ready ones in, a file at a time; a new type an earlier file made takes the files that fit it.
//
// The drop resolves into the right type: the title says where a file goes, "Leads → Lead", from its name with the
// dates and an export's words left out. Columns match fields by what they mean, in English or German, so `Telefon` fills
// phone. A field the type has that its create action doesn't take yet, such as a lead's stage, is taken as the file is
// imported, by the same small change as a new field. A list's values that mean none of the field's are named, and the
// person may choose one for each.
//
// A messy file, or one in any language: Sepia finds its encoding, its delimiter and its header row itself, and
// says in one quiet line what it left out or read differently. It asks only what the file can't settle, once for the file
// or the column: which encoding reads right, and whether a column's days or months come first. Nothing is imported while
// one of those is open. A file named for a type whose columns match nothing goes there, its columns matched by hand.
//
// Everything is read through the engine's `import` tool, as the person: only the types they may import into are offered,
// and a draft is only for someone who looks after the model. Importing runs the type's create action once for each row.

import { useEffect, useRef, useState, type DragEvent } from "react";
import { IconCheck } from "@tabler/icons-react";
import { manager, tool } from "../api";
import { describe } from "../load";
import { navigate } from "../router";
import { formatDate, formatNumber, label as words, levelName, lower, plural, typeLabel, typePlural } from "../format";
import { listHref } from "../listquery";
import { k, t } from "../i18n";
import { Button, Dialog, Field, Segmented, Select, TextInput } from "../ui";
import { modelChanged } from "../pages/ChangeList";

/** A column's days that could be months: one of its cells, read each way. */
type Days = { example: string; day: string | null; month: string | null };
export type Profile = { name: string; kind: string; filled: number; distinct: number; examples: string[]; choices: string[]; dates?: Days | null; nothing?: string[] };
type Param = { name: string; type: string; of?: string | null; required: boolean; matchable: boolean; values?: string[] | null };
type Importable = { type: string; action: string; params: Param[] };
type FileInfo = { name: string; called?: string; kind: string; sheets: string[]; sheet?: string | null; rows: number; more: boolean; left_out?: number } & Found;
/** Rows something was found in: the first few, and how many. */
type Some = { rows: number[]; count: number } | null;
/** What Sepia worked out about a file, or left out of it. */
type Found = {
  /** The row its columns' names are in, or 0 for none, and whether Sepia found it rather than being told. */
  header_row?: number;
  header_found?: boolean;
  first_rows?: { row: number; cells: string[] }[];
  encoding?: string | null;
  /** The encodings that read it as well, when it isn't clear which is right, each with a few of its words. */
  encodings?: { encoding: string; called: string; sample: string }[];
  hidden?: Some;
  quotes?: Some;
  total_row?: number | null;
};
/** How the person says a file is read, where Sepia's reading isn't right or can't be sure. */
type How = { encoding?: string; header_row?: number; dates?: Record<string, "day" | "month"> };
/** A column that fills no field, as it would be added as one. */
type Offered = { column: string; label: string; kind: string; choices: string[] };
/** What each value of a list means among its field's, by field: a value, or null for none. */
type Values = Record<string, Record<string, string | null>>;
type Read = { file: FileInfo; profile: Profile[]; fits: { type: string; action: string; matched: number }[]; types: Importable[]; may_change: boolean };
type Checked = {
  file: FileInfo;
  columns: string[];
  profile: Profile[];
  may_change: boolean;
  import: Importable;
  mapping: Record<string, string>;
  /** Fields the type has that the file fills, which its create action doesn't take yet. */
  not_taken?: Record<string, string>;
  offered?: Offered[];
  values?: Values;
  allowed?: Record<string, string[]>;
  /** Columns whose dates could be read either way, and what was read as empty. */
  dates?: (Days & { column: string; given: "day" | "month" | null })[];
  nothing?: { text: string; count: number }[];
  match_on: string[];
  unmapped: string[];
  ready: boolean;
  counts?: { new: number; duplicate: number; repeated: number; problem: number };
  problems?: { row: number; problem: string }[];
  done?: number;
  waiting?: number;
  refusals?: { row: number; message: string }[];
};
export type DraftField = { column: string; name: string; label: string; kind: string; to?: string; title: boolean; meaning: string; examples: string[]; choices: string[]; filled: number };
export type Draft = { type: string; label?: string | null; meaning: string; level: string; levels: string[]; fields: DraftField[]; suggestions: { column: string; to: string }[]; link_types: string[] };
export type Given = { name: string; content: string };
/** What an import came to: the records made, those waiting for approval, and each row that wasn't made and why. */
export type Outcome = { type: string; done: number; waiting: number; left: { row: number; why: string }[] };

/** The most a file may be, as the engine takes it. */
const MOST_BYTES = 25 * 1024 * 1024;

/** What a file chooser takes. */
export const SHEETS = ".csv,.tsv,.txt,.xlsx,text/csv,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/** A field's kinds in words. Text and numbers each cover two of the model's kinds, which keep the one Sepia read. */
const KINDS: [string, string][] = [
  ["string", k("text")],
  ["decimal", k("number")],
  ["money", k("money")],
  ["date", k("date")],
  ["email", k("email")],
  ["boolean", k("yes or no")],
  ["enum", k("one of a list")],
];
const SAME: Record<string, string> = { text: "string", integer: "decimal" };

/** The file's bytes, as the engine takes them. */
export function asBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const raw = typeof reader.result === "string" ? reader.result : "";
      resolve(raw.slice(raw.indexOf(",") + 1));
    };
    reader.onerror = () => reject(new Error(t("That file couldn't be read.")));
    reader.readAsDataURL(file);
  });
}

/** A file as the engine takes it, or why it can't. */
async function given(file: File): Promise<Given> {
  if (file.size > MOST_BYTES) throw new Error(t("{name} is larger than 25 MB, the most an import takes. Split it into smaller files.", { name: file.name }));
  return { name: file.name, content: await asBase64(file) };
}

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** Approves each part of a change the person may review, publishes it, and waits until Sepia answers with the new model. */
export async function publishAndWait(change: string, ready: (types: Importable[]) => boolean) {
  await manager.step(change, { do: "approve" });
  await manager.step(change, { do: "publish" });
  modelChanged();
  for (let i = 0; i < 60; i++) {
    const listed = (await tool("import", {}).catch(() => ({ types: [] }))) as { types: Importable[] };
    if (ready(listed.types)) return;
    await wait(1000);
  }
  throw new Error(t("It was published, but Sepia hasn't picked it up yet. Drop the file again in a moment."));
}

/** Imports a file into a type through its create action, as the person, once for each new row. */
async function importInto(file: Given, args: Record<string, unknown>, how: How = {}): Promise<Outcome> {
  const key = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  const ran = (await tool("import", { ...args, ...how, name: file.name, content_base64: file.content, dry_run: false, key })) as Checked;
  const left = [...(ran.problems ?? []).map((p) => ({ row: p.row, why: p.problem })), ...(ran.refusals ?? []).map((r) => ({ row: r.row, why: r.message }))].sort((a, b) => a.row - b.row);
  return { type: String(args.type), done: ran.done ?? 0, waiting: ran.waiting ?? 0, left };
}

/** A draft's fields as the change takes them. */
export function fieldsOf(draft: Draft) {
  return draft.fields.map((f) => ({ column: f.column, label: f.label, kind: f.kind, to: f.to, choices: f.choices, meaning: f.meaning, title: f.title }));
}

/** Creates the new type as the draft says, publishes it as a change the person approved, and imports the file into it. */
async function createAndImport(file: Given, draft: Draft, how: How): Promise<Outcome> {
  const started = await manager.fromFile({ from_file: { type: draft.type, level: draft.level, meaning: draft.meaning, fields: fieldsOf(draft) } });
  await publishAndWait(started.name, (types) => types.some((x) => x.type === started.type));
  return importInto(file, { type: started.type, columns: started.columns }, how);
}

/** How many rows a new type would take: those with something in its title's column. */
function rowsFor(draft: Draft): number {
  return (draft.fields.find((f) => f.title && f.kind !== "none") ?? draft.fields.find((f) => f.kind === "string"))?.filled ?? 0;
}

/** Words Sepia chose, which a click turns into a field to change. */
function Pick({ value, options, onChange, label, soft }: { value: string; options: { value: string; label: string }[]; onChange: (v: string) => void; label: string; soft?: boolean }) {
  return <Select size="s" className={soft ? "sd-pick soft" : "sd-pick"} aria-label={label} value={value} onChange={onChange} options={options} />;
}

/** A field's name in words, which a click makes a field to type in. */
function Name({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState(value);
  if (!editing) {
    return <button type="button" className="sd-name" onClick={() => { setText(value); setEditing(true); }}>{value}</button>;
  }
  const done = () => {
    if (text.trim()) onChange(text.trim());
    setEditing(false);
  };
  return <TextInput autoFocus className="sd-name-input" aria-label={value} value={text} onChange={(e) => setText(e.target.value)} onBlur={done} onKeyDown={(e) => { if (e.key === "Enter") done(); if (e.key === "Escape") setEditing(false); }} />;
}

/** A new type's name, who can read it, and its fields, the same in the dialog, in setup, and drafted from a PDF. */
export function NewTypeFields({ draft, onChange, links = true }: { draft: Draft; onChange: (draft: Draft) => void; links?: boolean }) {
  const set = (column: string, change: Partial<DraftField>) => onChange({ ...draft, fields: draft.fields.map((f) => (f.column === column ? { ...f, ...change } : f)) });
  const linkable = links ? draft.link_types : [];
  const kinds = (f: DraftField) => [
    ...KINDS.filter(([kind]) => kind !== "enum" || f.choices.length > 0).map(([kind, words]) => ({ value: kind, label: t(words) })),
    ...linkable.map((ty) => ({ value: `link:${ty}`, label: t("a {type}", { type: typeLabel(ty) }) })),
    { value: "none", label: t("Not imported") },
  ];
  const kindOf = (f: DraftField) => (f.kind === "link" ? `link:${f.to}` : SAME[f.kind] ?? f.kind);
  const pickKind = (f: DraftField, value: string) => {
    if (value.startsWith("link:")) return set(f.column, { kind: "link", to: value.slice(5) });
    // A number or text keeps the kind Sepia read, a whole number or long text, when it's chosen again.
    const same = SAME[f.kind] === value ? f.kind : value;
    set(f.column, { kind: same, to: undefined });
  };
  const suggestion = links ? draft.suggestions.find((s) => draft.fields.some((f) => f.column === s.column && f.kind !== "link" && f.kind !== "none")) : undefined;
  const one = draft.type.trim() || t("records");
  return (
    <>
      <div className="sd-two">
        <Field label={t("Name")}>
          <TextInput value={draft.type} onChange={(e) => onChange({ ...draft, type: e.target.value })} data-type-name="" />
        </Field>
        <Field label={t("Who can read {types}", { types: /[^\x00-\x7F]/.test(one) ? one : typePlural(one.replace(/\s+/g, "")) })}>
          <Select value={draft.level} onChange={(level) => onChange({ ...draft, level })} options={draft.levels.map((l) => ({ value: l, label: levelName(l) }))} aria-label={t("Who can read")} />
        </Field>
      </div>
      <ul className="sd-list sd-fields" aria-label={t("Fields")}>
        {draft.fields.map((f) => (
          <li key={f.column} data-field={f.column} data-kind={kindOf(f)}>
            <Name value={f.label} onChange={(label) => set(f.column, { label })} />
            <Pick soft label={t("Kind of {field}", { field: f.label })} value={kindOf(f)} options={kinds(f)} onChange={(v) => pickKind(f, v)} />
            <span className="meta truncate" data-said>{f.examples.join(", ")}</span>
          </li>
        ))}
      </ul>
      {suggestion ? (
        <p className="small soft" data-suggest={suggestion.column}>
          {t("{column} looks like your {types}.", { column: suggestion.column, types: typePlural(suggestion.to) })}{" "}
          <button type="button" className="link" onClick={() => set(suggestion.column, { kind: "link", to: suggestion.to })}>{t("Link them")}</button>
        </p>
      ) : null}
    </>
  );
}

/** The rows that weren't made, behind See which. */
function Left({ left }: { left: { row: number; why: string }[] }) {
  return (
    <ul className="sd-problems" data-left="">
      {left.slice(0, 200).map((p) => (
        <li key={`${p.row}-${p.why}`}><span className="num">{t("Row {row}", { row: p.row })}</span><span data-said>{p.why}</span></li>
      ))}
    </ul>
  );
}

/** What Sepia plans for a file, from `import` with the file and no type: the type it goes into with the dry run into it,
 * or a new type drafted from it. */
type Plan = Read & { into: string | null; checked?: Checked; draft?: Draft };

/** "A new type", as the type a file goes into. */
const NEW = "new";

/** One dropped file, as it's planned, changed and imported. Setup's data step keeps its files this way too. */
export type Item = {
  key: string;
  file: File;
  sent?: Given;
  plan?: Plan;
  /** The type it goes into, or NEW. */
  type?: string;
  checked?: Checked;
  adds: string[];
  /** The values the person chose for those of a list that meant none of its field's. */
  picks: Values;
  /** How the person said the file is read. */
  how: How;
  /** Whether a field that's needed had no column, so each column's field is the person's to choose. */
  byHand?: boolean;
  draft?: Draft;
  currency: string;
  /** Opened and left as it was: its columns that match nothing are left out as decided. */
  seen: boolean;
  state: "reading" | "planned" | "working" | "done" | "failed";
  busy?: string;
  problem?: string;
  outcome?: Outcome;
};

export type Readiness = "reading" | "working" | "done" | "failed" | "ready" | "look" | "nothing";

/** The type's fields a file fills that its create action is let take as it's imported: only by someone with Build. */
function takenToo(c: Checked): Record<string, string> {
  return c.may_change ? c.not_taken ?? {} : {};
}

/** The columns of a dry run that fill nothing and hold something. */
function unmatchedOf(c: Checked): string[] {
  const used = new Set([...Object.values(c.mapping ?? {}), ...Object.values(takenToo(c))]);
  return c.columns.filter((col) => !used.has(col) && (c.profile.find((p) => p.name === col)?.filled ?? 0) > 0);
}

/** Where a file goes, as its title says it: "Leads → Lead". */
export function whereTo(item: Item): string | undefined {
  const ty = typeFor(item);
  if (!ty || item.state === "reading" || item.state === "failed") return undefined;
  const from = item.plan?.file.called || item.file.name;
  return `${from} → ${item.type === NEW ? item.draft?.type.trim() || "…" : typeLabel(ty)}`;
}

/** The columns whose days could be months that a file would fill as dates, and what the person said of each. */
function daysAsked(i: Item): (Days & { column: string; given?: "day" | "month" })[] {
  const said = (column: string) => i.how.dates?.[column];
  if (i.type === NEW) return (i.plan?.profile ?? []).flatMap((p) => (p.dates && i.draft?.fields.some((f) => f.column === p.name && f.kind === "date") ? [{ ...p.dates, column: p.name, given: said(p.name) }] : []));
  const adding = i.adds.flatMap((col) => { const p = i.checked?.profile.find((x) => x.name === col); return p?.dates ? [{ ...p.dates, column: col }] : []; });
  return [...(i.checked?.dates ?? []), ...adding].filter((d, at, all) => all.findIndex((x) => x.column === d.column) === at).map((d) => ({ ...d, given: said(d.column) }));
}

/** Whether the file still means two things: which encoding it's in, or which of its dates' numbers are the days. */
function asks(i: Item): boolean {
  return Boolean(i.plan?.file.encodings?.length) || daysAsked(i).some((d) => !d.given);
}

/** Whether a file can go as Sepia planned it, needs a look first, or has nothing to bring. */
export function readiness(i: Item): Readiness {
  if (i.state !== "planned") return i.state;
  if (i.type && asks(i)) return "look";
  if (i.type === NEW) return i.draft && i.draft.type.trim() && rowsFor(i.draft) ? "ready" : "look";
  const c = i.checked;
  if (!c) return "nothing";
  if (!c.ready) return "look";
  if (!c.counts?.new) return "nothing";
  if (unmatchedOf(c).length && !i.seen) return "look";
  return "ready";
}

/** The dry run into a type, as matched now. */
async function dryRun(sent: Given, type: string, columns?: Record<string, string> | null, currency = "", values: Values = {}, how: How = {}): Promise<Checked> {
  const c = currency.trim();
  return (await tool("import", { ...how, type, name: sent.name, content_base64: sent.content, ...(columns ? { columns } : {}), ...(c ? { currency: c } : {}), ...(Object.keys(values).length ? { values } : {}) })) as Checked;
}

/** Sepia's plan for a file: the type it fits best, or a new type drafted from it. */
async function planFor(sent: Given, how: How = {}): Promise<Plan> {
  const plan = (await tool("import", { ...how, name: sent.name, content_base64: sent.content })) as Plan;
  return { ...plan, draft: ownWords(plan.draft) };
}

/** A draft whose type is named in the file's own letters, as the person reads it and as Sepia takes it. */
function ownWords<D extends Draft | undefined>(draft: D): D {
  return draft?.label ? { ...draft, type: draft.label } : draft;
}

/** A file as it starts, before it's read. */
export function itemFor(file: File, n: number): Item {
  return { key: `${n}-${file.name}`, file, adds: [], picks: {}, how: {}, currency: "", seen: false, state: "reading" };
}

/** A file read and planned as Sepia would take it, without importing anything. */
export async function planned(item: Item): Promise<Partial<Item>> {
  try {
    const sent = await given(item.file);
    const plan = await planFor(sent);
    return { sent, plan, type: plan.into ?? (plan.draft ? NEW : undefined), checked: plan.checked, byHand: Boolean(plan.checked?.unmapped.length), draft: plan.draft, state: "planned" };
  } catch (error) {
    return { state: "failed", problem: describe(error) };
  }
}

/** Brings in one file that's ready. A new type an earlier file made takes this one too, if Sepia now picks it. With
 * `apps`, types were installed since it was planned, so one that fits takes it instead of a new type of its own, and its
 * columns that match nothing there are added as fields, as they'd have been in the new type. */
export async function bringIn(item: Item, created: Set<string>, apps = false): Promise<Item> {
  let now = item;
  try {
    if (now.type === NEW && (created.size || apps) && now.sent) {
      const plan = await planFor(now.sent, now.how);
      if (plan.into && (apps || created.has(plan.into))) {
        const adds = apps && plan.checked?.may_change ? unmatchedOf(plan.checked) : [];
        now = { ...now, plan, type: plan.into, checked: plan.checked, byHand: Boolean(plan.checked?.unmapped.length), adds, seen: apps || now.seen };
      }
      if (readiness(now) !== "ready") return { ...now, seen: false };
    }
    const { outcome, created: made } = await bring(now);
    if (made) created.add(made);
    return { ...now, state: "done", busy: undefined, outcome };
  } catch (error) {
    return { ...now, state: "planned", busy: undefined, problem: describe(error), seen: true };
  }
}

/** Adds the columns asked for as fields, then imports the file into its type, or creates the new type and imports. */
async function bring(i: Item): Promise<{ outcome: Outcome; created?: string }> {
  if (!i.sent) throw new Error(t("That file couldn't be read."));
  if (i.type === NEW && i.draft) {
    const outcome = await createAndImport(i.sent, i.draft, i.how);
    return { outcome, created: outcome.type };
  }
  const c = i.checked;
  if (!c) throw new Error(t("No type you may import into fits this file."));
  let columns = { ...(c.mapping ?? {}) };
  const taken = Object.entries(takenToo(c)).map(([field, column]) => ({ column, field }));
  if (i.adds.length || taken.length) {
    const fresh = i.adds.map((col) => {
      const o = c.offered?.find((x) => x.column === col);
      const p = c.profile.find((x) => x.name === col);
      return { column: col, label: o?.label ?? col, kind: o?.kind ?? p?.kind ?? "string", choices: o?.choices ?? p?.choices ?? [] };
    });
    const started = await manager.fromFile({ add_fields: { type: c.import.type, action: c.import.action, fields: [...fresh, ...taken] } });
    const added = Object.keys(started.columns);
    await publishAndWait(started.name, (types) => added.every((p) => types.find((x) => x.type === c.import.type)?.params.some((q) => q.name === p)));
    columns = { ...columns, ...started.columns };
  }
  const currency = i.currency.trim();
  const values = Object.keys(i.picks).length ? { values: i.picks } : {};
  const outcome = await importInto(i.sent, { type: c.import.type, action: c.import.action, columns, ...values, ...(c.file.sheet ? { sheet: c.file.sheet } : {}), ...(currency ? { currency } : {}) }, i.how);
  return { outcome };
}

/** Sepia's draft of a new type for a file. */
async function draftFor(sent: Given, how: How): Promise<Draft> {
  return ownWords(((await tool("import", { ...how, draft: true, name: sent.name, content_base64: sent.content })) as { draft: Draft }).draft);
}

/** What the person changed about how a file fills its type. */
type Change = { type?: string; columns?: Record<string, string> | null; currency?: string; picks?: Values; how?: How };

/** The dialog for dropped files. One file opens as itself; several open as a queue, each with what Sepia will do with it,
 * and Import all takes the ready ones. `into` is the type they were dropped on, if they were dropped on one. */
export function SheetDrop({ files, into, onClose, onImported }: { files: File[]; into?: string; onClose: () => void; onImported?: (file: File, outcome: Outcome) => void }) {
  const [items, setItems] = useState<Item[]>(() => files.map(itemFor));
  const [open, setOpen] = useState<string | undefined>(files.length === 1 ? `0-${files[0].name}` : undefined);
  const [changing, setChanging] = useState(false);
  const [which, setWhich] = useState(false);
  const [all, setAll] = useState(false);
  const started = useRef(false);
  const latest = useRef(items);
  latest.current = items;

  const update = (key: string, patch: Partial<Item>) => setItems((now) => now.map((i) => (i.key === key ? { ...i, ...patch } : i)));

  /** Reads and plans one file, into the type it was dropped on when that's one the person may import into, or the one the
   * person chose before saying the file is read another way. */
  const planOne = async (item: Item, wanted = into) => {
    try {
      const sent = item.sent ?? (await given(item.file));
      const plan = await planFor(sent, item.how);
      let type = plan.into ?? (plan.draft ? NEW : undefined);
      let checked = plan.checked;
      if (wanted && wanted !== plan.into && plan.types.some((x) => x.type === wanted)) {
        type = wanted;
        checked = await dryRun(sent, wanted, null, "", {}, item.how);
      } else if (wanted === NEW && plan.may_change) type = NEW;
      const draft = plan.draft ?? (type === NEW ? await draftFor(sent, item.how) : undefined);
      update(item.key, { sent, plan, type, checked, byHand: Boolean(checked?.unmapped.length), adds: [], picks: {}, draft, state: "planned", busy: undefined });
    } catch (error) {
      update(item.key, item.sent ? { busy: undefined, problem: describe(error) } : { state: "failed", problem: describe(error) });
    }
  };

  /** Reads a file again the way the person says it's read. Its columns are others then, so it's planned afresh. */
  const reread = (item: Item, how: How) => {
    const next = { ...item, how: { ...item.how, dates: undefined, ...how } };
    update(item.key, { how: next.how, busy: t("Reading {file}…", { file: item.file.name }), problem: undefined, seen: true });
    void planOne(next, item.type);
  };

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    // A few at a time, so fifty files don't all ask at once.
    const waiting = [...latest.current];
    const next = async () => {
      for (let item = waiting.shift(); item; item = waiting.shift()) await planOne(item);
    };
    void Promise.all([next(), next(), next()]);
    // Once, for the files it was opened with.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Matches a file again after a change, without importing. */
  const recheck = async (item: Item, change: Change) => {
    if (!item.sent) return;
    const how = change.how ?? item.how;
    const type = change.type ?? item.type;
    update(item.key, { busy: t("Reading {file}…", { file: item.file.name }), problem: undefined, seen: true });
    try {
      if (type === NEW) {
        const draft = item.draft ?? (await draftFor(item.sent, how));
        update(item.key, { type, draft, adds: [], busy: undefined });
      } else if (type) {
        const picks = change.type ? {} : change.picks ?? item.picks;
        const checked = await dryRun(item.sent, type, "columns" in change ? change.columns : item.checked?.mapping, change.currency ?? item.currency, picks, how);
        update(item.key, { type, checked, picks, how, ...(change.type ? { byHand: Boolean(checked.unmapped.length), adds: [] } : {}), busy: undefined });
      }
    } catch (error) {
      update(item.key, { busy: undefined, problem: describe(error) });
    }
  };

  /** Brings one file in as it's planned. A new type that an earlier file of the drop made takes this one too. */
  const goOne = async (item: Item, created: Set<string>) => {
    update(item.key, { ...item, state: "working", problem: undefined, busy: item.type === NEW ? t("Creating {type}…", { type: item.draft?.type.trim() ?? "" }) : item.adds.length ? t("Adding {fields}…", { fields: item.adds.join(", ") }) : t("Importing…") });
    const after = await bringIn(item, created);
    update(item.key, after);
    if (after.state === "done" && after.outcome) onImported?.(after.file, after.outcome);
  };

  const importAll = async () => {
    setAll(true);
    const created = new Set<string>();
    for (const item of latest.current.filter((i) => readiness(i) === "ready")) {
      const current = latest.current.find((i) => i.key === item.key);
      if (current && readiness(current) === "ready") await goOne(current, created);
    }
    setAll(false);
  };

  const item = items.find((i) => i.key === open);
  const many = items.length > 1;
  const working = all || items.some((i) => i.state === "working");
  const ready = items.filter((i) => readiness(i) === "ready");

  // One file, as Sepia matched it.
  const detail = item ? <Detail item={item} which={which} setWhich={setWhich} onRecheck={(change) => void recheck(item, change)} onReread={(how) => reread(item, how)} onUpdate={(patch) => update(item.key, patch)} /> : null;

  const title = item ? whereTo(item) ?? t("Bring in a spreadsheet") : t("Bring in {n} spreadsheets", { n: formatNumber(items.length) });

  const choices = item?.plan ? [...item.plan.types.map((x) => ({ value: x.type, label: typeLabel(x.type) })), ...(item.plan.may_change ? [{ value: NEW, label: t("A new type") }] : [])] : [];
  const description =
    item?.plan && item.state === "planned" ? (
      <span className="sd-top">
        {item.type === NEW ? <span className="tag" data-new="">{t("New type")}</span> : null}
        <span>{t("{rows} from {file}", { rows: plural(item.plan.file.rows, t("row"), t("rows")), file: item.plan.file.name })}</span>
        {choices.length > 1 ? (
          changing ? (
            <Select size="s" aria-label={t("Type")} value={item.type ?? ""} onChange={(v) => { setChanging(false); void recheck(item, { type: v, columns: null }); }} options={choices} />
          ) : (
            <button type="button" className="link" onClick={() => setChanging(true)} data-change="">{t("Choose another")}</button>
          )
        ) : null}
      </span>
    ) : undefined;

  const finished = items.every((i) => i.state === "done" || readiness(i) === "nothing" || i.state === "failed");
  const r = item ? readiness(item) : undefined;
  const primary = item ? (
    item.state === "done" && item.outcome ? (
      many || onImported ? null : <Button variant="primary" data-go="" onClick={() => { onClose(); navigate(listHref(item.outcome!.type, {})); }}>{t("Open {types}", { types: typePlural(item.outcome.type) })}</Button>
    ) : item.state === "planned" && item.type ? (
      <Button variant="primary" data-go="" disabled={Boolean(item.busy) || working || asks(item) || (r !== "ready" && r !== "look") || (item.type === NEW ? !item.draft?.type.trim() || !rowsFor(item.draft) : !item.checked?.ready || !item.checked.counts?.new)} onClick={() => void goOne({ ...item, seen: true }, new Set())}>
        {item.type === NEW && item.draft
          ? t("Create {type} and import {n}", { type: item.draft.type.trim(), n: formatNumber(rowsFor(item.draft)) })
          : item.adds.length > 1
            ? t("Add {fields} fields and import {n}", { fields: item.adds.length, n: formatNumber(item.checked?.counts?.new ?? 0) })
            : item.adds.length
              ? t("Add 1 field and import {n}", { n: formatNumber(item.checked?.counts?.new ?? 0) })
              : t("Import {n}", { n: formatNumber(item.checked?.counts?.new ?? 0) })}
      </Button>
    ) : null
  ) : finished && !ready.length ? null : (
    <Button variant="primary" data-go="" disabled={working || !ready.length} onClick={() => void importAll()}>
      {t("Import all {n}", { n: formatNumber(ready.length) })}
    </Button>
  );
  return (
    <Dialog
      open
      onOpenChange={(next) => (next || working ? undefined : onClose())}
      title={title}
      description={description}
      className="sd"
      dataSheet="sheet-drop"
      footer={
        <>
          {item && many ? <Button variant="ghost" disabled={working} onClick={() => { setOpen(undefined); setChanging(false); setWhich(false); update(item.key, { seen: true }); }} data-back="">{t("All files")}</Button> : null}
          <span className="grow" />
          <Button disabled={working} onClick={onClose} data-cancel="">{finished || items.some((i) => i.state === "done") ? t("Close") : t("Cancel")}</Button>
          {primary}
        </>
      }
    >
      {item ? detail : (
        <ul className="card rows sd-queue" aria-label={t("Files")}>
          {items.map((i) => (
            <li key={i.key} data-file={i.file.name} data-state={readiness(i)}>
              <QueueRow item={i} onOpen={() => { setOpen(i.key); setChanging(false); setWhich(false); }} />
            </li>
          ))}
        </ul>
      )}
    </Dialog>
  );
}

/** A file in the queue: what Sepia will do with it, and whether it's ready. */
/** The type a file goes into as planned: the one it fits, or the one drafted from it. */
export function typeFor(item: Item): string | undefined {
  return item.type === NEW ? (item.draft ? pascalish(item.draft.type) : undefined) : item.type;
}

export function QueueRow({ item, onOpen }: { item: Item; onOpen: () => void }) {
  const r = readiness(item);
  const c = item.checked;
  const what =
    r === "reading" ? t("Reading…")
    : item.state === "done" && item.outcome ? t("{records} are in", { records: plural(item.outcome.done, lower(typeLabel(item.outcome.type)), lower(typePlural(item.outcome.type))) })
    : item.state === "working" ? item.busy ?? t("Importing…")
    : item.problem ? item.problem
    : item.type === NEW && item.draft ? t("{records}, a new type", { records: plural(rowsFor(item.draft), lower(typeLabel(pascalish(item.draft.type))), lower(typePlural(pascalish(item.draft.type)))) })
    : item.type && c ? (c.counts?.new ? plural(c.counts.new, lower(typeLabel(item.type)), lower(typePlural(item.type))) : t("Nothing new for {types}", { types: lower(typePlural(item.type)) }))
    : t("No type you may import into fits this file.");
  const mark =
    item.problem && r === "ready" ? <span className="sd-look">{t("Try again")}</span>
    : r === "ready" ? <span className="meta">{t("Ready")}</span>
    : r === "look" ? <span className="sd-look">{t("Needs a look")}</span>
    : r === "done" ? <IconCheck size={16} className="sd-done-mark" aria-label={t("Done")} />
    : r === "reading" || r === "working" ? <span className="spinner" aria-hidden="true" />
    : null;
  return (
    <button type="button" className="row" onClick={onOpen} disabled={r === "reading" || r === "working" || r === "failed"}>
      <span className="grow">
        <span className="row-title truncate" title={item.file.name}>{whereTo(item) ?? item.file.name}</span>
        <span className={item.problem && item.state !== "working" ? "row-sub problem" : "row-sub"}>{what}</span>
      </span>
      {mark}
    </button>
  );
}

/** A type's name as typed, the way Sepia writes it: "kiln batch" is KilnBatch. */
const pascalish = (text: string) => text.trim().split(/[^\p{L}\p{M}\p{N}]+/u).filter(Boolean).map((w) => w.charAt(0).toUpperCase() + w.slice(1)).join("");

/** One file, as Sepia matched it: the columns that match as a quiet list, and only the rest asking anything. */
function Detail({ item, which, setWhich, onRecheck, onReread, onUpdate }: {
  item: Item;
  which: boolean;
  setWhich: (which: boolean) => void;
  onRecheck: (change: Change) => void;
  onReread: (how: How) => void;
  onUpdate: (patch: Partial<Item>) => void;
}) {
  const [choosing, setChoosing] = useState<string>();
  const c = item.checked;
  const counts = c?.counts;
  const byColumn = Object.fromEntries(Object.entries({ ...(c ? takenToo(c) : {}), ...(c?.mapping ?? {}) }).map(([p, col]) => [col, p]));
  const mapped = (c?.columns ?? []).filter((col) => byColumn[col]);
  const unmatched = c ? unmatchedOf(c) : [];
  const mayAdd = Boolean(c?.may_change);
  const example = (col: string) => c?.profile.find((p) => p.name === col)?.examples.join(", ");
  // A list's values as they're read: the person's choice, else Sepia's.
  const valuesOf = (field: string) => ({ ...(c?.values?.[field] ?? {}), ...(item.picks[field] ?? {}) });
  const renamed = (field: string) => Object.entries(valuesOf(field)).filter((e): e is [string, string] => e[1] !== null);
  const none = (field: string) => Object.entries(c?.values?.[field] ?? {}).filter(([, to]) => to === null).map(([v]) => v);
  const pick = (field: string, value: string, to: string) => {
    const picks = { ...item.picks, [field]: { ...(item.picks[field] ?? {}), [value]: to || null } };
    onUpdate({ picks, seen: true });
    onRecheck({ picks });
  };
  // Where a needed field had no column, each column's field is the person's to choose, from those nothing else fills.
  const fieldFor = (col: string, to: string) => {
    if (!c) return;
    const columns = Object.fromEntries(Object.entries(c.mapping).filter(([p, was]) => was !== col && p !== to));
    onUpdate({ adds: item.adds.filter((x) => x !== col || to === "+").concat(to === "+" && !item.adds.includes(col) ? [col] : []), seen: true });
    if (to && to !== "+") columns[to] = col;
    if (JSON.stringify(columns) !== JSON.stringify(c.mapping)) onRecheck({ columns });
  };
  const fieldPick = (col: string) => (
    <Pick
      label={t("Field for {column}", { column: col })}
      value={item.adds.includes(col) ? "+" : c && byColumn[col] && c.mapping[byColumn[col]] === col ? byColumn[col] : ""}
      onChange={(to) => fieldFor(col, to)}
      options={[
        { value: "", label: t("Ignore") },
        ...(mayAdd ? [{ value: "+", label: t("Add as a field") }] : []),
        ...(c?.import.params ?? []).filter((p) => !c?.mapping[p.name] || c.mapping[p.name] === col).map((p) => ({ value: p.name, label: words(p.name) })),
      ]}
    />
  );
  const r = readiness(item);
  return (
    <div className="sd-body" data-stage={item.state === "planned" ? (item.type === NEW ? "new" : item.type ? "existing" : "nothing") : item.state} data-into={item.state === "planned" && item.type !== NEW ? item.type : undefined}>
      {item.state === "reading" || item.state === "working" ? (
        <div className="sd-reading"><span className="spinner" aria-hidden="true" /><span>{item.busy ?? t("Reading {file}…", { file: item.file.name })}</span></div>
      ) : null}

      {r === "nothing" && !item.type ? <p className="soft">{t("No type you may import into fits this file.")}</p> : null}

      {item.state === "planned" && item.type ? <HowRead item={item} onRecheck={onRecheck} onReread={onReread} onUpdate={onUpdate} /> : null}

      {item.state === "planned" && item.type && item.type !== NEW && c ? (
        <>
          <ul className="sd-list sd-map" aria-label={t("Columns")}>
            {mapped.map((col) => (
              <li key={col} data-column={col} data-field={byColumn[col]}>
                <span className="truncate">{col}</span>
                <span className="sd-arrow" aria-hidden="true">→</span>
                {item.byHand && c.mapping[byColumn[col]] === col ? fieldPick(col) : <span className="truncate">{words(byColumn[col])}</span>}
                <span className="meta truncate" data-said>{renamed(byColumn[col]).length ? renamed(byColumn[col]).map(([v, to]) => `${v} → ${words(to)}`).join(", ") : example(col)}</span>
              </li>
            ))}
            {unmatched.map((col) => (
              <li key={col} data-column={col} data-unmatched="">
                <span className="truncate">{col}</span>
                <span className="sd-arrow" aria-hidden="true">→</span>
                {item.byHand ? (
                  fieldPick(col)
                ) : mayAdd ? (
                  <Segmented
                    size="s"
                    aria-label={col}
                    value={item.adds.includes(col) ? "add" : "ignore"}
                    onChange={(v) => onUpdate({ seen: true, adds: v === "add" ? [...item.adds.filter((x) => x !== col), col] : item.adds.filter((x) => x !== col) })}
                    options={[{ value: "ignore", label: t("Ignore") }, { value: "add", label: t("Add as a field") }]}
                  />
                ) : (
                  <span className="soft">{t("Not imported")}</span>
                )}
                <span className="meta truncate" data-said>{example(col)}</span>
              </li>
            ))}
          </ul>
          {Object.keys(c.values ?? {}).filter((field) => byColumn[c.mapping?.[field] ?? takenToo(c)[field]] && none(field).length).map((field) => (
            <div key={field} className="sd-left" data-left-values={field}>
              <p className="small">
                <span className="soft">{t("{field}: no match for {values}", { field: words(field), values: none(field).slice(0, 4).join(", ") + (none(field).length > 4 ? ", …" : "") })}</span>{" "}
                <button type="button" className="link" onClick={() => setChoosing(choosing === field ? undefined : field)} data-choose={field}>{choosing === field ? t("Hide") : t("Choose")}</button>
              </p>
              {choosing === field ? (
                <ul className="sd-list sd-map" aria-label={t("Values of {field}", { field: words(field) })}>
                  {none(field).map((v) => (
                    <li key={v} data-value={v}>
                      <span className="truncate">{v}</span>
                      <span className="sd-arrow" aria-hidden="true">→</span>
                      <Pick soft label={t("{value} as {field}", { value: v, field: words(field) })} value={valuesOf(field)[v] ?? ""} onChange={(to) => pick(field, v, to)} options={[{ value: "", label: t("Leave empty") }, ...(c.allowed?.[field] ?? []).map((a) => ({ value: a, label: words(a) }))]} />
                      <span />
                    </li>
                  ))}
                </ul>
              ) : null}
            </div>
          ))}
          {c.unmapped.map((p) => (
            <p key={p} className="small" data-needs={p}>
              <span className="problem">{t("{field} needs a column", { field: words(p) })}</span>{" "}
              {item.byHand ? null : <Pick label={t("Column for {field}", { field: words(p) })} value="" onChange={(col) => col && onRecheck({ columns: { ...(c.mapping ?? {}), [p]: col } })} options={[{ value: "", label: t("Choose") }, ...unmatched.map((col) => ({ value: col, label: col }))]} />}
            </p>
          ))}
          {counts ? (
            <div className="sd-sum" data-counts="">
              <p>
                <b>{t("{n} new", { n: formatNumber(counts.new) })}</b>
                {counts.duplicate ? ` · ${t("{n} already there", { n: formatNumber(counts.duplicate) })}` : ""}
                {counts.repeated ? ` · ${t("{n} repeated", { n: formatNumber(counts.repeated) })}` : ""}
                {counts.problem ? (
                  <>
                    {" · "}
                    {t("{n} can't be made", { n: formatNumber(counts.problem) })}{" "}
                    <button type="button" className="link" onClick={() => setWhich(!which)} data-which="">{which ? t("Hide") : t("See which")}</button>
                  </>
                ) : null}
              </p>
              {which ? <Left left={(c.problems ?? []).map((p) => ({ row: p.row, why: p.problem }))} /> : null}
              {c.import.params.some((p) => p.type === "money" && c.mapping?.[p.name]) && counts.problem ? (
                <TextInput className="sd-currency" value={item.currency} placeholder="EUR" aria-label={t("Currency")} onChange={(e) => onUpdate({ currency: e.target.value.toUpperCase().slice(0, 3) })} onBlur={() => onRecheck({ currency: item.currency })} />
              ) : null}
            </div>
          ) : null}
        </>
      ) : null}

      {item.state === "planned" && item.type === NEW && item.draft ? <NewTypeFields draft={item.draft} onChange={(draft) => onUpdate({ draft, seen: true })} /> : null}

      {item.state === "done" && item.outcome ? (
        <div className="sd-done" data-done={item.outcome.done}>
          <p className="h3">{t("{records} are in", { records: plural(item.outcome.done, typeLabel(item.outcome.type), typePlural(item.outcome.type)) })}</p>
          {item.outcome.waiting ? <p className="soft small">{t("{n} wait for approval in Decisions.", { n: formatNumber(item.outcome.waiting) })}</p> : null}
          {item.outcome.left.length ? (
            <>
              <p className="soft small">
                {item.outcome.left.length === 1 ? t("1 row wasn't made.") : t("{n} rows weren't made.", { n: formatNumber(item.outcome.left.length) })}{" "}
                <button type="button" className="link" onClick={() => setWhich(!which)} data-which="">{which ? t("Hide") : t("See which")}</button>
              </p>
              {which ? <Left left={item.outcome.left} /> : null}
            </>
          ) : null}
        </div>
      ) : null}

      {item.problem ? <p className="problem" role="alert">{item.problem}</p> : null}
      {item.busy && item.state === "planned" ? <p className="meta" aria-busy="true">{item.busy}</p> : null}
    </div>
  );
}

/** What Sepia worked out about a file, in one quiet line, and above it the only things it can't know: which encoding
 * reads right, and which number of a column's dates is the day. */
function HowRead({ item, onRecheck, onReread, onUpdate }: { item: Item; onRecheck: (change: Change) => void; onReread: (how: How) => void; onUpdate: (patch: Partial<Item>) => void }) {
  const [moving, setMoving] = useState(false);
  const f = item.plan?.file;
  if (!f) return null;
  const c = item.type === NEW ? undefined : item.checked;
  const rowsOf = (s: NonNullable<Some>) => s.rows.slice(0, 3).join(", ") + (s.count > 3 ? ", …" : "");
  const empties = c ? (c.nothing ?? []).map((n) => n.text) : [...new Set((item.plan?.profile ?? []).flatMap((p) => p.nothing ?? []))].slice(0, 5);
  // Columns named from row 1 need no word, unless some of its cells are empty and it may not be the header.
  const odd = f.header_row !== undefined && (f.header_row !== 1 || (item.plan?.profile ?? []).some((p) => /^Column \d+$/.test(p.name)));
  const notes = [
    empties.length ? t("{values} read as empty", { values: empties.join(", ") }) : "",
    f.total_row ? t("Row {row} is a total, so it's left out", { row: f.total_row }) : "",
    f.hidden ? (f.hidden.count === 1 ? t("Invisible characters taken out of row {row}", { row: rowsOf(f.hidden) }) : t("Invisible characters taken out of rows {rows}", { rows: rowsOf(f.hidden) })) : "",
    f.quotes ? (f.quotes.count === 1 ? t("A stray quote in row {row} kept as text", { row: rowsOf(f.quotes) }) : t("Stray quotes in rows {rows} kept as text", { rows: rowsOf(f.quotes) })) : "",
  ].filter(Boolean);
  const days = daysAsked(item);
  if (!f.encodings?.length && !days.length && !f.left_out && !odd && !notes.length) return null;
  const pickDays = (column: string, first: "day" | "month") => {
    const how = { ...item.how, dates: { ...(item.how.dates ?? {}), [column]: first } };
    onUpdate({ how, seen: true });
    if (item.type !== NEW) onRecheck({ how });
  };
  return (
    <div className="sd-left" data-how="">
      {f.encodings?.length ? (
        <div className="sd-ask" data-ask="encoding">
          <span>{t("Which reads right?")}</span>
          <Segmented size="s" aria-label={t("Which reads right?")} value="" onChange={(encoding) => onReread({ encoding })} options={f.encodings.map((e) => ({ value: e.encoding, label: e.sample }))} />
        </div>
      ) : null}
      {days.map((d) => (
        <div key={d.column} className="sd-ask" data-ask="dates" data-column={d.column}>
          <span>{t("{column}: which day is {example}?", { column: d.column, example: d.example })}</span>
          <Segmented size="s" aria-label={d.column} value={d.given ?? ""} onChange={(first) => pickDays(d.column, first === "day" ? "day" : "month")} options={[{ value: "day", label: d.day ? formatDate(d.day) : t("Day first") }, { value: "month", label: d.month ? formatDate(d.month) : t("Month first") }]} />
        </div>
      ))}
      {f.left_out ? <p className="small" data-left-out={f.left_out}>{t("Only the first {n} rows come in, and {left} are left out. Split the file to bring in the rest.", { n: formatNumber(f.rows), left: formatNumber(f.left_out) })}</p> : null}
      {odd ? (
        <p className="small soft" data-header={f.header_row}>
          {f.header_row ? t("Columns named by row {row}.", { row: f.header_row }) : t("This file has no header row.")}{" "}
          {moving ? (
            <Pick
              label={t("Row with the columns' names")}
              value={String(f.header_row ?? 1)}
              onChange={(row) => { setMoving(false); onReread({ header_row: Number(row) }); }}
              options={[...(f.first_rows ?? []).map((r) => ({ value: String(r.row), label: `${r.row}: ${r.cells.filter(Boolean).slice(0, 4).join(", ")}` })), { value: "0", label: t("No header row") }]}
            />
          ) : (
            <button type="button" className="link" onClick={() => setMoving(true)} data-move-header="">{t("Change")}</button>
          )}
        </p>
      ) : null}
      {notes.length ? <p className="small soft" data-notes="">{notes.join(" · ")}</p> : null}
    </div>
  );
}

/** A page that takes dropped spreadsheets: drag over it, and it's outlined; drop files, and `onFiles` has them. */
export function useSheetDrop(onFiles: (files: File[]) => void) {
  const [over, setOver] = useState(false);
  const holdsFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes("Files");
  return {
    over,
    props: {
      onDragOver: (e: DragEvent) => {
        if (!holdsFiles(e)) return;
        e.preventDefault();
        setOver(true);
      },
      onDragLeave: (e: DragEvent) => {
        if (e.currentTarget === e.target) setOver(false);
      },
      onDrop: (e: DragEvent) => {
        if (!holdsFiles(e)) return;
        e.preventDefault();
        setOver(false);
        const files = Array.from(e.dataTransfer.files);
        if (files.length) onFiles(files);
      },
    },
  };
}
