// Something proposed, to approve or decline: what changes, why it was proposed, and what happened before.

import { Fragment, type ReactNode } from "react";
import { IconDots, IconSparkles } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { useLoad, useTry } from "../load";
import { openCopilot } from "../copilot";
import { Link, navigate } from "../router";
import { asOfPath, formatAmount, formatNumber, formatStamp, label, lower, memberOf, plural, recordPath, typeLabel, typeOf } from "../format";
import { t, fill } from "../i18n";
import { Button, Menu } from "../ui";
import { dotOf, eventText } from "../pages/DossierTimeline";
import type { HistoryEvent } from "../pages/DossierTypes";
import { SheetLink, Value, Withheld } from "./Value";
import type { Run } from "./Runs";
import { Answers, type Answer } from "./Answers";
import { isWithheld, plainText } from "../values";
import { Decision, Unread, type Move } from "./Decision";

type Fact = { id: number; withheld?: true; shown?: string; value?: unknown; field?: string | null; about?: { object: string; title: unknown } | null; tool?: string; part?: string };
type ReadRecord = { object: string; title: unknown; parts: string[]; read_at?: string };
type Change = { property?: string; before?: unknown; after?: unknown; each_of?: string; properties?: string[]; when: string };
type Signal = { rule?: string | null; severity: string; meaning?: string | null; message?: unknown };
type Outcomes = Partial<Record<"approved" | "declined" | "withdrawn" | "not_needed" | "done" | "not_done" | "rejected" | "unknown", number>>;

