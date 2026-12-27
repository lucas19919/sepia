// Decided: every decision that's no longer waiting, who made it, and what came of it.

import { Fragment, useEffect, useState } from "react";
import { tool, type Me } from "../api";
import { useOnScreen } from "../copilot";
import { useLoad } from "../load";
import { navigate, replace, useSearch } from "../router";
import { formatAmount, formatDate, formatNumber, label, lower, recordPath, typeLabel, whenWords } from "../format";
import { k, t } from "../i18n";
import { Button } from "../ui";
import { SidePanel } from "../components/DecisionPanel";
import { ListBar } from "../components/ListBar";
import { RowsTable, type Col } from "../components/RowsTable";
import { SheetLink, Value } from "../components/Value";
import { Answers, type Answer } from "../components/Answers";
import { useNames } from "../people";

type Outcome = "done" | "rejected" | "unknown" | "not_done" | "pending" | "declined" | "withdrawn" | "stopped";

type Decided = {
  decision: string;
  run: number;
  type: string;
  action: string;
  meaning?: string;
  object?: string;
  outcome: "approved" | "declined" | "withdrawn" | "not_needed";
  proposed_by: { id: string; kind?: "person" | "agent" | null };
  proposed_at: string;
  reason: unknown;
  decided: { by: string; decision: "approved" | "declined"; note: unknown; at: string }[];
  approvals_needed: number;
  hours_to_decide?: number | null;
  write: { state: Outcome; finished_at?: string | null; message?: unknown; settled_by?: string };
  effect?: { known: boolean; signals: { signal: string; rule?: string | null; meaning?: string; severity?: string; closed_at?: string | null; days_after?: number }[] };
  /** The largest money it was run with, as the reader may see it. */
  amount?: { amount: number | string; currency: string } | null;
  /** Emailed replies to what it sent, oldest first. */
  answers?: Answer[];
};

type FilterValue = { value: string; count: number; meaning?: string };
type Filter = "person" | "agent" | "action" | "outcome";
type Reply = { total: number; matching: number; more?: boolean; decisions: Decided[]; filters: Record<Filter, FilterValue[]> };

/** What happened to a decision's write, said plainly. */
const OUTCOME_WORDS: Record<Outcome, string> = {
  done: k("Done"),
  rejected: k("Refused"),
  unknown: k("Unknown"),
  not_done: k("Not done"),
  pending: k("Being sent"),
  declined: k("Declined"),
  withdrawn: k("Withdrawn"),
  stopped: k("Stopped"),
};

// Red where something went wrong, amber where a person must still settle it, and no colour otherwise.
const OUTCOME_TONE: Partial<Record<Outcome, string>> = { rejected: "alert", declined: "alert", unknown: "decide" };

const FILTERS: { name: Filter; label: string }[] = [
  { name: "person", label: k("Person") },
  { name: "agent", label: k("Agent") },
  { name: "action", label: k("Action") },
  { name: "outcome", label: k("Outcome") },
];

/** A filter's value, in words: an action by what it's called on its type, an outcome by what happened. */
function valueWords(filter: Filter, value: string): string {
  if (filter === "outcome") return value in OUTCOME_WORDS ? t(OUTCOME_WORDS[value as Outcome]) : label(value);
  if (filter === "action") {
    const [ty, action] = value.split(".");
    return `${label(action ?? value)} · ${typeLabel(ty ?? "")}`;
  }
  return value;
}

/** Names a person by their name, else their sign-in name. */
type Namer = (id?: string | null) => string;

function who(name: Namer, id: string, kind?: string | null): string {
  return kind === "agent" ? t("{name}, an agent", { name: id }) : name(id);
}

/** Who decided it, in a few words, for the list. */
function decidedWords(d: Decided, name: Namer): string {
  if (d.outcome === "not_needed") return t("{name} (auto)", { name: d.proposed_by.id });
  if (d.outcome === "withdrawn") return t("withdrawn by {name}", { name: name(d.proposed_by.id) });
  const people = [...new Set(d.decided.map((x) => x.by))];
  return people.length ? people.map(name).join(", ") : name(d.proposed_by.id);
}

