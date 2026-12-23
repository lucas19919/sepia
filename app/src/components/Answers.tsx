// Emailed replies to what a decision sent, such as a customer answering a reminder, read back by the outbox worker onto
// the decision whose message they name. The engine gives them only to someone who may see the decision. Their words are
// an outsider's, so they show as text and nothing more, and the sender's address is withheld from anyone not cleared for
// what the message was sent to.

import { formatStamp } from "../format";
import { t } from "../i18n";
import type { ReactNode } from "react";
import { Value } from "./Value";

export type Answer = {
  reply: number;
  run: number;
  at: string;
  action?: string;
  from?: unknown;
  from_someone_else?: boolean;
  subject?: unknown;
  text?: unknown;
  automatic?: boolean;
  quote_left_out?: boolean;
  cut_short?: boolean;
  attachments_not_read?: number;
};

/** The words of an outsider's text, as plain text. */
export function words(value: unknown): string {
  if (typeof value === "string") return value;
  if (value && typeof value === "object" && "untrusted_text" in value) return words((value as { untrusted_text: unknown }).untrusted_text);
  return "";
}

/** A sentence with the sender standing where its `{sender}` blank is. */
function Sentence({ text, sender }: { text: string; sender: ReactNode }) {
  const at = text.indexOf("{sender}");
  return (
    <>
      {text.slice(0, at)}
      {sender}
      {text.slice(at + "{sender}".length)}
    </>
  );
}

/** Who a reply came from, and how, in one line. */
export function AnswerHead({ a }: { a: Answer }) {
  return (
    <>
      {a.from !== undefined && a.from !== null ? (
        <Sentence text={a.automatic ? t("Auto-reply from {sender}") : t("Reply from {sender}")} sender={<Value value={a.from} />} />
      ) : a.automatic ? (
        t("Auto-reply")
      ) : (
        t("Reply")
      )}
      {a.from_someone_else ? ` ${t("(different sender)")}` : ""}
    </>
  );
}

/** What a reply says, and what of it isn't shown. */
export function AnswerText({ a }: { a: Answer }) {
  const text = words(a.text);
  const notes = [
    a.quote_left_out ? t("Quoted text omitted") : "",
    a.cut_short ? t("Truncated") : "",
    a.attachments_not_read ? (a.attachments_not_read === 1 ? t("{n} attachment omitted", { n: 1 }) : t("{n} attachments omitted", { n: a.attachments_not_read })) : "",
  ].filter(Boolean);
  return (
    <>
      {words(a.subject) ? <span className="meta" data-said> {words(a.subject)}</span> : null}
      <span className="break pre-wrap reply-said" data-said data-answer={a.reply}>
        {text || t("(Empty reply)")}
      </span>
      {notes.length ? <span className="meta"> {notes.join(" · ")}</span> : null}
    </>
  );
}

/** A decision's replies, oldest first, as a timeline. */
export function Answers({ answers }: { answers: Answer[] }) {
  return (
    <ul className="timeline answers">
      {answers.map((a) => (
        <li key={a.reply} data-event="reply">
          <span className="dot person" />
          <span>
            <AnswerHead a={a} />: <AnswerText a={a} />
          </span>
          <span className="when">{formatStamp(a.at)}</span>
        </li>
      ))}
    </ul>
  );
}
