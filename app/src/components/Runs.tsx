// A run that needs a person, or is in progress. What needs a decision is amber everywhere, what came back unknown is
// red, and an agent's proposal never looks like a person's. A run waiting out its undo window counts down, and
// whoever may run its action may stop it until it goes ahead.

import { useEffect, useState } from "react";
import { IconAlertTriangle, IconClockPause, IconRobot, IconSend, IconUser, IconUserCheck } from "@tabler/icons-react";
import { tool } from "../api";
import { describe } from "../load";
import { Link } from "../router";
import { asOfPath, formatStamp, label, recordPath, typeLabel } from "../format";
import { t } from "../i18n";
import { Button, Field, TextInput } from "../ui";
import { Value } from "./Value";
import { SourceMark, type Quote } from "./Quote";

export type Run = {
  run: number;
  action: string;
  state: string;
  proposed_by: string;
  proposed_by_kind?: string;
  on_behalf_of?: string;
  reason: unknown;
  params: Record<string, unknown>;
  decisions: { person: string; decision: string; note: unknown }[];
  created_at: string;
  object?: string;
  title?: unknown;
  approvals_still_needed?: number;
  you_can_decide?: boolean;
  message?: unknown;
  /** What backs it: the numbers its reason cites, the parts of semantic objects the agent read, and when it read each. */
  evidence?: { facts?: unknown[]; parts_read?: string[]; read_at?: Record<string, string> } | unknown[] | { withheld: true };
  /** Waiting out its undo window: when it goes ahead, how long that was when it was read, and whether this reader may stop it. */
  goes_at?: string;
  seconds_left?: number;
  you_can_stop?: boolean;
  /** Stopped in its window, and by whom: a person, or `sepia` when it couldn't go ahead. */
  stopped_by?: string;
  stopped_at?: string;
  went_ahead_at?: string;
  /** The inputs read from a document: where, who read them, and how sure a model was. */
  quotes?: Record<string, Quote>;
};

function stampTime(at: string): number {
  return Date.parse(at.replace(" ", "T").replace(/\+00$/, "Z"));
}

/** Minutes and seconds, as a countdown shows them. */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** How long a scheduled run has left, counting down each second from what the engine said when it was read. */
export function useSecondsLeft(run: Run): number {
  const [read] = useState(() => Date.now());
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  return Math.max(0, (run.seconds_left ?? 0) - Math.floor((now - read) / 1000));
}

/** A scheduled run's countdown, its bar and Stop, on its record and under "Going ahead soon" in Decisions. When its
 * time is up it shows that it's going ahead, and reads again once Sepia has taken it ahead. */
export function Countdown({ run, onChanged, children }: { run: Run; onChanged: () => void; children?: React.ReactNode }) {
  const left = useSecondsLeft(run);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const total = run.goes_at ? Math.max(1, (stampTime(run.goes_at) - stampTime(run.created_at)) / 1000) : Math.max(1, run.seconds_left ?? 1);
  // Sepia takes a due run ahead within a few seconds, so the record is read again a little after its time.
  useEffect(() => {
    if (left > 0) return;
    const timer = window.setTimeout(onChanged, 6000);
    return () => window.clearTimeout(timer);
  }, [left === 0]);
  const stop = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("stop_run", { id: run.run });
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="countdown" data-run={run.run} data-scheduled>
      <span className="countdown-clock" aria-label={t("Time left")}>{clock(left)}</span>
      <div className="grow">
        <div className="small">{left > 0 ? children : t("Going ahead now: {name}", { name: label(run.action) })}</div>
        <div className="countdown-bar" aria-hidden="true">
          <span style={{ width: `${Math.min(100, (left / total) * 100)}%` }} />
        </div>
        {problem ? <div className="problem">{problem}</div> : null}
      </div>
      {run.you_can_stop && left > 0 ? <Button disabled={busy} onClick={stop}>{t("Stop")}</Button> : null}
    </div>
  );
}

