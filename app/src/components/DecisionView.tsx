// The decision view: the decision's own dossier, opened beside the queue, holding
// everything needed to decide so nobody goes looking. What changes, as before and after, and what it sends where; why
// it was proposed, with every number cited and what the agent read; what the action says matters; the impact; and
// what happened before. One read, `decision`, gives all of it through the guard, at the reader's clearance.
//
// It's decided here, with the buttons or the keyboard: A approves, D declines with a reason, and for an outcome that
// came back unknown, Y says it happened and N that it didn't. Once it's decided, the queue opens the next one.

import { Fragment, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { IconCheck, IconDots } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { describe, useLoad } from "../load";
import { Link, navigate, openSheet } from "../router";
import { asOfPath, formatAmount, formatNumber, formatStamp, label, lower, memberOf, plural, recordPath, typeLabel } from "../format";
import { t } from "../i18n";
import { Button, Field, Menu, TextArea } from "../ui";
import { dotOf, eventText } from "../pages/DossierTimeline";
import type { HistoryEvent } from "../pages/DossierTypes";
import { SheetLink, Value, Withheld } from "./Value";
import type { Run } from "./Runs";
import { Answers, type Answer } from "./Answers";

type Fact = { id: number; withheld?: true; shown?: string; value?: unknown; field?: string | null; about?: { object: string; title: unknown } | null; tool?: string; part?: string };
type ReadRecord = { object: string; title: unknown; parts: string[]; read_at?: string };
type Change = { property?: string; before?: unknown; after?: unknown; each_of?: string; properties?: string[]; when: string };
type Signal = { rule?: string | null; severity: string; meaning?: string | null; message?: unknown };
type Outcomes = Partial<Record<"approved" | "declined" | "withdrawn" | "not_needed" | "done" | "not_done" | "rejected" | "unknown", number>>;

export type DecisionRead = {
  object: string;
  decision: Run & { state: string; finished_at?: string };
  action: { name: string; meaning?: string | null; use_when?: string | null };
  record: { object?: string; type: string; title?: unknown; new?: boolean };
  agent?: { object: string; title: unknown };
  proposed?: { changes: Change[]; links: { kind: string; link: string; to: unknown }[]; makes: unknown[]; sends: { system: string; operation: string; with: { name: string; value: unknown }[] }[] };
  context?: Record<string, unknown>;
  why: { reason: unknown; evidence?: { withheld: true } | { given: true }; facts?: Fact[]; read?: ReadRecord[]; signals?: Signal[] };
  impact: {
    amount?: { amount: number | string; currency: string };
    amount_from?: string;
    undo?: string;
    sends_to?: string;
    records: { param: string; object: string }[];
    approvals: { needed: number; approved_by: string[]; still_needed?: number; you_can_decide?: boolean; why_not?: string };
    also_open?: { id: number; action: string; state: string }[];
  };
  before: { events?: HistoryEvent[]; similar: { action: string; looked_at: number; outcomes: Outcomes }; by_proposer: { proposer: string; looked_at: number; outcomes: Outcomes } };
  /** Emailed replies to what it sent, oldest first. */
  answers?: Answer[];
};

function isWithheld(value: unknown): boolean {
  return typeof value === "object" && value !== null && "withheld" in value;
}

function textOf(value: unknown): string | undefined {
  if (typeof value === "string") return value;
  if (value && typeof value === "object" && "untrusted_text" in value) {
    const text = (value as { untrusted_text: unknown }).untrusted_text;
    return typeof text === "string" ? text : undefined;
  }
  return undefined;
}

/** A number Sepia read, written the way the rest of the app writes numbers. */
function shown(fact: Fact): string {
  const value = fact.value;
  if (value && typeof value === "object" && "amount" in value && "currency" in value) {
    const money = value as { amount: number | string; currency: string };
    return formatAmount(money.amount, money.currency);
  }
  if (typeof value === "number") return formatNumber(value);
  return fact.shown ?? "";
}

/** The reason as written, with each number Sepia read marked where it stands, so it reads like the mock: every number
 * the agent wrote underlined, with its number in the list of sources. */
function Reason({ text, facts }: { text: string; facts: Fact[] }) {
  const taken: { at: number; end: number; fact: Fact }[] = [];
  for (const fact of facts) {
    if (fact.withheld || !fact.shown) continue;
    let from = 0;
    for (;;) {
      const at = text.indexOf(fact.shown, from);
      if (at < 0) break;
      const end = at + fact.shown.length;
      if (!taken.some((x) => at < x.end && end > x.at)) {
        taken.push({ at, end, fact });
        break;
      }
      from = at + 1;
    }
  }
  taken.sort((a, b) => a.at - b.at);
  const pieces: ReactNode[] = [];
  let cursor = 0;
  for (const x of taken) {
    if (x.at > cursor) pieces.push(text.slice(cursor, x.at));
    pieces.push(
      <span key={x.at} className="cite" data-fact={x.fact.id}>
        {shown(x.fact)}
        <sup>{x.fact.id}</sup>
      </span>,
    );
    cursor = x.end;
  }
  pieces.push(text.slice(cursor));
  return (
    <p className="decision-reason" data-said>
      {pieces}
    </p>
  );
}

/** What a value will be once it's done, in words where it isn't known yet. */
function After({ value, system, unit }: { value: unknown; system?: string; unit?: string }) {
  if (value && typeof value === "object") {
    if ("when_done" in value) return <>{t("when completed")}</>;
    if ("from_answer" in value) return <>{system ? t("{system} response", { system: lower(label(system)) }) : t("external response")}</>;
    if ("worked_out" in value) return <>{t("computed on execution")}</>;
  }
  return <Value value={value} unit={unit} />;
}

/** A sentence in the reader's language with things on screen, such as links, standing where its blanks are: `{record}`
 * in the text shows `parts.record`. */
export function Sentence({ text, parts }: { text: string; parts: Record<string, ReactNode> }) {
  const pieces = text.split(/\{(\w+)\}/);
  return <>{pieces.map((piece, i) => (i % 2 === 1 ? <Fragment key={i}>{piece in parts ? parts[piece] : `{${piece}}`}</Fragment> : piece))}</>;
}

/** One record named on screen: its type and title, opening beside the queue. */
function Record({ object, title }: { object: string; title?: unknown }) {
  return (
    <SheetLink object={object}>
      {typeLabel(object.slice(0, object.indexOf("/")))} <Value value={title ?? object} />
    </SheetLink>
  );
}

function whoDecides(d: DecisionRead): ReactNode {
  const a = d.impact.approvals;
  const state = d.decision.state;
  if (state !== "waiting") {
    if (a.needed === 0) return t("No approval required");
    return a.approved_by.length ? t("Approved by {name}", { name: a.approved_by.join(", ") }) : t("Decided");
  }
  const more = (a.still_needed ?? 1) - 1;
  const others = a.approved_by.length ? ` ${t("({names} approved)", { names: a.approved_by.join(", ") })}` : "";
  if (a.you_can_decide) return `${more > 0 ? t("You and {n} more", { n: more }) : t("You")}${others}`;
  return `${a.why_not ?? t("Someone else")}${others}`;
}

export function undoWords(undo?: string): string {
  if (!undo) return t("Not specified");
  if (undo === "irreversible") return t("Irreversible");
  return t("Yes ({how})", { how: lower(label(undo)) });
}

function outcomeWords(o: Outcomes): string {
  const parts: string[] = [];
  if (o.approved) parts.push(t("{n} approved", { n: o.approved }));
  if (o.declined) parts.push(t("{n} declined", { n: o.declined }));
  if (o.withdrawn) parts.push(t("{n} withdrawn", { n: o.withdrawn }));
  if (o.not_needed) parts.push(t("{n} auto-approved", { n: o.not_needed }));
  const ended: string[] = [];
  if (o.done) ended.push(t("{n} done", { n: o.done }));
  if (o.not_done) ended.push(t("{n} not executed", { n: o.not_done }));
  if (o.rejected) ended.push(t("{n} rejected", { n: o.rejected }));
  if (o.unknown) ended.push(t("{n} unknown", { n: o.unknown }));
  return parts.join(", ") + (ended.length ? `; ${ended.join(", ")}` : "");
}

export function WhatChanges({ d, type }: { d: DecisionRead; type?: TypeInfo }) {
  const p = d.proposed;
  return (
    <section className="section" aria-label={t("What changes")}>
      <div className="section-head">
        <h2 className="h2">{t("What changes")}</h2>
      </div>
      <dl className="pairs">
        {p?.changes.map((c) =>
          c.property ? (
            <Fragment key={`${c.when}-${c.property}`}>
              <dt>{label(c.property, memberOf(type, c.property)?.unit)}</dt>
              <dd data-change={c.property}>
                {c.before === null || c.before === undefined ? <span className="soft">{t("empty")}</span> : <span className={isWithheld(c.before) ? undefined : "was"}><Value value={c.before} unit={memberOf(type, c.property)?.unit} /></span>}
                <span className="decision-arrow" aria-label={t("becomes")}>→</span>
                <b>
                  <After value={c.after} system={p.sends[0]?.system} unit={memberOf(type, c.property)?.unit} />
                </b>
              </dd>
            </Fragment>
          ) : (
            <Fragment key={`${c.when}-${c.each_of}`}>
              <dt>{t("Each of its {name}", { name: lower(label(c.each_of ?? "")) })}</dt>
              <dd>{t("{names} change", { names: (c.properties ?? []).map((n) => label(n)).join(", ") })}</dd>
            </Fragment>
          ),
        )}
        {p?.links.map((l) => (
          <Fragment key={`${l.kind}-${l.link}`}>
            <dt>{label(l.link)}</dt>
            <dd>
              <Sentence text={l.kind === "link" ? t("Linked to {target}") : t("No longer linked to {target}")} parts={{ target: <After value={l.to} /> }} />
            </dd>
          </Fragment>
        ))}
        {p?.makes.length ? (
          <Fragment>
            <dt>{t("Creates")}</dt>
            <dd>{p.makes.map((m, i) => (isWithheld(m) ? <Withheld key={i} /> : <span key={i}>{t("A new {type}", { type: lower(typeLabel(String(m))) })} </span>))}</dd>
          </Fragment>
        ) : null}
        {p?.sends.map((s) => (
          <Fragment key={`${s.system}.${s.operation}`}>
            <dt>{t("Sends")}</dt>
            <dd data-sends={s.system}>
              {t("{what}, to {whom}", { what: label(s.operation), whom: lower(label(s.system)) })}
              <dl className="decision-sent">
                {s.with.map((w) => (
                  <div key={w.name}>
                    <dt>{label(w.name)}</dt>
                    <dd>
                      <After value={w.value} />
                    </dd>
                  </div>
                ))}
              </dl>
            </dd>
          </Fragment>
        ))}
        {d.impact.amount ? (
          <Fragment>
            <dt>{t("Amount")}</dt>
            <dd className="num">{formatAmount(d.impact.amount.amount, d.impact.amount.currency)}</dd>
          </Fragment>
        ) : null}
        {d.impact.records.map((r) => (
          <Fragment key={r.param}>
            <dt>{label(r.param)}</dt>
            <dd>
              <Record object={r.object} />
            </dd>
          </Fragment>
        ))}
        <Fragment>
          <dt>{t("Reversible")}</dt>
          <dd>{undoWords(d.impact.undo)}</dd>
        </Fragment>
        <Fragment>
          <dt>{t("Approvers")}</dt>
          <dd data-who>{whoDecides(d)}</dd>
        </Fragment>
        {d.impact.also_open?.length ? (
          <Fragment>
            <dt>{t("Other open decisions")}</dt>
            <dd>{d.impact.also_open.map((o) => label(o.action)).join(", ")}</dd>
          </Fragment>
        ) : null}
      </dl>
    </section>
  );
}

export function Why({ d }: { d: DecisionRead }) {
  const who = d.decision.proposed_by;
  const facts = d.why.facts ?? [];
  const reason = textOf(d.why.reason);
  return (
    <section className="section" aria-label={t("Why")}>
      <div className="section-head">
        <h2 className="h2">{t("Why {name} proposed it", { name: who })}</h2>
      </div>
      {isWithheld(d.why.reason) ? (
        <p className="soft">
          <Withheld />
        </p>
      ) : reason ? (
        <Reason text={reason} facts={facts} />
      ) : (
        <p className="soft">{t("No reason was given.")}</p>
      )}
      {d.why.signals?.length ? (
        <p className="meta mt-3">
          {t("Open on it:")}{" "}
          {d.why.signals.map((s, i) => (
            <span key={i}>
              {i > 0 ? ", " : ""}
              {s.rule ? label(s.rule) : <Value value={s.message} />} ({s.severity})
            </span>
          ))}
        </p>
      ) : null}
      {d.why.read?.length ? (
        <>
          <div className="meta decision-read-head">{t("What {name} read", { name: who })}</div>
          <div className="btn-row">
            {d.why.read.map((r) => (
              <SheetLink key={r.object} object={r.object} className="ref" data-read={r.object}>
                <span className="type">
                  {typeLabel(r.object.slice(0, r.object.indexOf("/")))} <Value value={r.title} />
                </span>
                <span className="muted">{r.parts.filter(Boolean).join(", ")}</span>
              </SheetLink>
            ))}
          </div>
        </>
      ) : null}
      {facts.length || d.why.read?.some((r) => r.read_at) ? (
        <details className="sources mt-4">
          <summary>{plural(facts.length, t("source"), t("sources"))}</summary>
          <ol>
            {facts.map((f) =>
              f.withheld ? (
                <li key={f.id}>
                  <Withheld />
                </li>
              ) : (
                <li key={f.id}>
                  {f.field ? label(f.field) : f.tool ? label(f.tool) : t("Read")}
                  {f.about ? (
                    <>
                      {t(", of {type}", { type: lower(typeLabel(f.about.object.slice(0, f.about.object.indexOf("/")))) })} <Value value={f.about.title} />
                    </>
                  ) : null}
                </li>
              ),
            )}
          </ol>
          {d.why.read?.filter((r) => r.read_at).map((r) => (
            <p className="meta" key={r.object}>
              <Link href={asOfPath(r.object, r.read_at)} data-saw={r.object}>
                {typeLabel(r.object.slice(0, r.object.indexOf("/")))} <Value value={r.title} /> {t("as of {date}", { date: formatStamp(r.read_at!) })}
              </Link>
            </p>
          ))}
        </details>
      ) : null}
    </section>
  );
}

/** A context item's name, along the links it follows: "Customer's contact email". */
function contextName(path: string): string {
  const [first, ...rest] = path.split(".");
  return rest.reduce((owner, n) => t("{owner}'s {name}", { owner, name: lower(label(n)) }), label(first));
}

function Matters({ d, type, me }: { d: DecisionRead; type?: TypeInfo; me: Me }) {
  const items = Object.entries(d.context ?? {});
  if (items.length === 0) return null;
  const unitOf = (path: string) => {
    const [first, ...rest] = path.split(".");
    if (rest.length === 0) return memberOf(type, first)?.unit;
    const to = memberOf(type, first)?.to;
    return memberOf(me.catalog.types.find((x) => x.name === to), rest.join("."))?.unit;
  };
  return (
    <div aria-label={t("Context")}>
      <div className="section-head">
        <h2 className="h2">{t("Context")}</h2>
      </div>
      <dl className="pairs">
        {items.map(([name, value]) => (
          <Fragment key={name}>
            <dt>{contextName(name)}</dt>
            <dd data-context={name}>{value && typeof value === "object" && "records" in value ? <Records value={value as { records: { object: string; title: unknown }[] }} /> : <Value value={value} unit={unitOf(name)} />}</dd>
          </Fragment>
        ))}
      </dl>
    </div>
  );
}

function Records({ value }: { value: { records: { object: string; title: unknown }[]; more?: boolean } }) {
  return (
    <>
      {value.records.map((r, i) => (
        <span key={r.object}>
          {i > 0 ? ", " : ""}
          <Record object={r.object} title={r.title} />
        </span>
      ))}
      {value.more ? ` ${t("and more")}` : null}
    </>
  );
}

function Before({ d, type }: { d: DecisionRead; type?: TypeInfo }) {
  const events = d.before.events ?? [];
  const s = d.before.similar;
  const mine = d.before.by_proposer;
  return (
    <div aria-label={t("Before")}>
      <div className="section-head">
        <h2 className="h2">{t("Before")}</h2>
      </div>
      <ul className="timeline">
        {events.map((e) => (
          <li key={e.part} data-event={e.kind}>
            <span className={`dot ${dotOf(e)}`} />
            <span>{eventText(e, type)}</span>
            <span className="when">{formatStamp(e.at)}</span>
          </li>
        ))}
        {events.length === 0 && !d.record.new ? (
          <li>
            <span className="dot data" />
            <span className="soft">{t("No prior history.")}</span>
            <span className="when" />
          </li>
        ) : null}
        <li data-similar>
          <span className="dot data" />
          <span>
            {s.looked_at === 0
              ? t("No prior {action} decisions.", { action: lower(label(s.action)) })
              : t("Last {n} {action} decisions: {outcomes}.", { n: s.looked_at, action: lower(label(s.action)), outcomes: outcomeWords(s.outcomes) })}
            {mine.looked_at > 0 && mine.looked_at !== s.looked_at ? ` ${t("{name}'s {n}: {outcomes}.", { name: mine.proposer, n: mine.looked_at, outcomes: outcomeWords(mine.outcomes) })}` : ""}
          </span>
          <span className="when" />
        </li>
      </ul>
    </div>
  );
}

/** Declining asks for a reason, which whoever proposed it reads before they propose again. */
export function DeclineBox({ busy, onDecline, onCancel }: { busy: boolean; onDecline: (why: string) => void; onCancel: () => void }) {
  const [why, setWhy] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => box.current?.focus(), []);
  const send = (event?: FormEvent) => {
    event?.preventDefault();
    if (why.trim()) onDecline(why.trim());
  };
  return (
    <form className="decision-decline" aria-label={t("Decline")} onSubmit={send}>
      <Field label={t("Reason for declining")}>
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
          {t("Decline")}
        </Button>
        <Button onClick={onCancel}>{t("Cancel")}</Button>
      </div>
    </form>
  );
}

