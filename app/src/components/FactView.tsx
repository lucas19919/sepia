// What a document says about a record, beside what the record holds. Four places show it, each from one read through the
// guard at the reader's clearance:
// - Decisions, when the two differ (`fact`): both values, the page with the words marked, and the buttons. Use runs the
//   model's own action that sets the value, Keep leaves the record as it is, and Not about says the document meant
//   somebody else.
// - Decisions, when the record has nothing there (`document_says`): a document's new values in one table, to add together.
// - The document's page: everything it says, and where that stands.
// - The record's page: the documents that mention it, with the way to say one doesn't mean it.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconCheck, IconFileText } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { describe, useLoad } from "../load";
import { formatAmount, formatDate, formatNumber, formatStamp, isDateLike, label, memberOf, plural, recordPath, typeLabel } from "../format";
import { t } from "../i18n";
import { Link } from "../router";
import { Button, Checkbox, useToast } from "../ui";
import { forThePage } from "./DecisionView";
import { Words, useOpenQuote, type Passage } from "./Quote";
import { SheetLink, Value } from "./Value";

type Doc = { id: string; title: unknown; kind?: string | null };

/** One value a document states. */
export type Said = {
  id: number;
  object: string;
  type: string;
  title?: unknown;
  property: string;
  unit?: string | null;
  value: unknown;
  said: unknown;
  page?: number | null;
  stands: "differs" | "new" | "same" | "past" | "later";
  state: "found" | "accepted" | "kept" | "rejected";
  can_use?: boolean;
  document: Doc;
  holds?: { value: unknown; system?: string | null; since?: string | null };
};

type FactRead = Said & {
  holds: { value: unknown; system?: string | null; since?: string | null };
  valid_from?: string | null;
  valid_to?: string | null;
  said_on?: string | null;
  passage?: Passage & { text: unknown };
  use?: { action: string; writes_to: string[]; wider: boolean };
  decided?: { by?: string | null; at?: string | null; run?: number | null };
  you_can_decide: boolean;
};

/** A value's own words, without the mark that says someone outside wrote them. */
export const plainText = (v: unknown): string => (typeof v === "string" ? v : v && typeof v === "object" && "untrusted_text" in v ? String((v as { untrusted_text: unknown }).untrusted_text) : "");

/** A value in a few words, for a button or a line. */
export function valueWords(value: unknown, unit?: string | null, values?: string[]): string {
  if (value === null || value === undefined || value === "") return "—";
  if (typeof value === "number") return `${formatNumber(value)}${unit ? ` ${unit}` : ""}`;
  if (typeof value === "boolean") return value ? t("Yes") : t("No");
  if (typeof value === "object" && "amount" in value && "currency" in value) return formatAmount(value.amount as number, String(value.currency));
  if (typeof value === "string" && isDateLike(value)) return formatDate(value);
  if (typeof value === "string" && values?.includes(value)) return label(value);
  return plainText(value) || JSON.stringify(value);
}

/** Longer than this, a value isn't put on a button. */
const SHORT = 24;
const short = (words: string) => words.length <= SHORT;

/** What a document is called in a line: its kind, or simply a document. */
export const documentWord = (d: Doc) => (d.kind ? label(d.kind) : t("Document"));

/** Runs a decision, says when someone else has to approve it, and keeps what went wrong. */
function useDecide(onDecided: () => void, reload: () => void) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const decide = async (step: { ids: number[]; keep?: number[]; decision: "use" | "keep" | "not_about" }) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const done = (await tool("decide_facts", step)) as { state: string };
      if (done.state === "waiting") toast({ text: t("Waiting for someone else to approve.") });
      onDecided();
    } catch (error) {
      setProblem(describe(error));
      reload();
    } finally {
      setBusy(false);
    }
  };
  return { decide, busy, problem };
}