/** The parts of records an agent read before proposing, grouped by record so fields read cleanly. */
function PartsRead({ run }: { run: Run }) {
  const evidence = run.evidence && !Array.isArray(run.evidence) && "parts_read" in run.evidence ? run.evidence : undefined;
  const parts = evidence?.parts_read ?? [];
  if (parts.length === 0) return null;
  const readAt = evidence?.read_at ?? {};
  const grouped = new Map<string, string[]>();
  for (const part of parts) {
    const hash = part.indexOf("#");
    const object = hash >= 0 ? part.slice(0, hash) : part;
    const field = hash >= 0 ? part.slice(hash + 1) : "";
    const list = grouped.get(object) ?? [];
    if (field && !list.includes(field)) list.push(field);
    grouped.set(object, list);
  }
  const objects = Array.from(new Set([...Object.keys(readAt), ...grouped.keys()]));
  return (
    <details className="quiet t-s mt-1 parts-read">
      <summary>{t("Sources read: {n}", { n: parts.length })}</summary>
      <ul>
        {objects.map((object) => {
          const slash = object.indexOf("/");
          const title = slash >= 0 ? `${typeLabel(object.slice(0, slash))} ${object.slice(slash + 1)}` : object;
          const at = readAt[object];
          const fields = grouped.get(object) ?? [];
          return (
            <li key={object}>
              <Link href={asOfPath(object, at)} data-saw={object}>
                {title}
                {at ? ` ${t("as of {when}", { when: formatStamp(at) })}` : ""}
              </Link>
              {fields.length > 0 ? <span className="quiet"> · {fields.map((f) => label(f)).join(", ")}</span> : null}
            </li>
          );
        })}
      </ul>
    </details>
  );
}

export function Proposer({ run }: { run: Run }) {
  const Icon = run.proposed_by_kind === "agent" ? IconRobot : IconUser;
  return (
    <span className="proposer">
      <Icon size={14} stroke={1.75} aria-hidden="true" />
      {run.proposed_by}
      {run.proposed_by_kind === "agent" ? <span className="badge">{t("Agent")}</span> : null}
      {run.on_behalf_of ? <span className="quiet"> {t("for {name}", { name: run.on_behalf_of })}</span> : null}
    </span>
  );
}

/** A run's inputs, each read from a document with the mark of where. */
function Params({ params, quotes }: { params: Record<string, unknown>; quotes?: Run["quotes"] }) {
  const names = Object.keys(params);
  if (names.length === 0) return null;
  return (
    <div className="soft small mt-1">
      {names.map((name, i) => (
        <span key={name}>
          {i > 0 ? " · " : ""}
          {label(name)}: <Value value={params[name]} />
          {quotes?.[name] ? <> <SourceMark quote={quotes[name]} /></> : null}
        </span>
      ))}
    </div>
  );
}

