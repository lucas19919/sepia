// A record's notes: people's comments and agents' answers, oldest first, and the box to write one. `@` and a
// name mentions a colleague, who finds it on their Home, or an agent, which reads the record and the thread and answers
// here. Its answer keeps the clearance it was written at: a reader cleared for that reads its words, with each number
// cited to where it was read, and anyone else sees that it's withheld. Nothing here knows a
// business: the names come from `mentionable`, and the answers from the engine, at the reader's clearance.

import { useEffect, useRef, useState, type FormEvent } from "react";
import { tool } from "../api";
import { describe } from "../load";
import { useIsLive, useLive } from "../events";
import { Link } from "../router";
import { formatAmount, formatNumber, formatStamp, label, recordPath, typeLabel } from "../format";
import { t } from "../i18n";
import { Button, TextInput } from "../ui";
import { Value } from "./Value";
import { CitedPassage, useOpenQuote, type Passage } from "./Quote";
import { usePersonName } from "../people";
import type { HistoryEvent } from "../pages/DossierTypes";

/** One number in an agent's answer, as this reader may see it. */
export type NoteFact = {
  id: number;
  withheld?: boolean;
  shown?: string;
  value?: unknown;
  tool?: string;
  about?: { object: string; title: unknown } | null;
  field?: string;
  read_at?: string;
  /** The passage of a document it was read in, which opens beside the dossier. */
  passage?: Passage;
};

type Mentionable = { id: string; kind: "person" | "agent" };

/** The words a note was written in, whatever the engine wrapped them in. */
function words(text: unknown): string {
  if (typeof text === "string") return text;
  if (text && typeof text === "object" && "untrusted_text" in text) {
    const said = (text as { untrusted_text: unknown }).untrusted_text;
    return typeof said === "string" ? said : "";
  }
  return "";
}

/** Whether the engine withheld a note's words from this reader. */
function isWithheld(text: unknown): boolean {
  return !!text && typeof text === "object" && (text as { withheld?: unknown }).withheld === true;
}

function initials(name: string): string {
  const parts = name.split(/[\s_.-]+/).filter(Boolean);
  return (parts.length > 1 ? parts[0][0] + parts[1][0] : name.slice(0, 2)).toUpperCase();
}

/** A number as the rest of the app writes it. */
function shown(fact: NoteFact): string {
  const value = fact.value;
  if (value && typeof value === "object" && "amount" in value && "currency" in value) {
    const money = value as { amount: number | string; currency: string };
    return formatAmount(money.amount, money.currency);
  }
  if (typeof value === "number") return formatNumber(value);
  return fact.shown ?? "";
}

/** Words with the colleagues and agents they mention picked out. Notes are text people or a model wrote, shown as text. */
function Mentions({ text }: { text: string }) {
  const parts = text.split(/(?<![\w.@-])(@[A-Za-z0-9_.-]*[A-Za-z0-9_])/);
  return <>{parts.map((part, n) => (n % 2 === 1 ? <b key={n} className="note-mention" data-mention>{part}</b> : part))}</>;
}

/** An agent's answer: its words, with each number it read in place of its marker, or a dash where it's withheld. */
function AnswerWords({ text, facts }: { text: string; facts: NoteFact[] }) {
  const byId = new Map(facts.map((f) => [f.id, f]));
  return (
    <>
      {text.split(/(\[\[\d+\]\])/).map((piece, i) => {
        const marker = piece.match(/^\[\[(\d+)\]\]$/);
        if (!marker) return <Mentions key={i} text={piece} />;
        const fact = byId.get(Number(marker[1]));
        if (!fact || fact.withheld) {
          return (
            <span key={i} className="cited" data-withheld title={t("A read above your clearance")}>
              —<sup>{marker[1]}</sup>
            </span>
          );
        }
        if (fact.passage) {
          return (
            <CitedPassage key={i} passage={fact.passage}>
              {shown(fact)}
              <sup>{fact.id}</sup>
            </CitedPassage>
          );
        }
        return (
          <span key={i} className="cited">
            {shown(fact)}
            <sup>{fact.id}</sup>
          </span>
        );
      })}
    </>
  );
}

