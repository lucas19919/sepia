// Click to quote: a value read from a document carries a mark of where it was read, "Page 1" or "Email",
// which opens the document beside the dossier at that page with the quoted words marked, the value, how sure the read
// was and who read it. A value a model read and nobody accepted is a proposal, the type's action waiting: here it's
// accepted, corrected or rejected through `decide`. An agent's note citing a passage opens the same view. Everything
// comes from the engine at the reader's clearance: a reader who may not read the document gets only "Source withheld",
// and the page itself is read with `read_document`, which refuses a document above them.

import { createContext, useContext, useState, type ReactNode } from "react";
import { IconCheck, IconChevronLeft, IconChevronRight, IconFileText, IconLock, IconMail, IconX } from "@tabler/icons-react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp, label } from "../format";
import { t } from "../i18n";
import { Badge, Button, TextInput } from "../ui";
import { DockedSheet, DockFull } from "./Dock";
import { Value } from "./Value";
import type { Run } from "./Runs";

/** Where a passage is, as the engine tells a reader cleared for its document. */
export type Passage = {
  cite: string;
  document: string;
  id: string;
  chunk: number;
  title: unknown;
  kind: "pdf" | "email" | "file";
  page: number;
  pages: number;
  at: string;
  /** The quoted words, as characters into the chunk's text. */
  start?: number;
  end?: number;
  /** The passage as it was read, when the document says something else there now. The span is into this. */
  was?: unknown;
};

/** Who read a value from a document, how sure a model was, and the passage, or only that it's withheld. */
export type Quote = {
  read_by: { kind: string; name: string; model?: string };
  confidence?: number;
  corrects?: number;
  read_value?: unknown;
  passage: Passage | { withheld: true };
};

/** A value's passage on the dossier: a proposal waiting to be confirmed, or the value on the record, confirmed. */
export type ReadFrom = { state: "to_confirm" | "confirmed"; run: number; action: string; param: string; value?: unknown; quote: Quote };

export const seen = (p: Quote["passage"] | undefined): p is Passage => !!p && !("withheld" in p);

/** What's open beside the dossier: a passage, and the value read there, by its name on the record. */
export type Opened = { passage: Passage; value?: string };

const Opener = createContext<{ opened: Opened | null; open: (o: Opened | null) => void } | null>(null);

export function QuoteProvider({ opened, open, children }: { opened: Opened | null; open: (o: Opened | null) => void; children: ReactNode }) {
  return <Opener.Provider value={{ opened, open }}>{children}</Opener.Provider>;
}

/** Opens a passage beside the dossier, where there's one to open it beside. */
export const useOpenQuote = () => useContext(Opener);

const plain = (v: unknown): string => (typeof v === "string" ? v : v && typeof v === "object" && "untrusted_text" in v ? String((v as { untrusted_text: unknown }).untrusted_text) : "");

/** The mark on a value of where it was read: the page of a file, or the email, or that its source is withheld. */
export function SourceMark({ quote, value }: { quote: Quote; value?: string }) {
  const opener = useOpenQuote();
  const p = quote.passage;
  if (!seen(p)) {
    return (
      <span className="src-mark withheld-mark" data-source-withheld>
        <IconLock size={12} aria-hidden="true" />
        {t("Source withheld")}
      </span>
    );
  }
  const mark = (
    <>
      {p.kind === "email" ? <IconMail size={12} aria-hidden="true" /> : <IconFileText size={12} aria-hidden="true" />}
      {p.kind === "email" ? t("Email") : t("Page {n}", { n: p.page })}
    </>
  );
  // Where there's no dossier to open it beside, such as in Decisions, the mark only says where it was read.
  if (!opener) return <span className="src-mark still" data-source={p.cite}>{mark}</span>;
  const on = opener.opened?.passage.cite === p.cite && opener.opened.value === value;
  return (
    <button type="button" className={on ? "src-mark on" : "src-mark"} data-source={p.cite} onClick={() => opener.open(on ? null : { passage: p, value })}>
      {mark}
    </button>
  );
}

