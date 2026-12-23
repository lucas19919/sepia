// Questions agents asked you about their work. Someone not linked to a chat app answers here; someone linked can too.
// Your answer goes on the work as your words, and the agent carries on from it. A question only shows while you may
// still read the work and everything it names.

import { useState } from "react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { recordPath, typeLabel } from "../format";
import { t } from "../i18n";
import type { FormEvent } from "react";
import { Button, Field, Section, TextArea, useToast } from "../ui";
import { Value, Withheld } from "./Value";
import { words } from "./Answers";
import { Sentence } from "./DecisionView";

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

export function QuestionsForYou({ onAnswered }: { onAnswered?: () => void }) {
  const listed = useLoad<{ questions: Question[] }>(() => tool("questions", { state: "open" }).catch(() => ({ questions: [] })), []);
  const questions = listed.data?.questions ?? [];
  if (!questions.length) return null;
  return (
    <Section title={t("Questions for you · {n}", { n: questions.length })}>
      <div className="rows">
        {questions.map((q) => (
          <QuestionRow
            key={q.question}
            q={q}
            onAnswered={() => {
              listed.reload();
              onAnswered?.();
            }}
          />
        ))}
      </div>
    </Section>
  );
}

function QuestionRow({ q, onAnswered }: { q: Question; onAnswered: () => void }) {
  const toast = useToast();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!text.trim()) return;
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("answer_question", { question: q.question, text: text.trim() });
      toast({ text: t("Answer sent.") });
      onAnswered();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form className="row asked" data-question={q.question} onSubmit={send}>
      <div className="grow">
        <div className="soft small mb-1">
          <Sentence
            text={t("{agent} asks about {record}")}
            parts={{
              agent: <span className="strong">{q.agent}</span>,
              record: (
                <Link href={recordPath(q.object)}>
                  {typeLabel(q.object.split("/")[0])} <Value value={q.record ?? q.object} />
                </Link>
              ),
            }}
          />
        </div>
        <p className="answer-text">{typeof q.text === "string" ? words(q.text) : <Withheld />}</p>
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
