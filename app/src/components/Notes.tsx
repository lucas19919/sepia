// A record's notes: people's comments and agents' answers. `@` mentions a colleague or asks an agent, whose answer keeps
// the clearance it was written at.

import { useEffect, useRef, useState, type FormEvent } from "react";
import { tool } from "../api";
import { describe, useEvery } from "../load";
import { useIsLive } from "../events";
import { Link } from "../router";
import { formatAmount, formatNumber, formatStamp, label, recordPath, typeLabel } from "../format";
import { t } from "../i18n";
import { Badge, Button, LinkButton, Problem, TextInput } from "../ui";
import { Value } from "./Value";
import { CitedPassage, useOpenQuote, type Passage } from "./Quote";
import { usePersonName, personInitials } from "../people";
import type { HistoryEvent } from "../pages/DossierTypes";
import { plainText, isWithheld } from "../values";

/** One number in an agent's answer, as this reader may see it. */
type NoteFact = {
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
  const name = `${plainText(passage.title)} · ${passage.kind === "email" ? t("Email") : t("Page {n}", { n: passage.page })}`;
  if (!opener) return <span data-said>{name}</span>;
  return (
    <LinkButton data-said data-cite={passage.cite} onClick={() => opener.open({ passage })}>
      {name}
    </LinkButton>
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
    <li data-note={e.kind} data-part={e.part}>
      <span className={`avatar${agent ? " agent" : ""}`} aria-hidden="true">{personInitials(by)}</span>
      <div className="note-body">
        <div>
          <b title={name ? e.by ?? undefined : undefined}>{by}</b>
          {agent ? <Badge>{t("Agent")}</Badge> : null}
        </div>
        {agent && isWithheld(e.text) ? (
          <p className="note-text">
            <span className="withheld" data-withheld>{t("Written above your clearance")}</span>
          </p>
        ) : (
          <p className="note-text break pre-wrap">{agent ? <AnswerWords text={plainText(e.text)} facts={(e.facts ?? []) as NoteFact[]} /> : <Mentions text={plainText(e.text)} />}</p>
        )}
        {agent ? <NoteSources facts={(e.facts ?? []) as NoteFact[]} at={e.at} /> : null}
      </div>
      <span className="when">{formatStamp(e.at)}</span>
    </li>
  );
}

/** An agent still reading what it was asked, under the note that asked it. */
function Reading({ agent }: { agent: string }) {
  return (
    <li data-note="reading">
      <span className="avatar agent" aria-hidden="true">{personInitials(agent)}</span>
      <div className="note-body">
        <div>
          <b>{agent}</b>
          <Badge>{t("Agent")}</Badge>
        </div>
        <p className="note-text thinking">{t("Reading the record and this thread…")}</p>
      </div>
    </li>
  );
}

/** Opens who to mention above the note where there's no room for it below. */
function openWhereItFits(list: HTMLElement | null) {
  const row = list?.parentElement;
  if (!list || !row) return;
  const end = window.visualViewport?.height ?? window.innerHeight;
  list.toggleAttribute("data-above", row.getBoundingClientRect().bottom + list.offsetHeight > end);
}

/** Writing a note, with `@` suggestions of who may read the record and which agents could answer. */
export function Compose({ object, onWritten }: { object: string; onWritten: () => void }) {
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
          placeholder={t("Write a note, @ to mention someone")}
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
        {text.trim() ? <Button variant="primary" type="submit" disabled={sending}>{t("Post")}</Button> : null}
        {open ? (
          <div ref={openWhereItFits} className="note-suggest" role="listbox" aria-label={t("Who to mention")}>
            {suggested.map((who, i) => (
              <button type="button" role="option" aria-selected={i === on} className={i === on ? "on" : ""} key={who.id} onMouseDown={(e) => e.preventDefault()} onClick={() => pick(who)}>
                {who.id}
                {who.kind === "agent" ? <Badge>{t("Agent")}</Badge> : null}
              </button>
            ))}
          </div>
        ) : null}
      </div>
      <Problem>{problem}</Problem>
    </form>
  );
}

/** What people wrote on a record: each question or comment with the answers it got under it, newest first. */
export type Thread = { at: string; key: string; note: HistoryEvent; answers: HistoryEvent[] };

export function threads(events: HistoryEvent[]): Thread[] {
  const asked = new Set(events.filter((e) => e.kind === "comment").map((e) => e.part));
  return events
    .filter((e) => e.kind === "comment" || (e.kind === "answer" && !(e.answers && asked.has(e.answers))))
    .map((e) => ({ at: e.at, key: e.part, note: e, answers: events.filter((a) => a.kind === "answer" && a.answers === e.part).reverse() }));
}

/** One of them, as lines of the activity. An agent still reading what it was asked has a line of its own. */
export function ThreadLines({ thread }: { thread: Thread }) {
  return (
    <>
      <Note e={thread.note} />
      {thread.answers.map((a) => <Note key={a.part} e={a} />)}
      {(thread.note.asked ?? []).filter((a) => a.state === "reading").map((a) => <Reading key={a.agent} agent={a.agent} />)}
    </>
  );
}

/** Without live updates, a record an agent is reading is read again every few seconds, so its answer still appears. */
export function useAnswers(events: HistoryEvent[], refresh: () => void) {
  const reading = events.some((e) => (e.asked ?? []).some((a) => a.state === "reading"));
  const live = useIsLive();
  // Only while an agent is reading and nothing else says when it's done.
  useEvery(3000, reading && !live, refresh);
}