/** A uses what the document says, and D keeps the record as it is. */
function useKeys(mayDecide: boolean, use: (() => void) | undefined, keep: () => void) {
  const keys = useRef({ mayDecide, use, keep });
  keys.current = { mayDecide, use, keep };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const { mayDecide, use, keep } = keys.current;
      if (!mayDecide || !forThePage(event)) return;
      const key = event.key.toLowerCase();
      if (key === "a" && use) use();
      else if (key === "d") keep();
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

function Shown({ problem, children }: { problem?: string; children?: ReactNode }) {
  return <div className="detail-inner">{problem ? <p className="problem">{problem}</p> : (children ?? <div className="skeleton tall" aria-label={t("Loading")} />)}</div>;
}

/** The record it's about: its type and title, opening beside the queue. */
function OnRecord({ object, title }: { object: string; title?: unknown }) {
  return (
    <>
      {typeLabel(object.slice(0, object.indexOf("/")))}{" "}
      <SheetLink object={object}>
        <Value value={title ?? object} />
      </SheetLink>
    </>
  );
}

const notAbout = (title: unknown) => {
  const name = plainText(title);
  return name && short(name) ? t("Not about {name}", { name }) : t("Not about this record");
};

/** A document and its record disagree: which is right. */
export function FactView({ id, me, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<FactRead>(() => tool("fact", { id }), [id], onSignedOut);
  const { decide, busy, problem } = useDecide(onDecided, read.reload);
  const d = read.data;
  const mayDecide = !!d?.you_can_decide && !busy;
  const use = d?.use ? () => void decide({ ids: [id], decision: "use" }) : undefined;
  const keep = () => void decide({ ids: [id], decision: "keep" });
  useKeys(mayDecide, use, keep);
  if (read.problem || !d) return <Shown problem={read.problem} />;

  const member = memberOf(me.catalog.types.find((x) => x.name === d.type), d.property);
  const says = valueWords(d.value, d.unit, member?.values);
  const holds = valueWords(d.holds.value, d.unit, member?.values);
  const system = d.holds.system ? label(d.holds.system) : "Sepia";
  const dated = d.said_on ? formatDate(d.said_on) : d.passage ? formatStamp(d.passage.at) : undefined;
  return (
    <div className="detail-inner decision-view fact-view" data-fact={d.id} data-state={d.state}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">{label(d.property, d.unit ?? undefined)}</h1>
      <p className="lead">
        <OnRecord object={d.object} title={d.title} />
      </p>

      <div className="card fact-two">
        <div data-says>
          <span className="meta" data-said>{plainText(d.document.title)}</span>
          <b>{says}</b>
          <span className="meta">
            {[d.page ? t("Page {n}", { n: d.page }) : null, dated, d.valid_to ? t("until {date}", { date: formatDate(d.valid_to) }) : null].filter(Boolean).join(" · ")}
          </span>
        </div>
        <div data-holds>
          <span className="meta">{system}</span>
          <b>{holds}</b>
          <span className="meta">{d.holds.since ? t("Since {date}", { date: formatDate(d.holds.since) }) : null}</span>
        </div>
      </div>

      {d.you_can_decide ? (
        <div className="btn-row decision-buttons">
          {use ? (
            <Button variant="primary" disabled={busy} onClick={use} data-tip="A" data-tip-below>
              <IconCheck size={16} aria-hidden="true" />
              {short(says) ? t("Use {value}", { value: says }) : t("Use document value")}
            </Button>
          ) : null}
          <Button disabled={busy} onClick={keep} data-tip="D" data-tip-below>
            {short(holds) ? t("Keep {value}", { value: holds }) : t("Keep current value")}
          </Button>
          <Button variant="ghost" disabled={busy} onClick={() => void decide({ ids: [id], decision: "not_about" })}>
            {notAbout(d.title)}
          </Button>
        </div>
      ) : d.decided ? (
        <p className="meta">
          {d.decided.by ? t("Decided by {name}", { name: d.decided.by }) : t("Decided")}
          {d.decided.at ? `, ${formatStamp(d.decided.at)}` : ""}
        </p>
      ) : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {d.you_can_decide ? (
        (() => {
          const notes = [
            d.use?.writes_to.length ? t("Also updates {systems}.", { systems: d.use.writes_to.map((s) => label(s)).join(", ") }) : null,
            d.use?.wider ? t("Visible to everyone who can read this record.") : null,
            !d.use ? t("Change it in {system}; this clears on the next sync.", { system }) : null,
          ].filter(Boolean);
          return notes.length ? <p className="meta fact-note">{notes.join(" ")}</p> : null;
        })()
      ) : null}

      {d.passage ? (
        <>
          <div className="section-head fact-page">
            <span className="meta">{t("Page {n}", { n: d.passage.page })}</span>
            <span className="grow" />
            <Link className="btn ghost" href={recordPath(d.passage.document)}>{t("Open document")}</Link>
          </div>
          <article className="doc-page" data-page={d.passage.page}>
            <Words chunk={{ part: d.passage.cite, chunk_index: d.passage.chunk, page: d.passage.page, text: d.passage.text }} passage={d.passage} />
          </article>
        </>
      ) : null}
    </div>
  );
}

/** What a document says of a record that has nothing there: tick what to add. */
export function NewValuesView({ document, object, me, eyebrow, onDecided, onSignedOut }: { document: string; object: string; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<{ says: Said[] }>(() => tool("document_says", { document, object }), [document, object], onSignedOut);
  const { decide, busy, problem } = useDecide(onDecided, read.reload);
  const [left, setLeft] = useState<number[]>([]);
  const says = (read.data?.says ?? []).filter((s) => s.stands === "new" && s.state === "found" && s.can_use);
  const all = says.map((s) => s.id);
  const picked = all.filter((id) => !left.includes(id));
  const keepRest = left.filter((id) => all.includes(id));
  const add = picked.length ? () => void decide({ ids: picked, keep: keepRest.length ? keepRest : undefined, decision: "use" }) : undefined;
  const leave = () => void decide({ ids: all, decision: "keep" });
  const mayDecide = me.kind === "person" && all.length > 0;
  useKeys(mayDecide && !busy, add, leave);
  if (read.problem || !read.data) return <Shown problem={read.problem} />;
  const first = says[0];
  const type = me.catalog.types.find((x) => x.name === object.slice(0, object.indexOf("/")));
  return (
    <div className="detail-inner decision-view fact-view" data-new-values={document}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">
        {first ? <Link className="plain" href={recordPath(`Document/${document}`)}><span data-said>{plainText(first.document.title)}</span></Link> : t("Decided")}
      </h1>
      <p className="lead">
        <OnRecord object={object} title={first?.title} />
      </p>
      {mayDecide ? (
        <div className="btn-row decision-buttons">
          <Button variant="primary" disabled={busy || !add} onClick={add} data-tip="A" data-tip-below>
            <IconCheck size={16} aria-hidden="true" />
            {t("Add {count}", { count: plural(picked.length, t("value"), t("values")) })}
          </Button>
          <Button disabled={busy} onClick={leave} data-tip="D" data-tip-below>{t("Leave them out")}</Button>
          <Button variant="ghost" disabled={busy} onClick={() => void decide({ ids: all, decision: "not_about" })}>{notAbout(first?.title)}</Button>
        </div>
      ) : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <table className="table fact-table">
        <tbody>
          {says.map((s) => {
            const name = label(s.property, s.unit ?? undefined);
            return (
              <tr key={s.id} data-new-value={s.property}>
                <td className="pick">
                  <Checkbox checked={!left.includes(s.id)} onChange={(on) => setLeft((l) => (on ? l.filter((id) => id !== s.id) : [...l, s.id]))} aria-label={name} disabled={busy || !mayDecide} />
                </td>
                <td className="soft">{name}</td>
                <td><b>{valueWords(s.value, s.unit, memberOf(type, s.property)?.values)}</b></td>
                <td className="soft" data-said>“{plainText(s.said)}”</td>
                <td className="end meta">{s.page ? t("Page {n}", { n: s.page }) : null}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

/** Where a choice a document gives rise to waits. */
const choiceHref = (s: { id: number; stands: string; document: Doc }, object: string) => `/decisions?choice=${encodeURIComponent(s.stands === "new" ? `facts:${s.document.id}:${object}` : `fact:${s.id}`)}`;

/** Under a record's value: what a document says it is. It leads to where it's decided, or else to the document. */
export function DocumentSays({ says, object, unit, values }: { says: { id: number; value: unknown; stands: "differs" | "new"; waits: boolean; document: Doc }; object: string; unit?: string; values?: string[] }) {
  const words = valueWords(says.value, unit, values);
  const document = documentWord(says.document);
  return (
    <Link className="says" href={says.waits ? choiceHref(says, object) : recordPath(`Document/${says.document.id}`)} data-document-says={says.id}>
      {short(words) ? t("{document} says {value}", { document, value: words }) : says.stands === "new" ? t("New in {document}", { document }) : t("Differs in {document}", { document })}
    </Link>
  );
}

/** Where a value a document gives stands against its record. */
function Stands({ s, values }: { s: Said; values?: string[] }) {
  if (s.state === "accepted") return <span className="meta">{t("Accepted")}</span>;
  if (s.state === "kept") return <span className="meta">{s.stands === "new" ? t("Left out") : t("Kept the record's")}</span>;
  if (s.stands === "differs") {
    const holds = valueWords(s.holds?.value, s.unit, values);
    const system = s.holds?.system ? label(s.holds.system) : "Sepia";
    return <Link className="says" href={choiceHref(s, s.object)}>{short(holds) ? t("{document} says {value}", { document: system, value: holds }) : t("Differs in {document}", { document: system })}</Link>;
  }
  if (s.stands === "new") {
    return s.can_use ? <Link className="says" href={choiceHref(s, s.object)}>{t("New")}</Link> : <span className="meta">{t("New")}</span>;
  }
  return <span className="meta">{s.stands === "same" ? t("Same") : s.stands === "later" ? t("Not yet in force") : t("No longer in force")}</span>;
}

/** Everything a document says of the records it's about, on its own page. */
export function WhatItSays({ document, me }: { document: string; me: Me }) {
  const read = useLoad<{ says: Said[] }>(() => tool("document_says", { document }), [document]);
  const says = read.data?.says ?? [];
  if (!says.length) return null;
  const several = says.some((s) => s.object !== says[0].object);
  return (
    <section className="section" aria-label={t("What it says")} data-section="says">
      <div className="section-head">
        <h2 className="h2">{t("What it says")}</h2>
      </div>
      <table className="table fact-table">
        <tbody>
          {says.map((s) => {
            const member = memberOf(me.catalog.types.find((x) => x.name === s.type), s.property);
            return (
              <tr key={s.id} data-says-value={s.property}>
                {several ? <td><SheetLink object={s.object}><Value value={s.title ?? s.object} /></SheetLink></td> : null}
                <td className="soft">{label(s.property, s.unit ?? undefined)}</td>
                <td><b>{valueWords(s.value, s.unit, member?.values)}</b></td>
                <td className="meta">{s.page ? t("Page {n}", { n: s.page }) : null}</td>
                <td className="end"><Stands s={s} values={member?.values} /></td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </section>
  );
}

type Mention = { document: Doc; at: string; said: unknown; state: "found" | "accepted"; passage?: Passage };

/** The documents that mention a record without being filed on it. Each opens at the words that name it. */
export function MentionedIn({ object, round, canDecide }: { object: string; round: number; canDecide: boolean }) {
  const read = useLoad<{ mentioned_in: Mention[]; more: boolean }>(() => tool("mentioned_in", { object }), [object, round]);
  const opener = useOpenQuote();
  const [problem, setProblem] = useState<string>();
  const found = read.data?.mentioned_in ?? [];
  if (!found.length) return null;
  const notThem = async (document: string) => {
    setProblem(undefined);
    try {
      await tool("decide_mention", { document, object, right: false });
    } catch (error) {
      setProblem(describe(error));
    }
    read.reload();
  };
  return (
    <section className="section" aria-label={t("Mentioned in")} data-section="mentioned">
      <div className="section-head">
        <h2 className="h2">{t("Mentioned in")}</h2>
      </div>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="card rows">
        {found.map((m) => (
          <div className="row mention-row" key={m.document.id} data-mention={m.document.id}>
            <IconFileText size={16} className="meta" aria-hidden="true" />
            <button type="button" className="grow plain-button" onClick={() => m.passage && opener?.open({ passage: m.passage })} disabled={!m.passage}>
              <span className="row-title" data-said>{plainText(m.document.title)}</span>
              <span className="row-sub" data-said>“{plainText(m.said)}”</span>
            </button>
            {canDecide ? <Button variant="ghost" size="s" className="on-hover" onClick={() => void notThem(m.document.id)}>{t("Not them")}</Button> : null}
            <span className="meta">{formatStamp(m.at)}</span>
          </div>
        ))}
      </div>
      {read.data?.more ? <p className="meta mt-2">{t("The newest {n} are shown", { n: found.length })}</p> : null}
    </section>
  );
}
