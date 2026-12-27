// What a record says of itself, each thing once: its choices as tags by its name, its main numbers as figures across the
// page, and the rest down one card, with what's empty behind a click.

import { useState, type ReactNode } from "react";
import { IconX } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { describe, useTry } from "../load";
import { formatDate, formatShare, formatStamp, idOf, isDateLike, label, plural, typeLabel, typeOf } from "../format";
import { t } from "../i18n";
import { RecordLink, SheetLink, Value } from "../components/Value";
import { Badge, Button, Field, Popover, TextInput } from "../ui";
import { SourceMark } from "../components/Quote";
import { DocumentSays } from "../components/FactView";
import { Block, More, Withheld } from "../components/RecordParts";
import { UndoMerge } from "./DossierTimeline";
import type { ActionRecord, Measure, OtherName, SemanticObject, SemanticValue, ValueSource } from "./DossierTypes";
import { plainText } from "../values";

/** One thing a record says of itself: a value it holds, or one worked out from it. */
export type Entry = { name: string; shown: unknown; unit?: string; values?: string[]; held?: SemanticValue; worked?: Measure };

/** Where each thing on the page goes, so none is shown twice. */
export type Placed = { title?: Entry; tags: Entry[]; figures: Entry[]; rows: Entry[]; more: Entry[] };

const MOST_FIGURES = 4;
const MOST_TAGS = 4;

const isEmpty = (value: unknown) => value === null || value === undefined || value === "" || (Array.isArray(value) && value.length === 0);
const isMoney = (value: unknown) => typeof value === "object" && value !== null && "amount" in value;
const isFigure = (value: unknown) => typeof value === "number" || isMoney(value) || (typeof value === "string" && isDateLike(value));
/** A value with a mark of its own, for where it was read or what a document says, needs a row to carry it. */
const isMarked = (e: Entry) => Boolean(e.held?.read_from || e.held?.document_says || e.held?.erased);

/** Places everything a record says: what its model names first leads, then its key properties, then the rest as given. */
export function placed(r: SemanticObject, type?: TypeInfo): Placed {
  const member = (name: string) => type?.members.find((m) => m.name === name);
  const all: Entry[] = [
    ...(r.values?.values ?? []).map((v): Entry => ({ name: v.name, shown: v.read_from?.state === "to_confirm" ? v.read_from.value : v.value, unit: v.unit, values: member(v.name)?.values, held: v })),
    ...(r.measures?.measures ?? []).filter((m) => m.name !== "label").map((m): Entry => ({ name: m.name, shown: m.value, unit: m.unit, worked: m })),
  ];
  const title = all.find((e) => e.held && e.name === type?.title && !isMarked(e));
  const first = type?.shows_first?.measures ?? [];
  const keys = type?.key_properties ?? [];
  const rank = (e: Entry) => {
    if (first.includes(e.name)) return first.indexOf(e.name);
    return keys.includes(e.name) ? first.length + keys.indexOf(e.name) : 1000;
  };
  const rest = all.filter((e) => e !== title).sort((a, b) => rank(a) - rank(b));
  const leads = (e: Entry) => rank(e) < 1000;
  const tags = rest.filter((e) => !isMarked(e) && (e.worked ? e.shown === true : leads(e) && typeof e.shown === "string" && Boolean(e.values?.includes(e.shown)))).slice(0, MOST_TAGS);
  const figures = rest.filter((e) => !isMarked(e) && !tags.includes(e) && isFigure(e.shown) && (leads(e) || e.worked)).slice(0, MOST_FIGURES);
  // One number alone isn't worth a band across the page.
  if (figures.length === 1) figures.length = 0;
  const left = rest.filter((e) => !tags.includes(e) && !figures.includes(e));
  const says = (e: Entry) => isMarked(e) || !(isEmpty(e.shown) || (e.worked && e.shown === false));
  return { title, tags, figures, rows: left.filter(says), more: left.filter((e) => !says(e)) };
}

/** Where one value came from, as the binding read it: its table and column, or that it was worked out. */
function sourceText(s: ValueSource | undefined): string {
  if (!s) return "";
  const table = s.table ? s.table.split(".").pop() : undefined;
  if (s.column) return table ? `${table}.${s.column}` : `${s.system}: ${s.column}`;
  if (s.worked_out) return t("{name} (computed)", { name: table ?? s.system });
  return s.system;
}

