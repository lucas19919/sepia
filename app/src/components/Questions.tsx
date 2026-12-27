// Questions agents asked you about their work. Someone not linked to a chat app answers here; someone linked can too.
// Your answer goes on the work as your words, and the agent carries on from it. A question only shows while you may
// still read the work and everything it names.

import { useState } from "react";
import { tool } from "../api";
import { useLoad, useTry } from "../load";
import { ago } from "../format";
import { t } from "../i18n";
import type { FormEvent } from "react";
import { Button, Field, TextArea, useToast } from "../ui";
import { SheetLink, Value, Withheld } from "./Value";
import { plainText } from "../values";

export type Question = {
  question: number;
  work: number;
  object: string;
  about?: unknown;
  record?: unknown;
  agent: string;
  /** Withheld when it was written above what you're cleared for now. */
  text: string | { withheld: true };
  saw_values: boolean;
  state: "asked" | "answered" | "withdrawn";
  asked_at: string;
  asked_in?: string | null;
};

/** The questions that wait on the person's answer. */
export const useQuestions = () => useLoad<{ questions: Question[] }>(() => tool("questions", { state: "open" }).catch(() => ({ questions: [] })), []);

/** One question, with the box to answer it. */
export function QuestionBody({ q, onAnswered }: { q: Question; onAnswered: () => void }) {
  const toast = useToast();
  const [text, setText] = useState("");
  const { busy, problem, attempt } = useTry();
  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!text.trim()) return;
    await attempt(async () => {
      await tool("answer_question", { question: q.question, text: text.trim() });
      toast({ text: t("Answer sent.") });
      onAnswered();
    });
  };
  return (
    <form className="detail-inner" data-question={q.question} onSubmit={send}>
      <h1 className="h1"><SheetLink object={q.object}><Value value={q.record ?? q.object} /></SheetLink></h1>
      <div className="eyebrow">{t("{name} asks", { name: q.agent })} · {ago(q.asked_at)}</div>
      <div>
        <p className="answer-text">{typeof q.text === "string" ? plainText(q.text) : <Withheld />}</p>
        {q.saw_values ? <p className="quiet t-s mb-2">{t("Quotes source data.")}</p> : null}
        {problem ? <p className="problem mb-2" role="alert">{problem}</p> : null}
        <Field label={t("Your answer")} hint={t("The agent reads it.")}>
          <TextArea rows={2} value={text} onChange={(e) => setText(e.target.value)} />
        </Field>
        <div className="ui-actions push-end mt-2">
          <Button type="submit" variant="primary" disabled={busy || !text.trim()}>{t("Send answer")}</Button>
        </div>
      </div>
    </form>
  );
}
