// A possible match across types, beside the queue in Decisions, in the way of a possible duplicate (DuplicateView):
// what matched, the two records side by side, and what confirming does. One read, `possible_match`, gives all of it
// through the guard: it's there only for someone who may read both records and the link, and only from what they may
// read.
//
// It's decided here, by a person: Confirm (A) asks why, and the two are linked the way the binding would have linked
// them, with who confirmed it and why; Not the same (D) rejects it, so it's never suggested again.

import { Fragment, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { IconCheck } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp, label, lower, memberOf, typeLabel } from "../format";
import { t } from "../i18n";
import { Button, Field, TextArea } from "../ui";
import { SheetLink, Value } from "./Value";
import { forThePage, Sentence } from "./DecisionView";

type Reason = { kind: "name" | "identifier"; from: string; to: string; how: "same" | "similar" | "also"; alike?: number };
type Side = { object: string; type: string; title: unknown; values: Record<string, unknown>; signals: number };

export type MatchRead = {
  id: number;
  title: string;
  state: "open" | "confirmed" | "rejected" | "gone";
  found_at: string;
  score: number;
  reasons: Reason[];
  link: { name: string; from: string; to: string; meaning?: string | null; inverse?: string | null };
  records: Side[];
  confirm: { links: string; to: string; as: string };
  you_can_decide?: boolean;
  decided?: { by?: string | null; at?: string | null; note?: unknown };
};

/** What one match was, in words. */
function reasonWords(r: Reason): string {
  if (r.kind === "identifier") return r.how === "same" ? t("the same identifier, written differently") : t("almost the same identifier: a digit off or swapped");
  if (r.how === "also") return t("another name it's known by");
  return r.how === "same" ? t("the same name") : t("a similar name ({n}%)", { n: Math.round((r.alike ?? 0) * 100) });
}

function RecordName({ side }: { side: Side }) {
  return (
    <SheetLink object={side.object}>
      {lower(typeLabel(side.type))} <Value value={side.title ?? side.object} />
    </SheetLink>
  );
}

/** Confirming asks why, which is kept with the link. */
function ConfirmBox({ busy, onConfirm, onCancel }: { busy: boolean; onConfirm: (why: string) => void; onCancel: () => void }) {
  const [why, setWhy] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => box.current?.focus(), []);
  const send = (event?: FormEvent) => {
    event?.preventDefault();
    if (why.trim()) onConfirm(why.trim());
  };
  return (
    <form className="decision-decline" aria-label={t("Confirm")} onSubmit={send}>
      <Field label={t("Why they're the same")}>
        <TextArea
          ref={box}
          rows={2}
          value={why}
          maxLength={2000}
          onChange={(e) => setWhy(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) send(e);
            if (e.key === "Escape") onCancel();
          }}
        />
      </Field>
      <div className="btn-row">
        <Button type="submit" variant="primary" disabled={busy || !why.trim()}>
          {t("Confirm and link")}
        </Button>
        <Button onClick={onCancel}>{t("Cancel")}</Button>
      </div>
    </form>
  );
}