const readText = (m: Measure) => (m.read.tool === "compute" ? t("Computed by {name}", { name: String(m.read.args.function) }) : t("Count of {name}", { name: String(m.read.args.link) }));

/** When a value last changed. One that never has says nothing. */
const changedText = (v: SemanticValue) => (!v.first_read && v.changed_at ? formatStamp(v.changed_at) : "");

/** Where a value came from, one click away: its meaning, its source, and what each system holds for it. */
function Cited({ e, trigger, children }: { e: Entry; trigger: ReactNode; children?: ReactNode }) {
  const v = e.held;
  const src = sourceText(v?.source);
  const changed = v ? changedText(v) : "";
  const meaning = v?.meaning ?? e.worked?.meaning;
  return (
    <Popover trigger={trigger}>
      <div className="dossier-cite">
        <b>{label(e.name, e.unit)}</b>
        {meaning ? <p className="soft small">{meaning}</p> : null}
        {src ? <p className="source">{src}{v?.source?.system && v.source.table ? ` (${v.source.system})` : ""}</p> : null}
        {changed ? <p className="meta">{changed}</p> : null}
        {e.worked ? <p className="meta">{readText(e.worked)}</p> : null}
        {e.worked ? <p className="source">{e.worked.part}</p> : null}
        {v?.by_source && v.by_source.length > 1 ? (
          <ul className="dossier-offers" aria-label={t("What each system holds for {name}", { name: label(e.name, e.unit) })}>
            {v.by_source.map((o) => (
              <li key={o.row} className="meta">
                <span className="source">{o.system}</span> <Value value={o.value} unit={e.unit} />
                {o.won ? <span className="dossier-won"> · {t("used")}</span> : null}
              </li>
            ))}
          </ul>
        ) : null}
        {children}
      </div>
    </Popover>
  );
}

/** What else a record is called, behind its name: people add one, or take one off, and search and documents know it by it. */
function OtherNames({ object, names, onChanged }: { object: string; names: OtherName[]; onChanged: () => void }) {
  const [name, setName] = useState("");
  const { busy, problem, attempt } = useTry();
  const change = (args: { name: string; remove?: boolean }) =>
    attempt(async () => {
      await tool("set_other_name", { object, ...args });
      setName("");
      onChanged();
    });
  return (
    <form className="other-names" onSubmit={(e) => { e.preventDefault(); if (name.trim()) void change({ name }); }}>
      {names.map((n) => (
        <span className="btn-row" key={plainText(n.name)}>
          <span className="grow">{plainText(n.name)}</span>
          <Button variant="ghost" size="s" type="button" disabled={busy} label={t("Remove {name}", { name: plainText(n.name) })} icon={<IconX size={14} aria-hidden="true" />} onClick={() => change({ name: plainText(n.name), remove: true })} />
        </span>
      ))}
      <Field label={t("Also called")}>
        <TextInput value={name} maxLength={120} onChange={(e) => setName(e.target.value)} />
      </Field>
      {name.trim() ? <Button size="s" type="submit" disabled={busy}>{t("Add")}</Button> : null}
      {problem ? <p className="small" role="alert">{problem}</p> : null}
    </form>
  );
}

/** The record's name, which opens where it came from and what else it's called. `onNames` reads the record again once
 * its other names change; without it, nobody may change them here. */
export function RecordName({ r, e, object, onNames }: { r: SemanticObject; e?: Entry; object: string; onNames?: () => void }) {
  if (r.identity.erased?.title) return <h1 className="h1"><span className="erased">{t("Erased")}</span></h1>;
  const name = <Value value={r.identity.title} />;
  if (!e) return <h1 className="h1">{name}</h1>;
  return (
    <h1 className="h1">
      <Cited e={e} trigger={<button type="button" className="record-name" data-value={e.name}>{name}</button>}>
        {onNames ? <OtherNames object={object} names={r.identity.other_names ?? []} onChanged={onNames} /> : null}
      </Cited>
    </h1>
  );
}

function tagText(e: Entry): string {
  if (e.held) return label(String(e.shown));
  const text = label(e.name);
  return text.startsWith("Is ") ? text.slice(3, 4).toUpperCase() + text.slice(4) : text;
}