/** A number an agent's note cites from a passage, which opens it. */
export function CitedPassage({ passage, children }: { passage: Passage; children: ReactNode }) {
  const opener = useOpenQuote();
  if (!opener) return <span className="cited">{children}</span>;
  const on = opener.opened?.passage.cite === passage.cite && !opener.opened.value;
  return (
    <button type="button" className={on ? "cited cite-open on" : "cited cite-open"} data-cite={passage.cite} onClick={() => opener.open(on ? null : { passage })}>
      {children}
    </button>
  );
}

/** Who read it, in a few words. */
function readBy(read: ReadFrom): string {
  const q = read.quote;
  const sure = q.confidence !== undefined ? ` · ${t("{n}% sure", { n: Math.round(q.confidence * 100) })}` : "";
  if (q.corrects !== undefined) return t("Corrected by {name}", { name: q.read_by.name });
  if (q.read_by.kind === "rule") return t("Read by a rule · exact match");
  // Read from a dropped PDF, by the documents model for Sepia itself rather than by an agent.
  if (q.read_by.kind === "model" && q.read_by.name === "Sepia") return `${t("Read by {name}", { name: "Sepia" })}${sure}`;
  if (q.read_by.kind === "model") return `${t("Read by {name}, an agent", { name: q.read_by.name })}${sure}`;
  return t("Read by {name}", { name: q.read_by.name });
}

/** The words a correction is typed in, as the value's kind takes them. */
function asInput(value: unknown): string {
  if (value && typeof value === "object" && "amount" in value) return String((value as { amount: unknown }).amount);
  return value === null || value === undefined ? "" : plain(value) || String(value);
}

function fromInput(kind: string, typed: string, was: unknown): unknown {
  if (kind === "money" && was && typeof was === "object" && "currency" in was) return { amount: Number(typed), currency: (was as { currency: string }).currency };
  if (kind === "integer" || kind === "decimal" || kind === "number") return Number(typed);
  return typed;
}