/** A passage a number was read in, by its document and page, which opens beside the dossier. */
function PassageSource({ passage }: { passage: Passage }) {
  const opener = useOpenQuote();
  const name = `${words(passage.title)} · ${passage.kind === "email" ? t("Email") : t("Page {n}", { n: passage.page })}`;
  if (!opener) return <span data-said>{name}</span>;
  return (
    <button type="button" className="link-button" data-said data-cite={passage.cite} onClick={() => opener.open({ passage })}>
      {name}
    </button>
  );
}

/** Where each number in an answer was read, or that it was read above the reader. */
/** Where each of an answer's numbers was read: the record and its property, and when. A read the session made while
 * answering has no time of its own, so it's the answer's. */
function NoteSources({ facts, at }: { facts: NoteFact[]; at?: string }) {
  if (facts.length === 0) return null;
  return (
    <ol className="sources mt-2">
      {facts.map((fact) => (
        <li key={fact.id} data-source={fact.id}>
          <span className="source-id">{fact.id}</span>
          {fact.withheld ? (
            <span className="withheld" data-withheld>{t("A read above your clearance")}</span>
          ) : fact.passage ? (
            <PassageSource passage={fact.passage} />
          ) : (
            <span>
              {fact.about ? (
                <Link href={recordPath(fact.about.object)}>
                  {typeLabel(fact.about.object.split("/")[0])} <Value value={fact.about.title ?? fact.about.object} />
                </Link>
              ) : (
                label(fact.tool ?? "")
              )}
              {fact.field ? ` · ${label(fact.field)}` : ""}
              {(fact.read_at ?? at) ? ` · ${t("read {when}", { when: formatStamp((fact.read_at ?? at)!) })}` : ""}
            </span>
          )}
        </li>
      ))}
    </ol>
  );
}

function Note({ e }: { e: HistoryEvent }) {
  const agent = e.kind === "answer";
  // A person shows by their name, with their sign-in name on hover; an agent by its own.
  const name = usePersonName(agent ? undefined : e.by);
  const by = name ?? e.by ?? "";
  return (
    <li className="note" data-note={e.kind} data-part={e.part}>
      <span className={`avatar${agent ? " agent" : ""}`} aria-hidden="true">{initials(by)}</span>
      <div className="note-body">
        <div>
          <b title={name ? e.by ?? undefined : undefined}>{by}</b>
          {agent ? <span className="badge">{t("Agent")}</span> : null} <span className="meta">{formatStamp(e.at)}</span>
        </div>
        {agent && isWithheld(e.text) ? (
          <p className="note-text">
            <span className="withheld" data-withheld>{t("Written above your clearance")}</span>
          </p>
        ) : (
          <p className="note-text break pre-wrap">{agent ? <AnswerWords text={words(e.text)} facts={(e.facts ?? []) as NoteFact[]} /> : <Mentions text={words(e.text)} />}</p>
        )}
        {agent ? <NoteSources facts={(e.facts ?? []) as NoteFact[]} at={e.at} /> : null}
      </div>
    </li>
  );
}

/** An agent still reading what it was asked, under the note that asked it. */
function Reading({ agent }: { agent: string }) {
  return (
    <li className="note" data-note="reading">
      <span className="avatar agent" aria-hidden="true">{initials(agent)}</span>
      <div className="note-body">
        <div>
          <b>{agent}</b>
          <span className="badge">{t("Agent")}</span>
        </div>
        <p className="note-text thinking">{t("Reading the record and this thread…")}</p>
      </div>
    </li>
  );
}