/** Whether a key press is meant for the page, not for something being typed or a panel open over it. */
export function forThePage(event: KeyboardEvent): boolean {
  if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return false;
  const target = event.target as HTMLElement | null;
  if (target && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))) return false;
  return !document.querySelector("[role=dialog], [role=menu], [role=listbox]");
}

export function DecisionView({ id, me, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<DecisionRead>(() => tool("decision", { id }), [id], onSignedOut);
  const [declining, setDeclining] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  useEffect(() => {
    setDeclining(false);
    setProblem(undefined);
  }, [id]);
  const d = read.data;
  const state = d?.decision.state;
  const mayDecide = state === "waiting" && d?.impact.approvals.you_can_decide === true;
  const mustSettle = state === "unknown";

  const act = async (name: string, args: Record<string, unknown>) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool(name, args);
      setDeclining(false);
      onDecided();
    } catch (error) {
      setProblem(describe(error));
      read.reload();
    } finally {
      setBusy(false);
    }
  };
  const approve = () => act("decide", { id, decision: "approve" });
  const decline = (why: string) => act("decide", { id, decision: "decline", note: why });
  const settle = (outcome: "done" | "not_done") => act("settle", { id, outcome });

  // A approves, D declines, and for an outcome to settle, Y says it happened and N that it didn't.
  const keys = useRef({ approve, settle, mayDecide, mustSettle, busy, declining });
  keys.current = { approve, settle, mayDecide, mustSettle, busy, declining };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const k = keys.current;
      if (k.busy || k.declining || !forThePage(event)) return;
      const key = event.key.toLowerCase();
      if (k.mayDecide && key === "a") void k.approve();
      else if (k.mayDecide && key === "d") setDeclining(true);
      else if (k.mustSettle && key === "y") void k.settle("done");
      else if (k.mustSettle && key === "n") void k.settle("not_done");
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (read.problem) return <div className="detail-inner"><p className="problem">{read.problem}</p></div>;
  if (!d) return <div className="detail-inner"><div className="skeleton tall" aria-label={t("Loading")} /></div>;
  const type = me.catalog.types.find((x) => x.name === d.record.type);
  const object = d.record.object;
  const recordName = object ? (
    <SheetLink object={object}>
      {lower(typeLabel(d.record.type))} <Value value={d.record.title ?? object} />
    </SheetLink>
  ) : (
    <>{t("a new {type}", { type: lower(typeLabel(d.record.type)) })}</>
  );
  const more = [
    ...(object ? [{ label: t("Open its record"), onSelect: () => openSheet(object) }] : []),
    { label: t("Open as a dossier"), onSelect: () => navigate(recordPath(d.object)) },
  ];

  return (
    <div className="detail-inner decision-view" data-decision={d.object} data-state={state}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">
        <Sentence text={t("{action} for {record}", { action: label(d.action.name) })} parts={{ record: recordName }} />
      </h1>

      <div className="btn-row decision-buttons">
        {mayDecide ? (
          <>
            <Button variant="primary" disabled={busy} onClick={approve} data-tip="A" data-tip-below>
              <IconCheck size={16} aria-hidden="true" />
              {t("Approve")}
            </Button>
            <Button disabled={busy} onClick={() => setDeclining(true)} data-tip="D" data-tip-below>
              {t("Decline")}
            </Button>
          </>
        ) : mustSettle ? (
          <>
            <Button variant="primary" disabled={busy} onClick={() => settle("done")} data-tip="Y" data-tip-below>
              {t("Confirm done")}
            </Button>
            <Button disabled={busy} onClick={() => settle("not_done")} data-tip="N" data-tip-below>
              {t("Not done")}
            </Button>
          </>
        ) : (
          <span className="meta">{state === "waiting" ? whoDecides(d) : state === "pending" ? t("Pending") : label(state ?? "")}</span>
        )}
        <Menu
          label={t("More")}
          items={more}
          trigger={
            <Button variant="ghost" icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} data-tip={t("More")} data-tip-below />
          }
        />
      </div>
      {mustSettle ? <p className="meta decision-hint">{t("Outcome unknown. Check the other system, then record it below.")}</p> : null}
      {declining ? <DeclineBox busy={busy} onDecline={decline} onCancel={() => setDeclining(false)} /> : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}

      {d.answers?.length ? (
        <section className="section" aria-label={t("Answers")}>
          <div className="section-head">
            <h2 className="h2">{t("Answers")}</h2>
          </div>
          {mustSettle ? <p className="soft">{t("Reply received — message was delivered.")}</p> : null}
          <Answers answers={d.answers} />
        </section>
      ) : null}
      <WhatChanges d={d} type={type} />
      <Why d={d} />
      <div className="section columns">
        <Matters d={d} type={type} me={me} />
        <Before d={d} type={type} />
      </div>
    </div>
  );
}