/** What was read, with Accept, Correct and Reject while it waits for this person. */
function Extract({ name, kind, unit, now, read, run, onDecided }: { name: string; kind: string; unit?: string; now: unknown; read: ReadFrom; run?: Run; onDecided: () => void }) {
  const waiting = read.state === "to_confirm";
  const [fixing, setFixing] = useState(false);
  const [typed, setTyped] = useState(() => asInput(read.value));
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const decide = async (decision: "approve" | "decline" | "correct") => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("decide", decision === "correct" ? { id: read.run, decision, params: { [read.param]: fromInput(kind, typed, read.value) } } : { id: read.run, decision });
      setFixing(false);
      onDecided();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const mine = waiting && run?.you_can_decide;
  return (
    <section className={waiting ? "extract" : "extract done"} data-extract={name} data-state={read.state}>
      <div className="extract-head">
        <span className="meta">{label(name, unit)}</span>
        {waiting ? <Badge tone="decide">{t("To confirm")}</Badge> : null}
      </div>
      <div className={waiting ? "extract-value read-value" : "extract-value"}>
        <Value value={waiting ? read.value : now} unit={unit} />
      </div>
      <p className="meta">{readBy(read)}</p>
      {mine && !fixing ? (
        <div className="btn-row mt-2">
          <Button variant="primary" icon={<IconCheck size={16} aria-hidden="true" />} disabled={busy} onClick={() => decide("approve")} data-accept>
            {t("Accept")}
          </Button>
          <Button disabled={busy} onClick={() => setFixing(true)} data-correct>{t("Correct")}</Button>
          <Button variant="ghost" disabled={busy} onClick={() => decide("decline")} data-reject>{t("Reject")}</Button>
        </div>
      ) : null}
      {mine && fixing ? (
        <form
          className="extract-fix"
          onSubmit={(e) => {
            e.preventDefault();
            void decide("correct");
          }}
        >
          <TextInput className="grow" type={kind === "date" ? "date" : ["integer", "decimal", "number", "money"].includes(kind) ? "number" : "text"} value={typed} aria-label={label(name, unit)} onChange={(e) => setTyped(e.target.value)} />
          <Button variant="primary" type="submit" disabled={busy || !typed.trim()}>{t("Save")}</Button>
          <Button variant="ghost" onClick={() => setFixing(false)}>{t("Cancel")}</Button>
        </form>
      ) : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
    </section>
  );
}

type Chunk = { part: string; chunk_index: number; page: number; text: unknown };

/** A chunk's words, with the quoted span marked when it's the quoted chunk. Offsets count characters, not code units. */
export function Words({ chunk, passage }: { chunk: Chunk; passage: Passage }) {
  const words = plain(chunk.text);
  if (chunk.chunk_index !== passage.chunk || passage.start === undefined || passage.end === undefined) return <p data-said>{words}</p>;
  const chars = Array.from(words);
  return (
    <p data-said>
      {chars.slice(0, passage.start).join("")}
      <mark className="quote" data-quote>{chars.slice(passage.start, passage.end).join("")}</mark>
      {chars.slice(passage.end).join("")}
    </p>
  );
}

/** A value on the dossier the sheet can show, by its name on the record. */
export type Quoted = { name: string; kind: string; unit?: string; now: unknown; read: ReadFrom };

/** The document beside the dossier, open at the passage: what was read from it, then the page with the words marked. */
export function QuoteSheet({ opened, quoted, runs, onClose, onDecided }: { opened: Opened; quoted?: Quoted; runs: Run[]; onClose: () => void; onDecided: () => void }) {
  const p = opened.passage;
  const [page, setPage] = useState(p.page);
  // A passage that has changed since is shown as it was, so what was read there still stands beside the value.
  const was = p.was === undefined ? undefined : { part: p.cite, chunk_index: p.chunk, page: p.page, text: p.was };
  const read = useLoad<{ chunks: Chunk[] }>(() => (was ? Promise.resolve({ chunks: [was] }) : (tool("read_document", { id: p.id, page, limit: 50 }) as Promise<{ chunks: Chunk[] }>)), [p.id, page, p.cite, !!was]);
  const run = quoted ? runs.find((r) => r.run === quoted.read.run) : undefined;
  const at = page === p.page ? p : { ...p, start: undefined, end: undefined };
  return (
    <DockedSheet className="sheet doc-sheet" role="dialog" aria-modal="false" aria-label={plain(p.title)} data-quote-sheet={p.cite}>
      <div className="sheet-head">
        <h2 className="grow" data-said>{plain(p.title)}</h2>
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} aria-hidden="true" />} label={t("Close")} onClick={onClose} />
      </div>
      <div className="sheet-body">
        <p className="eyebrow sheet-what">{p.kind === "email" ? t("Email") : p.kind === "pdf" ? t("PDF") : t("File")} · {formatStamp(p.at)}</p>
        {quoted ? <Extract key={`${quoted.read.run}-${quoted.read.state}`} name={quoted.name} kind={quoted.kind} unit={quoted.unit} now={quoted.now} read={quoted.read} run={run} onDecided={onDecided} /> : null}
        {was ? <p className="meta" data-changed>{t("The file has changed since. This is what it said on page {n}.", { n: p.page })}</p> : null}
        {p.pages > 1 && !was ? (
          <div className="doc-pager">
            <Button variant="ghost" icon={<IconChevronLeft size={16} aria-hidden="true" />} label={t("Previous page")} disabled={page <= 1} onClick={() => setPage(page - 1)} />
            <span className="meta num">{t("Page {n} of {total}", { n: page, total: p.pages })}</span>
            <Button variant="ghost" icon={<IconChevronRight size={16} aria-hidden="true" />} label={t("Next page")} disabled={page >= p.pages} onClick={() => setPage(page + 1)} />
          </div>
        ) : null}
        <article className="doc-page" data-page={page}>
          {read.problem ? <p className="problem" role="alert">{read.problem}</p> : null}
          {!read.data && !read.problem ? <p className="meta">{t("Loading…")}</p> : null}
          {(read.data?.chunks ?? []).map((c) => (
            <Words key={c.part} chunk={c} passage={at} />
          ))}
        </article>
      </div>
    </DockedSheet>
  );
}