type DecisionRead = {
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

/** One record named on screen: its type and title, opening beside the queue. */
function Record({ object, title }: { object: string; title?: unknown }) {
  return (
    <SheetLink object={object}>
      {typeLabel(typeOf(object))} <Value value={title ?? object} />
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

function undoWords(undo?: string): string {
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

/** What the action does and what it's worth, as pairs, with what the action says matters among them. */
function WhatChanges({ d, type, me }: { d: DecisionRead; type?: TypeInfo; me: Me }) {
  const p = d.proposed;
  const a = d.impact.approvals;
  // That it's theirs alone to decide is what the buttons say.
  const onlyYou = d.decision.state === "waiting" && a.you_can_decide && (a.still_needed ?? 1) <= 1 && !a.approved_by.length;
  return (
    <section className="section" aria-label={t("What changes")}>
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
              {fill(l.kind === "link" ? t("Linked to {target}") : t("No longer linked to {target}"), { target: <After value={l.to} /> })}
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
            <dd data-sends={s.system}>{t("{what}, to {whom}", { what: label(s.operation), whom: lower(label(s.system)) })}</dd>
            {s.with.filter((w) => w.value !== null && w.value !== "").map((w) => (
              <Fragment key={w.name}>
                <dt>{label(w.name)}</dt>
                <dd>
                  <After value={w.value} />
                </dd>
              </Fragment>
            ))}
          </Fragment>
        ))}
        <Matters d={d} type={type} me={me} />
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
          <dt>{t("Undo")}</dt>
          <dd>{undoWords(d.impact.undo)}</dd>
        </Fragment>
        {onlyYou ? null : (
          <Fragment>
            <dt>{t("Approvers")}</dt>
            <dd data-who>{whoDecides(d)}</dd>
          </Fragment>
        )}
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

function Why({ d }: { d: DecisionRead }) {
  const facts = d.why.facts ?? [];
  const read = d.why.read ?? [];
  const reason = plainText(d.why.reason);
  return (
    <section className="section" aria-label={t("Why")}>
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
      {facts.length || read.length ? (
        <details className="sources mt-4">
          <summary>{plural(facts.length || read.length, t("source"), t("sources"))}</summary>
          {read.length ? (
            <div className="btn-row">
              {read.map((r) => (
                <SheetLink key={r.object} object={r.object} className="ref" data-read={r.object}>
                  <span className="type">
                    {typeLabel(typeOf(r.object))} <Value value={r.title} />
                  </span>
                  <span className="muted">{r.parts.filter(Boolean).join(", ")}</span>
                </SheetLink>
              ))}
            </div>
          ) : null}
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
                      {t(", of {type}", { type: lower(typeLabel(typeOf(f.about.object))) })} <Value value={f.about.title} />
                    </>
                  ) : null}
                </li>
              ),
            )}
          </ol>
          {read.filter((r) => r.read_at).map((r) => (
            <p className="meta" key={r.object}>
              <Link href={asOfPath(r.object, r.read_at)} data-saw={r.object}>
                {typeLabel(typeOf(r.object))} <Value value={r.title} /> {t("as of {date}", { date: formatStamp(r.read_at!) })}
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
  // What's sent already says some of it.
  const sent = (d.proposed?.sends ?? []).flatMap((s) => s.with);
  const items = Object.entries(d.context ?? {}).filter(([name, value]) => !sent.some((w) => w.name === name && JSON.stringify(w.value) === JSON.stringify(value)));
  if (items.length === 0) return null;
  const unitOf = (path: string) => {
    const [first, ...rest] = path.split(".");
    if (rest.length === 0) return memberOf(type, first)?.unit;
    const to = memberOf(type, first)?.to;
    return memberOf(me.catalog.types.find((x) => x.name === to), rest.join("."))?.unit;
  };
  return (
    <>
        {items.map(([name, value]) => (
          <Fragment key={name}>
            <dt>{contextName(name)}</dt>
            <dd data-context={name}>{value && typeof value === "object" && "records" in value ? <Records value={value as { records: { object: string; title: unknown }[] }} /> : <Value value={value} unit={unitOf(name)} />}</dd>
          </Fragment>
        ))}
    </>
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
  if (events.length === 0 && s.looked_at === 0 && mine.looked_at === 0) return null;
  return (
    <section className="section" aria-label={t("Earlier")}>
      <div className="section-head">
        <h2 className="h2">{t("Earlier")}</h2>
      </div>
      <ul className="timeline">
        {events.map((e) => (
          <li key={e.part} data-event={e.kind}>
            <span className={`dot ${dotOf(e)}`} />
            <span>{eventText(e, type)}</span>
            <span className="when">{formatStamp(e.at)}</span>
          </li>
        ))}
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
    </section>
  );
}

export function DecisionView({ id, me, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<DecisionRead>(() => tool("decision", { id }), [id], onSignedOut);
  const { busy, problem, attempt } = useTry();
  const d = read.data;
  if (read.problem || !d) return <Unread problem={read.problem} />;
  const { state } = d.decision;
  const act = (name: string, args: Record<string, unknown>) => (why: string) =>
    void attempt(async () => {
      await tool(name, why ? { id, ...args, note: why } : { id, ...args });
      onDecided();
    }, () => read.reload());
  const mayDecide = state === "waiting" && d.impact.approvals.you_can_decide === true;
  const mustSettle = state === "unknown";
  const [yes, no]: (Move | undefined)[] = mayDecide
    ? [{ label: t("Approve"), run: act("decide", { decision: "approve" }) }, { label: t("Decline"), asks: t("Reason for declining"), run: act("decide", { decision: "decline" }) }]
    : mustSettle
      ? [{ label: t("Confirm done"), run: act("settle", { outcome: "done" }) }, { label: t("Not done"), run: act("settle", { outcome: "not_done" }) }]
      : [];
  const type = me.catalog.types.find((x) => x.name === d.record.type);
  const object = d.record.object;

  return (
    <Decision
      data-decision={d.object}
      data-state={state}
      title={object ? <SheetLink object={object}><Value value={d.record.title ?? object} /></SheetLink> : t("A new {type}", { type: lower(typeLabel(d.record.type)) })}
      from={eyebrow}
      yes={yes}
      no={no}
      said={yes ? undefined : state === "waiting" ? whoDecides(d) : state === "pending" ? t("Pending") : label(state)}
      note={mustSettle ? t("Outcome unknown. Check the other system, then record it here.") : undefined}
      busy={busy}
      problem={problem}
      others={
        <>
          {me.kind === "person" ? <Button icon={<IconSparkles size={16} aria-hidden="true" />} onClick={() => openCopilot({ about: { kind: "record", object: d.object }, fresh: true })}>{t("Ask")}</Button> : null}
          <Menu
            label={t("More")}
            items={[{ label: t("Open as a page"), onSelect: () => navigate(recordPath(d.object)) }]}
            trigger={<Button variant="ghost" icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} data-tip={t("More")} data-tip-below />}
          />
        </>
      }
    >
      {d.answers?.length ? (
        <section className="section" aria-label={t("Answers")}>
          <div className="section-head">
            <h2 className="h2">{t("Answers")}</h2>
          </div>
          {mustSettle ? <p className="soft">{t("Reply received — message was delivered.")}</p> : null}
          <Answers answers={d.answers} />
        </section>
      ) : null}
      <WhatChanges d={d} type={type} me={me} />
      <Why d={d} />
      <Before d={d} type={type} />
    </Decision>
  );
}