/** Writing a note, with `@` suggestions of who may read the record and which agents could answer. */
function Compose({ object, onWritten }: { object: string; onWritten: () => void }) {
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string>();
  const [sending, setSending] = useState(false);
  const [suggested, setSuggested] = useState<Mentionable[]>([]);
  const [on, setOn] = useState(0);
  const asked = useRef(0);
  const typed = text.match(/(?:^|\s)@([A-Za-z0-9_.-]*)$/);
  const prefix = typed ? typed[1] : undefined;
  useEffect(() => {
    if (prefix === undefined) {
      setSuggested([]);
      return;
    }
    const mine = ++asked.current;
    tool("mentionable", { object, prefix })
      .then((found) => {
        if (mine === asked.current) {
          setSuggested(((found as { mentionable?: Mentionable[] }).mentionable ?? []).slice(0, 8));
          setOn(0);
        }
      })
      .catch(() => setSuggested([]));
  }, [object, prefix]);
  const pick = (who: Mentionable) => {
    setText(text.replace(/@([A-Za-z0-9_.-]*)$/, `@${who.id} `));
    setSuggested([]);
  };
  const send = async (event: FormEvent) => {
    event.preventDefault();
    setProblem(undefined);
    setSending(true);
    try {
      await tool("comment", { object, text: text.trim() });
      setText("");
      onWritten();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setSending(false);
    }
  };
  const open = suggested.length > 0;
  return (
    <form className="note-compose" aria-label={t("Write a note")} onSubmit={send}>
      <div className="note-compose-row">
        <TextInput
          className="grow"
          aria-label={t("Note")}
          value={text}
          maxLength={2000}
          placeholder={t("Write a note. @ mentions a colleague or an agent")}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (!open) return;
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              setOn((n) => (n + (e.key === "ArrowDown" ? 1 : suggested.length - 1)) % suggested.length);
            } else if (e.key === "Enter" || e.key === "Tab") {
              e.preventDefault();
              pick(suggested[on]);
            } else if (e.key === "Escape") setSuggested([]);
          }}
        />
        <Button variant="primary" type="submit" disabled={!text.trim() || sending}>{t("Post")}</Button>
        {open ? (
          <div className="note-suggest" role="listbox" aria-label={t("Who to mention")}>
            {suggested.map((who, i) => (
              <button type="button" role="option" aria-selected={i === on} className={i === on ? "on" : ""} key={who.id} onMouseDown={(e) => e.preventDefault()} onClick={() => pick(who)}>
                {who.id}
                {who.kind === "agent" ? <span className="badge">{t("Agent")}</span> : null}
              </button>
            ))}
          </div>
        ) : null}
      </div>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
    </form>
  );
}

/** The record's notes: its thread, oldest first, and, for a person, the box to add one. Notes others write, agents'
 * answers and runs on the record arrive as live updates, and the record is read again. Without the stream, while an
 * agent is reading, it's read again every few seconds, so the answer still appears when it's written. */
export function NotesSection({ object, events, canWrite, onChanged }: { object: string; events: HistoryEvent[]; canWrite: boolean; onChanged: () => void }) {
  const thread = events.filter((e) => e.kind === "comment" || e.kind === "answer").slice().reverse();
  const reading = thread.some((e) => (e.asked ?? []).some((a) => a.state === "reading"));
  const live = useIsLive();
  useLive({ kinds: ["notes", "runs", "records"], types: [object.split("/")[0]] }, onChanged);
  useEffect(() => {
    if (!reading || live) return;
    const timer = window.setInterval(onChanged, 3000);
    return () => window.clearInterval(timer);
  }, [reading, live]);
  if (thread.length === 0 && !canWrite) return null;
  return (
    <section className="section" aria-label={t("Notes")} data-section="notes">
      <div className="section-head">
        <h2 className="h2">{t("Notes")}</h2>
      </div>
      <div className="card note-card">
        {thread.length === 0 ? <p className="meta">{t("No notes yet.")}</p> : null}
        <ul className="note-thread">
          {thread.flatMap((e) => [
            <Note key={e.part} e={e} />,
            ...(e.asked ?? []).filter((a) => a.state === "reading").map((a) => <Reading key={`${e.part}-${a.agent}`} agent={a.agent} />),
          ])}
        </ul>
        {canWrite ? <Compose object={object} onWritten={onChanged} /> : null}
      </div>
    </section>
  );
}