/** A run as a banner on its record, with what the person can do about it. */
export function RunBanner({ run, me, onChanged }: { run: Run; me: string; onChanged: () => void }) {
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const act = async (name: string, args: Record<string, unknown>) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool(name, args);
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const withNote = note.trim() ? { note: note.trim() } : {};

  if (run.state === "scheduled") {
    return (
      <div className="decision neutral" data-scheduled-run={run.run}>
        <IconClockPause size={18} color="var(--decide)" aria-hidden="true" />
        <div className="grow">
          <Countdown run={run} onChanged={onChanged}>
            {t("Goes ahead by itself: {name}", { name: label(run.action) })}
            <div className="soft t-s">
              <Proposer run={run} /> · <Value value={run.reason} /> · {run.you_can_stop ? t("Stop it, and nothing happens.") : t("Whoever may run it may stop it.")}
            </div>
          </Countdown>
          <Params params={run.params} quotes={run.quotes} />
        </div>
      </div>
    );
  }

  if (run.state === "unknown") {
    return (
      <div className="decision unknown">
        <IconAlertTriangle size={18} color="var(--alert)" aria-hidden="true" />
        <div className="grow">
          <div className="decision-title is-error">{t("Outcome unknown: {name}", { name: label(run.action) })}</div>
          <div className="soft small">
            {t("Check the other system, then record it.")} {t("Proposed by")} <Proposer run={run} />.
          </div>
          {run.message ? <div className="quiet t-s">{t("Response:")} <Value value={run.message} /></div> : null}
          {problem ? <div className="problem">{problem}</div> : null}
        </div>
        <div className="decision-buttons">
          <Button disabled={busy} onClick={() => act("settle", { id: run.run, outcome: "done" })}>{t("Completed")}</Button>
          <Button disabled={busy} onClick={() => act("settle", { id: run.run, outcome: "not_done" })}>{t("Not completed")}</Button>
        </div>
      </div>
    );
  }

  if (run.state === "pending" || run.state === "approved") {
    return (
      <div className="decision neutral">
        <IconSend size={18} color="var(--ink-3)" aria-hidden="true" />
        <div className="grow">
          <div className="decision-title is-plain">{t("In progress: {name}", { name: label(run.action) })}</div>
          <div className="soft small">
            {t("Proposed by")} <Proposer run={run} />.
          </div>
        </div>
      </div>
    );
  }

  const mine = run.proposed_by === me;
  const needed = run.approvals_still_needed ?? 0;
  const hasSome = run.decisions.length > 0;
  const approvalText = needed === 1
    ? (hasSome ? t("1 more approval needed.") : t("1 approval needed."))
    : (hasSome ? t("{n} more approvals needed.", { n: needed }) : t("{n} approvals needed.", { n: needed }));
  return (
    <div className="decision">
      <IconUserCheck size={18} color="var(--decide)" aria-hidden="true" />
      <div className="grow">
        <div className="decision-title">{run.you_can_decide ? t("Needs your decision: {name}", { name: label(run.action) }) : t("Waiting for approval: {name}", { name: label(run.action) })}</div>
        <div className="soft small">
          <Proposer run={run} /> · <Value value={run.reason} />
        </div>
        <Params params={run.params} quotes={run.quotes} />
        <PartsRead run={run} />
        <div className="quiet t-s mt-1">
          {approvalText}
          {hasSome ? ` ${t("Approved so far by {names}.", { names: run.decisions.map((d) => d.person).join(", ") })}` : ""}
        </div>
        {run.you_can_decide ? (
          <Field label={t("Note")} className="mt-2">
            <TextInput value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("Optional")} />
          </Field>
        ) : null}
        {problem ? <div className="problem">{problem}</div> : null}
      </div>
      <div className="decision-buttons">
        {run.you_can_decide ? (
          <>
            <Button variant="primary" disabled={busy} onClick={() => act("decide", { id: run.run, decision: "approve", ...withNote })}>{t("Approve")}</Button>
            <Button disabled={busy} onClick={() => act("decide", { id: run.run, decision: "decline", ...withNote })}>{t("Decline")}</Button>
          </>
        ) : mine ? (
          <Button disabled={busy} onClick={() => act("proposal", { id: run.run, withdraw: true })}>{t("Withdraw")}</Button>
        ) : null}
      </div>
    </div>
  );
}

/** A run as one row in a list, leading to its record. */
export function RunRow({ run }: { run: Run }) {
  const Icon = run.proposed_by_kind === "agent" ? IconRobot : IconUser;
  const colour = run.state === "unknown" ? "var(--alert)" : "var(--decide)";
  const inner = (
    <>
      <Icon className="run-row-icon" size={16} color={colour} aria-hidden="true" />
      <div className="grow">
        <div className="small">
          {label(run.action)}
          {run.title ? <> · <Value value={run.title} /></> : null}
        </div>
        <div className="quiet t-s">
          {run.proposed_by}
          {run.proposed_by_kind === "agent" ? ` (${t("agent")})` : ""}
          {run.state === "waiting" && run.approvals_still_needed ? ` · ${run.approvals_still_needed === 1 ? t("one approval to go") : t("{n} approvals to go", { n: run.approvals_still_needed })}` : ""}
        </div>
      </div>
    </>
  );
  return run.object ? (
    <Link href={recordPath(run.object)} className="row align-start">
      {inner}
    </Link>
  ) : (
    <div className="row align-start">{inner}</div>
  );
}