/** What the record is right now, by its name: its status, and what's true of it, such as being late. */
export function Tags({ tags }: { tags: Entry[] }) {
  if (!tags.length) return null;
  return (
    <span className="record-tags" role="group" aria-label={t("Status")}>
      {tags.map((e) => (
        <Cited key={e.name} e={e} trigger={<button type="button" className="tag" data-value={e.name} aria-label={t("{name}: source", { name: tagText(e) })}>{tagText(e)}</button>} />
      ))}
    </span>
  );
}

/** The record's main numbers, in one band. */
export function Figures({ figures }: { figures: Entry[] }) {
  if (!figures.length) return null;
  return (
    <section className="card record-figures" aria-label={t("Measures")} data-section="measures">
      {figures.map((e) => (
        <Cited
          key={e.name}
          e={e}
          trigger={
            <button type="button" className="record-figure" data-value={e.name} aria-label={t("{name}: source", { name: label(e.name, e.unit) })}>
              <span className="figure-label">{label(e.name, e.unit)}</span>
              <span className="figure-value"><Value value={e.shown} unit={e.unit} /></span>
            </button>
          }
        />
      ))}
    </section>
  );
}

/** One line of the details: a name and its value, which opens where it came from. */
function Fact({ e, sources, object }: { e: Entry; sources: boolean; object: string }) {
  const v = e.held;
  const read = v?.read_from;
  const waiting = read?.state === "to_confirm";
  const from = v ? [sourceText(v.source), changedText(v)].filter(Boolean).join(" · ") : e.worked ? readText(e.worked) : "";
  const line = (
    <>
      <span className="fact-name">{label(e.name, e.unit)}</span>
      <span className="fact-value">
        {v?.erased ? <span className="erased" data-erased>{t("Erased")}</span> : waiting ? <span className="read-value" data-to-confirm><Value value={e.shown} unit={e.unit} /></span> : <Value value={e.shown} unit={e.unit} values={e.values} />}
        {sources && from ? <span className="fact-from">{from}</span> : null}
      </span>
    </>
  );
  const cited = (trigger: ReactNode) => (
    <Cited e={e} trigger={trigger}>
      {waiting ? <p className="meta">{t("Now")}: <Value value={v?.value} unit={e.unit} /></p> : null}
    </Cited>
  );
  if (!read && !v?.document_says) return cited(<button type="button" className="fact" data-value={e.name}>{line}</button>);
  // A value read from a document carries a mark of where, which opens the document beside the record. One a document says
  // otherwise about says what, and leads to where it's decided.
  return (
    <div data-value={e.name} data-read={read?.state}>
      {cited(<button type="button" className="fact">{line}</button>)}
      <div className="fact-marks">
        {v?.document_says ? <DocumentSays says={v.document_says} object={object} unit={e.unit} values={e.values} /> : null}
        {read ? <SourceMark quote={read.quote} value={e.name} /> : null}
        {waiting ? <Badge tone="decide">{t("To confirm")}</Badge> : null}
      </div>
    </div>
  );
}