export function MatchView({ id, me, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<MatchRead>(() => tool("possible_match", { id }), [id], onSignedOut);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [problem, setProblem] = useState<string>();
  useEffect(() => {
    setProblem(undefined);
    setConfirming(false);
  }, [id]);
  const d = read.data;
  const mayDecide = d?.state === "open" && d.you_can_decide === true;

  const decide = async (decision: "confirm" | "reject", note?: string) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("decide_match", note ? { id, decision, note } : { id, decision });
      onDecided();
    } catch (error) {
      setProblem(describe(error));
      read.reload();
    } finally {
      setBusy(false);
    }
  };

  // A asks why, then confirms; D says they're not the same.
  const keys = useRef({ decide, mayDecide, busy, confirming });
  keys.current = { decide, mayDecide, busy, confirming };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const k = keys.current;
      if (k.busy || !k.mayDecide || k.confirming || !forThePage(event)) return;
      const key = event.key.toLowerCase();
      if (key === "a") setConfirming(true);
      else if (key === "d") void k.decide("reject");
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (read.problem) return <div className="detail-inner"><p className="problem">{read.problem}</p></div>;
  if (!d) return <div className="detail-inner"><div className="skeleton tall" aria-label={t("Loading")} /></div>;
  const [a, b] = d.records;
  const typeOf = (name: string) => me.catalog.types.find((x) => x.name === name);
  const name = (ty: string, property: string) => label(property, memberOf(typeOf(ty), property)?.unit);

  return (
    <div className="detail-inner decision-view match-view" data-match={d.id} data-state={d.state}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">{d.title}</h1>
      <p className="lead">
        <Sentence text={t("{a} may be {b}.")} parts={{ a: <RecordName side={a} />, b: <RecordName side={b} /> }} /> {t("Score {n}%.", { n: Math.round(d.score * 100) })}
      </p>

      <div className="btn-row decision-buttons">
        {mayDecide ? (
          <>
            <Button variant="primary" disabled={busy || confirming} onClick={() => setConfirming(true)} data-tip="A" data-tip-below>
              <IconCheck size={16} aria-hidden="true" />
              {t("Confirm")}
            </Button>
            <Button disabled={busy} onClick={() => decide("reject")} data-tip="D" data-tip-below>
              {t("Not the same")}
            </Button>
          </>
        ) : (
          <span className="meta">
            {d.state === "open"
              ? t("Only a person decides")
              : d.decided?.by
                ? t("{state} by {name}", { state: label(d.state), name: d.decided.by })
                : label(d.state)}
            {d.decided?.at ? `, ${formatStamp(d.decided.at)}` : ""}
          </span>
        )}
      </div>
      {confirming ? <ConfirmBox busy={busy} onConfirm={(why) => decide("confirm", why)} onCancel={() => setConfirming(false)} /> : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {d.decided?.note ? (
        <p className="decision-reason" data-said>
          <Value value={d.decided.note} />
        </p>
      ) : null}

      <section className="section" aria-label={t("What matches")}>
        <div className="section-head">
          <h2 className="h2">{t("What matches")}</h2>
        </div>
        <dl className="pairs">
          {d.reasons.map((r) => (
            <Fragment key={`${r.kind}:${r.from}`}>
              <dt>{name(a.type, r.from) === name(b.type, r.to) ? name(a.type, r.from) : t("{first} and {second}", { first: name(a.type, r.from), second: lower(name(b.type, r.to)) })}</dt>
              <dd>{reasonWords(r)}</dd>
            </Fragment>
          ))}
        </dl>
      </section>

      <div className="section columns" aria-label={t("Side by side")}>
        {[a, b].map((side) => (
          <section key={side.object} aria-label={typeLabel(side.type)} data-side={side.type}>
            <div className="section-head">
              <h2 className="h2">
                <RecordName side={side} />
              </h2>
            </div>
            <dl className="pairs">
              {Object.entries(side.values).map(([property, value]) => (
                <Fragment key={property}>
                  <dt>{name(side.type, property)}</dt>
                  <dd>
                    <Value value={value} unit={memberOf(typeOf(side.type), property)?.unit} />
                  </dd>
                </Fragment>
              ))}
              <dt>{t("Signals open")}</dt>
              <dd>{side.signals || t("None")}</dd>
            </dl>
          </section>
        ))}
      </div>

      <section className="section" aria-label={t("What confirming does")}>
        <div className="section-head">
          <h2 className="h2">{t("What confirming does")}</h2>
        </div>
        <dl className="pairs">
          <dt>{t("Links")}</dt>
          <dd>
            <Sentence text={t("{a} to {b}, as {link}", { link: lower(label(d.link.name)) })} parts={{ a: <RecordName side={a} />, b: <RecordName side={b} /> }} />
            {d.link.meaning ? `: ${d.link.meaning}` : ""}
          </dd>
          <dt>{t("Kept with it")}</dt>
          <dd>{t("Who, when and why")}</dd>
          <dt>{t("Rules")}</dt>
          <dd>{t("Follow it at once")}</dd>
          <dt>{t("Other systems")}</dt>
          <dd>{t("Unchanged")}</dd>
          <dt>{t("Found")}</dt>
          <dd>{formatStamp(d.found_at)}</dd>
        </dl>
      </section>
    </div>
  );
}
