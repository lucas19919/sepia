// Decided: the record of every decision that's no longer waiting. Each says who proposed it and why,
// who decided it and what they said, what happened to its write, and its effect once known. It's filtered by person,
// agent, action and outcome, kept in the address, and each filter counts what the others leave. The engine's `decided`
// reads it all through the guard, so a decision about a record this person can't read isn't here, or counted.

import { Fragment, useEffect, useState } from "react";
import { IconArrowRight, IconChecks } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { navigate, replace, useSearch } from "../router";
import { ago, formatDate, formatNumber, label, recordPath, typeLabel } from "../format";
import { k, t } from "../i18n";
import { Button, EmptyState, Segmented, Select, SplitPane } from "../ui";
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
const OUTCOME_TONE: Partial<Record<Outcome, string>> = { rejected: "alert", unknown: "decide" };

const FILTERS: { name: Filter; any: string; label: string }[] = [
  { name: "person", any: k("Anyone"), label: k("Person") },
  { name: "agent", any: k("Any agent"), label: k("Agent") },
  { name: "action", any: k("Any action"), label: k("Action") },
  { name: "outcome", any: k("Any outcome"), label: k("Outcome") },
];

/** Waiting and Decided are two views of Decisions, each at its own address. */
export function DecisionViews({ on }: { on: "waiting" | "decided" }) {
  return (
    <Segmented
      aria-label={t("View")}
      size="s"
      value={on}
      onChange={(v) => navigate(v === "decided" ? "/decisions/decided" : "/decisions")}
      options={[
        { value: "waiting", label: t("Waiting") },
        { value: "decided", label: t("Decided") },
      ]}
    />
  );
}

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
  return <span className={`ui-badge${tone ? ` tone-${tone}` : ""}`}>{outcome in OUTCOME_WORDS ? t(OUTCOME_WORDS[outcome]) : label(outcome)}</span>;
}

function Item({ d, on, onSelect }: { d: Decided; on: boolean; onSelect: () => void }) {
  const name = useNames();
  return (
    <button type="button" className={`row${on ? " on" : ""}`} aria-current={on ? "true" : undefined} onClick={onSelect} data-decision={d.decision}>
      <div className="grow min-w-0">
        <div className="row-title">
          {label(d.action)}
          {d.answers?.length ? <> <span className="ui-badge">{d.answers.length === 1 ? t("Answered") : t("{n} answers", { n: d.answers.length })}</span></> : null}
        </div>
        <div className="row-sub">
          {d.object ? <>{typeLabel(d.type)} <Value value={d.object} /> · </> : null}
          {decidedWords(d, name)}
        </div>
      </div>
      <div className="ui-row-end">
        <Kind outcome={d.write.state} />
        <span className="meta">{ago(lastMoved(d))}</span>
      </div>
    </button>
  );
}

/** What someone wrote, as words of theirs, or that it's withheld. */
function Said({ value }: { value: unknown }) {
  if (value === null || value === undefined) return null;
  return (
    <span className="decided-said" data-said>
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
    <article className="choice-detail" data-decided={d.decision}>
      <header className="choice-head">
        <div className="eyebrow">
          <Kind outcome={d.write.state} />
          <span className="meta">
            {decidedWords(d, name)} · {formatDate(lastMoved(d))}
          </span>
        </div>
        <h2 className="title">{label(d.action)}</h2>
        <div className="ui-actions">
          <Button onClick={() => navigate(recordPath(d.decision))}>
            {t("View decision")}
            <IconArrowRight size={16} aria-hidden="true" />
          </Button>
        </div>
      </header>
      <dl className="pairs">
        {d.object ? (
          <>
            <dt>{t("About")}</dt>
            <dd>
              <SheetLink object={d.object}>
                {typeLabel(d.type)} <Value value={d.object} />
              </SheetLink>
            </dd>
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

export function DecidedPage({ onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const search = useSearch();
  const chosen: Partial<Record<Filter, string>> = {};
  for (const f of FILTERS) {
    const v = search.get(f.name);
    if (v) chosen[f.name] = v;
  }
  const picked = search.get("pick") ?? undefined;
  const [limit, setLimit] = useState(50);
  const key = JSON.stringify(chosen);
  const reply = useLoad<Reply>(() => tool("decided", { ...chosen, limit }), [key, limit], onSignedOut);
  const decisions = reply.data?.decisions ?? [];
  const selected = decisions.find((d) => d.decision === picked) ?? decisions[0];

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

  const counted = (f: Filter) => {
    const values = reply.data?.filters[f] ?? [];
    const current = chosen[f];
    const options = values.map((v) => ({ value: v.value, label: `${valueWords(f, v.value)} · ${v.count}` }));
    if (current && !values.some((v) => v.value === current)) options.push({ value: current, label: `${valueWords(f, current)} · 0` });
    return [{ value: "", label: t(FILTERS.find((x) => x.name === f)!.any) }, ...options];
  };

  const filtered = Object.keys(chosen).length > 0;
  const totalText = reply.data
    ? filtered
      ? `${formatNumber(reply.data.matching)} / ${formatNumber(reply.data.total)}${reply.data.more ? "+" : ""}`
      : `${formatNumber(reply.data.total)}${reply.data.more ? "+" : ""}`
    : undefined;

  const top = (
    <>
      <div className="ui-page-title-row">
        <h1 className="title">{t("Decisions")}</h1>
        <DecisionViews on="decided" />
        {totalText ? <span className="meta num">{totalText}</span> : null}
      </div>
      <div className="ui-toolbar-group">
        {FILTERS.map((f) => (
          <Select key={f.name} aria-label={t(f.label)} size="s" value={chosen[f.name] ?? ""} onChange={(v) => set({ [f.name]: v || undefined, pick: undefined })} options={counted(f.name)} />
        ))}
        {filtered ? (
          <Button variant="ghost" onClick={() => set({ person: undefined, agent: undefined, action: undefined, outcome: undefined, pick: undefined })}>
            {t("Clear")}
          </Button>
        ) : null}
      </div>
    </>
  );

  const rail = !reply.data ? (
    <div className="skeleton tall" aria-label={t("Loading")} />
  ) : decisions.length === 0 ? (
    <EmptyState icon={<IconChecks size={28} />}>{filtered ? t("No matching decisions.") : t("No decisions yet.")}</EmptyState>
  ) : (
    <>
      {decisions.map((d) => (
        <Item key={d.decision} d={d} on={d.decision === selected?.decision} onSelect={() => set({ pick: d.decision })} />
      ))}
      {reply.data.matching > decisions.length ? (
        <Button variant="ghost" onClick={() => setLimit((n) => Math.min(n + 50, 200))} disabled={limit >= 200}>
          {limit >= 200 ? t("The newest {n} are shown", { n: decisions.length }) : t("Show more")}
        </Button>
      ) : null}
    </>
  );

  return (
    <>
      {reply.problem ? <p className="problem">{reply.problem}</p> : null}
      <SplitPane className="decisions-work decided" loaded={reply.data !== undefined} top={top} railLabel={t("Decided")} rail={rail} detailLabel={t("The decision")} detail={selected ? <Detail d={selected} /> : null} />
    </>
  );
}