/** What the record holds, down one card: the records it belongs to, then its values, then what else it's known as. */
export function Details({ r, me, object, rows, more, past, onChanged }: { r: SemanticObject; me: Me; object: string; rows: Entry[]; more: Entry[]; past: boolean; onChanged: () => void }) {
  const [sources, setSources] = useState(false);
  const [all, setAll] = useState(false);
  const ones = (r.links?.links ?? []).filter((l) => l.cardinality === "one" && l.to && l.first.length > 0);
  const merges = r.identity.merges ?? [];
  const matches = r.identity.confirmed_matches ?? [];
  const withheld = [
    r.values?.withheld ? plural(r.values.withheld, t("value"), t("values")) : null,
    r.measures?.withheld ? plural(r.measures.withheld, t("measure"), t("measures")) : null,
    r.links?.withheld ? plural(r.links.withheld, t("link"), t("links")) : null,
  ].filter(Boolean).join(", ");
  if (!rows.length && !more.length && !ones.length && !merges.length && !matches.length && !withheld) return null;
  // With nothing filled in, what's empty is all there is to say.
  const open = all || (!rows.length && !ones.length);
  const who = (by: string | null | undefined, at: string | null | undefined, sync: boolean) => [by ?? (sync ? t("By the sync") : null), at ? formatStamp(at) : null].filter(Boolean).join(" · ");
  return (
    <Block
      title={t("Details")}
      className="record-details"
      data-section="values"
      end={<Button variant="ghost" size="s" aria-pressed={sources} onClick={() => setSources((s) => !s)}>{sources ? t("Hide sources") : t("Sources")}</Button>}
    >
      <div className="facts">
        {ones.map((l) => {
          const to = l.first[0];
          const from = [to.from?.source ?? null, to.from?.since ? t("since {date}", { date: formatDate(to.from.since) }) : null].filter(Boolean).join(" · ");
          return (
            <SheetLink key={l.link} className="fact" object={to.object} data-link={l.link}>
              <span className="fact-name" title={l.meaning}>{label(l.link)}</span>
              <span className="fact-value">
                <Value value={to.title} />
                {sources && from ? <span className="fact-from">{from}</span> : null}
              </span>
            </SheetLink>
          );
        })}
        {[...rows, ...(open ? more : [])].map((e) => <Fact key={e.name} e={e} sources={sources} object={object} />)}
        {merges.map((m) => (
          <div className="fact" key={m.object} data-merged={m.object}>
            <span className="fact-name">{t("Merged with")}</span>
            <span className="fact-value">
              {idOf(m.object)}
              <span className="fact-from">{who(m.by, m.at, true)}</span>
              {m.can_undo && !past ? <UndoMerge object={object} merged={m.object} onDone={onChanged} /> : null}
            </span>
          </div>
        ))}
        {matches.map((m) => {
          const other = m.from === object ? m.to : m.from;
          return (
            <div className="fact" key={m.match} data-confirmed-match={m.match}>
              <span className="fact-name">{t("Same as")}</span>
              <span className="fact-value">
                <RecordLink object={other} />
                <span className="fact-from">{[typeLabel(typeOf(other)), who(m.by, m.at, false)].filter(Boolean).join(" · ")}</span>
                {m.why ? <span className="fact-from"><Value value={m.why} /></span> : null}
              </span>
            </div>
          );
        })}
      </div>
      {more.length && (rows.length || ones.length) ? <More onClick={() => setAll((a) => !a)}>{open ? t("Show less") : t("{n} more", { n: more.length })}</More> : null}
      {withheld ? (
        <Withheld className="block-foot">
          {t("{count} withheld", { count: withheld })}
          {me.kind === "person" && !r.as_of ? <AskAccess object={object} /> : null}
        </Withheld>
      ) : null}
    </Block>
  );
}

/** An agent's record for each action it proposed: how often a person approved it, and how often the signals on its
 * records closed after its write was done. */
export function ByAction({ records }: { records: ActionRecord[] }) {
  return (
    <Block title={t("Its record for each action")}>
      <div className="table-wrap">
        <table className="table data" aria-label={t("Its record for each action")} data-by-action>
          <thead>
            <tr>
              <th>{t("Action")}</th>
              <th>{t("Proposed")}</th>
              <th>{t("Approved")}</th>
              <th>{t("Autonomous")}</th>
              <th>{t("Done")}</th>
              <th>{t("Signals closed")}</th>
            </tr>
          </thead>
          <tbody>
            {records.map((a) => (
              <tr key={a.action} data-action={a.action}>
                <td title={a.meaning ?? undefined}>{label(a.action.slice(a.action.indexOf(".") + 1))}</td>
                <td>{a.decision_count}</td>
                <td>{formatShare(a.approval_rate)}</td>
                <td>{a.alone_count}</td>
                <td>{a.done_count}</td>
                <td>{formatShare(a.closed_rate)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Block>
  );
}

/** Asks whoever may manage for access to what's withheld on a record, as work in their inbox. */
function AskAccess({ object }: { object: string }) {
  const [asked, setAsked] = useState(false);
  const [problem, setProblem] = useState<string>();
  if (asked) return <span className="soft"> · {t("Asked.")}</span>;
  return (
    <>
      {" · "}
      <button
        type="button"
        className="link-button"
        onClick={async () => {
          try {
            await tool("ask_access", { object });
            setAsked(true);
          } catch (error) {
            setProblem(describe(error));
          }
        }}
      >
        {t("Ask for access")}
      </button>
      {problem ? <span className="problem"> {problem}</span> : null}
    </>
  );
}