function lastMoved(d: Decided): string {
  return d.write.finished_at ?? d.decided[d.decided.length - 1]?.at ?? d.proposed_at;
}

function Kind({ outcome }: { outcome: Outcome }) {
  const tone = OUTCOME_TONE[outcome];
  return <span className={`tag${tone ? ` ${tone}` : ""}`}>{outcome in OUTCOME_WORDS ? t(OUTCOME_WORDS[outcome]) : label(outcome)}</span>;
}

/** What someone wrote, as words of theirs, or that it's withheld. */
function Said({ value }: { value: unknown }) {
  if (value === null || value === undefined) return null;
  return (
    <span className="soft block mt-1" data-said>
      <Value value={value} />
    </span>
  );
}

/** Who proposed it and why, and who decided it and what they said, in order. */
function History({ d }: { d: Decided }) {
  const name = useNames();
  return (
    <ul className="timeline">
      <li>
        <span className={`dot ${d.proposed_by.kind === "agent" ? "agent" : "person"}`} />
        <span>
          {t("Proposed by {name}", { name: who(name, d.proposed_by.id, d.proposed_by.kind) })}
          <Said value={d.reason} />
        </span>
        <span className="when">{formatDate(d.proposed_at)}</span>
      </li>
      {d.decided.map((x, n) => (
        <li key={n}>
          <span className={`dot ${x.decision === "declined" ? "decide" : "person"}`} />
          <span>
            {x.decision === "declined" ? t("Declined by {name}", { name: name(x.by) }) : t("Approved by {name}", { name: name(x.by) })}
            <Said value={x.note} />
          </span>
          <span className="when">{formatDate(x.at)}</span>
        </li>
      ))}
      {d.outcome === "not_needed" ? (
        <li>
          <span className="dot" />
          <span>{t("Auto-approved (no approval required)")}</span>
          <span className="when" />
        </li>
      ) : null}
      {d.outcome === "withdrawn" ? (
        <li>
          <span className="dot" />
          <span>{t("Withdrawn by {name}", { name: d.proposed_by.id })}</span>
          <span className="when">{d.write.finished_at ? formatDate(d.write.finished_at) : null}</span>
        </li>
      ) : null}
    </ul>
  );
}

/** What happened to the write, in words, from its outcome. */
function writeWords(state: Outcome): string {
  switch (state) {
    case "done":
      return t("Completed");
    case "rejected":
      return t("Refused by target system");
    case "unknown":
      return t("Unknown — needs confirmation");
    case "not_done":
      return t("Not executed");
    case "pending":
      return t("Pending");
    case "declined":
      return t("Not executed (declined)");
    case "withdrawn":
      return t("Not executed (withdrawn)");
    case "stopped":
      return t("Not executed (stopped in its countdown)");
  }
}

function days(n: number): string {
  if (n < 1) return t("the same day");
  const whole = Math.round(n);
  return whole === 1 ? t("{n} day after", { n: whole }) : t("{n} days after", { n: whole });
}

/** Its effect: what was open on the record when the write was done, and whether each has closed since. */
function Effect({ d }: { d: Decided }) {
  const signals = d.effect?.signals ?? [];
  if (d.write.state !== "done" || !signals.length) return null;
  const open = signals.filter((s) => !s.closed_at).length;
  return (
    <section className="section" aria-label={t("Effect")}>
      <div className="section-head">
        <h2 className="h2">{t("Effect")}</h2>
      </div>
      <p className="mb-3">
        {d.effect?.known ? t("All linked signals closed.") : t("{open} of {n} signals still open.", { open, n: signals.length })}
      </p>
      <dl className="pairs">
        {signals.map((s) => (
          <Fragment key={s.signal}>
            <dt data-signal={s.signal} data-said>
              {s.meaning ?? (s.rule ? label(s.rule) : t("Signal"))}
            </dt>
            <dd>{s.closed_at ? t("Closed {when}, {date}", { when: days(s.days_after ?? 0), date: formatDate(s.closed_at) }) : <span className="kind alert">{t("Still open")}</span>}</dd>
          </Fragment>
        ))}
      </dl>
    </section>
  );
}

function Detail({ d }: { d: Decided }) {
  const name = useNames();
  return (
    <article className="detail-inner" data-decided={d.decision}>
      <h1 className="h1">{d.object ? <SheetLink object={d.object}><Value value={d.object} /></SheetLink> : t("A new {type}", { type: lower(typeLabel(d.type)) })}</h1>
      <div className="eyebrow">
        <Kind outcome={d.write.state} /> {label(d.action)} · {decidedWords(d, name)}, {formatDate(lastMoved(d))}
      </div>
      <div className="btn-row decision-buttons">
        <Button onClick={() => navigate(recordPath(d.decision))}>{t("Open as a page")}</Button>
      </div>
      <dl className="pairs">
        {d.amount ? (
          <>
            <dt>{t("Value")}</dt>
            <dd className="num">{formatAmount(d.amount.amount, d.amount.currency)}</dd>
          </>
        ) : null}
        {d.hours_to_decide !== null && d.hours_to_decide !== undefined ? (
          <>
            <dt>{t("Decision time")}</dt>
            <dd>{d.hours_to_decide < 1 ? t("Under an hour") : d.hours_to_decide < 48 ? t("{n} hours", { n: Math.round(d.hours_to_decide) }) : t("{n} days", { n: Math.round(d.hours_to_decide / 24) })}</dd>
          </>
        ) : null}
      </dl>

      <section className="section" aria-label={t("History")}>
        <div className="section-head">
          <h2 className="h2">{t("History")}</h2>
        </div>
        <History d={d} />
      </section>

      <section className="section" aria-label={t("Execution")}>
        <div className="section-head">
          <h2 className="h2">{t("Execution")}</h2>
        </div>
        <dl className="pairs">
          <dt>{t("Outcome")}</dt>
          <dd>{writeWords(d.write.state)}</dd>
          {d.write.finished_at ? (
            <>
              <dt>{t("When")}</dt>
              <dd>{formatDate(d.write.finished_at)}</dd>
            </>
          ) : null}
          {d.write.message !== undefined ? (
            <>
              <dt>{t("Response")}</dt>
              <dd data-said>
                <Value value={d.write.message} />
              </dd>
            </>
          ) : null}
          {d.write.settled_by ? (
            <>
              <dt>{t("Settled by")}</dt>
              <dd>{d.write.settled_by}</dd>
            </>
          ) : null}
        </dl>
      </section>

      {d.answers?.length ? (
        <section className="section" aria-label={t("Answers")}>
          <div className="section-head">
            <h2 className="h2">{t("Answers")}</h2>
          </div>
          <Answers answers={d.answers} />
        </section>
      ) : null}

      <Effect d={d} />
    </article>
  );
}

/** What's typed can be found in a decision's own words. A record's title comes by its address, so it isn't searched. */
const wordsOf = (d: Decided, name: Namer) => [label(d.action), typeLabel(d.type), d.object ?? "", decidedWords(d, name), valueWords("outcome", d.write.state)].join(" ").toLowerCase();

const COLS = (name: Namer): Col<Decided>[] => [
  { key: "action", label: t("Decision"), cell: (d) => <>{label(d.action)}{d.answers?.length ? <> <span className="tag">{d.answers.length === 1 ? t("Answered") : t("{n} answers", { n: d.answers.length })}</span></> : null}</>, by: (d) => label(d.action) },
  { key: "about", label: t("About"), cell: (d) => (d.object ? <Value value={d.object} /> : t("A new {type}", { type: lower(typeLabel(d.type)) })) },
  { key: "by", label: t("Decided by"), cell: (d) => decidedWords(d, name), by: (d) => decidedWords(d, name) },
  { key: "outcome", label: t("Outcome"), cell: (d) => <Kind outcome={d.write.state} />, by: (d) => d.write.state },
  { key: "value", label: t("Value"), number: true, cell: (d) => (d.amount ? formatAmount(d.amount.amount, d.amount.currency) : null), by: (d) => (d.amount ? Number(d.amount.amount) : undefined) },
  { key: "when", label: t("When"), number: true, cell: (d) => whenWords(lastMoved(d)), by: lastMoved },
];

export function DecidedPage({ onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const search = useSearch();
  const name = useNames();
  const chosen: Partial<Record<Filter, string>> = {};
  for (const f of FILTERS) {
    const v = search.get(f.name);
    if (v) chosen[f.name] = v;
  }
  const picked = search.get("pick") ?? undefined;
  const [text, setText] = useState("");
  const [limit, setLimit] = useState(50);
  const key = JSON.stringify(chosen);
  const reply = useLoad<Reply>(() => tool("decided", { ...chosen, limit }), [key, limit], onSignedOut);
  const decisions = reply.data?.decisions ?? [];
  const shown = decisions.filter((d) => text.toLowerCase().split(/\s+/).every((w) => wordsOf(d, name).includes(w)));
  const selected = decisions.find((d) => d.decision === picked);
  useOnScreen(selected ? { kind: "record", object: selected.decision } : undefined);

  // The filters and what's picked live in the address, so a view of the record can be linked to.
  const set = (changes: Record<string, string | undefined>) => {
    const next = new URLSearchParams(window.location.search);
    for (const [name, value] of Object.entries(changes)) {
      if (value) next.set(name, value);
      else next.delete(name);
    }
    const rest = next.toString();
    replace(`${window.location.pathname}${rest ? `?${rest}` : ""}`);
  };
  useEffect(() => setLimit(50), [key]);

  const plus = reply.data?.more ? "+" : "";
  const n = text.trim() ? shown.length : reply.data?.matching ?? 0;
  return (
    <div className="pv">
      <div className="pv-head">
        <h1>{t("Decided")}</h1>
        {reply.data ? <span className="pv-count">{n !== reply.data.total ? t("{n} of {all}", { n: formatNumber(n), all: `${formatNumber(reply.data.total)}${plus}` }) : `${formatNumber(reply.data.total)}${plus}`}</span> : null}
      </div>
      {/* With nothing decided yet there's nothing to find. */}
      {reply.data?.total === 0 ? null : <ListBar
        text={text}
        onText={setText}
        placeholder={t("Search decisions")}
        picks={Object.fromEntries(Object.entries(chosen).map(([f, v]) => [f, [v]]))}
        onPicks={(picks) => set({ ...Object.fromEntries(FILTERS.map((f) => [f.name, picks[f.name]?.[0]])), pick: undefined })}
        groups={FILTERS.map((f) => ({
          id: f.name,
          name: t(f.label),
          single: true,
          options: (reply.data?.filters[f.name] ?? []).map((v) => ({ value: v.value, label: f.name === "person" ? name(v.value) : valueWords(f.name, v.value), count: v.count })),
        }))}
      />}
      {reply.problem ? <p className="problem">{reply.problem}</p> : null}
      <div className="card list-results">
        {!reply.data ? (
          reply.problem ? null : <div className="skeleton tall" aria-label={t("Loading")} />
        ) : (
          <RowsTable
            rows={shown}
            cols={COLS(name)}
            rowKey={(d) => d.decision}
            rowName={(d) => `${label(d.action)} ${d.object ?? ""}`}
            open={selected?.decision}
            onOpen={(d) => set({ pick: d.decision })}
            attr="data-decision"
            empty={reply.data.total ? t("Nothing matches.") : t("No decisions yet.")}
          />
        )}
        {reply.data && reply.data.matching > decisions.length ? (
          <div className="table-foot">
            <span className="quiet small">{t("{n} of {all}", { n: formatNumber(decisions.length), all: `${formatNumber(reply.data.matching)}${plus}` })}</span>
            {limit < 200 ? <Button onClick={() => setLimit((n) => Math.min(n + 50, 200))} disabled={reply.loading}>{t("Show more")}</Button> : null}
          </div>
        ) : null}
      </div>
      {selected ? (
        <SidePanel name={t("The decision")} onClose={() => set({ pick: undefined })}>
          <Detail d={selected} />
        </SidePanel>
      ) : null}
    </div>
  );
}
