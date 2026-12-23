// What the agents made from a thread: proposals waiting for Approve, and drafted replies with the window to stop them.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconCheck, IconSend } from "@tabler/icons-react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { label, typeLabel } from "../format";
import { t } from "../i18n";
import { Button } from "../ui";
import { outcomeText } from "../components/Actions";
import { Value, Withheld } from "../components/Value";
import { clock, type Run } from "../components/Runs";
import { isWithheld, plain } from "../threads";
import { type Fact, runId, initials } from "./ThreadShared";

/** What the agents proposed from the thread, each waiting for a person's Approve. */
export function Proposals({ runs, onChanged }: { runs: Run[]; onChanged: () => void }) {
  const [outcomes, setOutcomes] = useState<Record<number, string>>({});
  const [problem, setProblem] = useState<string>();
  const decide = async (r: Run, decision: "approve" | "decline") => {
    setProblem(undefined);
    try {
      const after = (await tool("decide", { id: runId(r), decision })) as Run;
      setOutcomes((o) => ({ ...o, [runId(r)]: decision === "decline" ? t("Dismissed.") : outcomeText(after?.state ?? "done") }));
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <section className="card tp-card stack-3" aria-label={t("From this email")}>
      <div className="tp-card-head">
        <h3 className="h3 mt-0 mb-0">{t("From this email")}</h3>
      </div>
      {runs.map((r) => (
        <div key={runId(r)} className="tp-prop" data-run={runId(r)}>
          {outcomes[runId(r)] ? (
            <span className="grow small">
              <IconCheck size={16} aria-hidden="true" className="tp-ok" /> {label(r.action)}: {outcomes[runId(r)]}
            </span>
          ) : (
            <>
              <span className="grow small min-w-0">
                <b>{label(r.action)}</b>
                {r.title ? <> · <Value value={r.title} /></> : null}
                {plain(r.reason) ? <span className="meta block">{plain(r.reason)}</span> : null}
              </span>
              {r.you_can_decide !== false ? (
                <>
                  <Button variant="ghost" onClick={() => void decide(r, "decline")}>{t("Dismiss")}</Button>
                  <Button variant="primary" onClick={() => void decide(r, "approve")}>{t("Approve")}</Button>
                </>
              ) : (
                <span className="meta">{t("Someone else decides this.")}</span>
              )}
            </>
          )}
        </div>
      ))}
      {problem ? <p className="problem">{problem}</p> : null}
    </section>
  );
}

/** The facts a run cites, and whether one is above the reader. */
function factsOf(run: Run): { facts: Fact[]; hidden: boolean } {
  const evidence = run.evidence;
  if (isWithheld(evidence)) return { facts: [], hidden: true };
  const facts = (evidence && !Array.isArray(evidence) && "facts" in evidence ? (evidence.facts ?? []) : []) as Fact[];
  return { facts, hidden: facts.some((f) => f.withheld) };
}

/** The text with each number Sepia read marked where it stands, and its number among the sources. */
function CitedText({ text, facts }: { text: string; facts: Fact[] }) {
  const taken: { at: number; end: number; fact: Fact }[] = [];
  for (const fact of facts) {
    if (fact.withheld || !fact.shown) continue;
    const at = text.indexOf(fact.shown);
    if (at >= 0 && !taken.some((x) => at < x.end && at + fact.shown!.length > x.at)) taken.push({ at, end: at + fact.shown.length, fact });
  }
  taken.sort((a, b) => a.at - b.at);
  const pieces: ReactNode[] = [];
  let cursor = 0;
  for (const x of taken) {
    if (x.at > cursor) pieces.push(text.slice(cursor, x.at));
    pieces.push(
      <span key={x.at} className="cite" data-fact={x.fact.id}>
        {text.slice(x.at, x.end)}
        <sup>{x.fact.id}</sup>
      </span>,
    );
    cursor = x.end;
  }
  pieces.push(text.slice(cursor));
  return <div className="tp-draft-body">{pieces}</div>;
}

/** An agent's drafted message, waiting for a person's Send. One that cites what the reader can't read can't be sent
 * by them. */
export function Draft({ run, mine, to, onEdit, onSent, onGone }: { run: Run; mine: boolean; to: string; onEdit: (text: string) => void; onSent: () => void; onGone: () => void }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const { facts, hidden } = factsOf(run);
  const textWithheld = isWithheld(run.params?.text);
  const text = textWithheld ? "" : plain(run.params?.text);
  const blocked = hidden || textWithheld;
  const decide = async (decision: "approve" | "decline") => {
    setBusy(true);
    setProblem(undefined);
    try {
      if (decision === "approve") {
        await tool("decide", { id: runId(run), decision });
        onSent();
        return;
      }
      // An agent's draft is declined; one the reader proposed themselves is taken back, since they can't decide it.
      if (mine) await tool("proposal", { id: runId(run), withdraw: true });
      else await tool("decide", { id: runId(run), decision });
      onGone();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="card tp-card stack-3" aria-label={t("Drafted reply")} data-draft={runId(run)}>
      <div className="tp-card-head">
        <span className="avatar agent">{initials(label(run.proposed_by ?? ""))}</span>
        <b>{label(run.proposed_by ?? "")}</b>
        <span className="grow" />
        <span className="meta">{t("Draft to {to}", { to })}</span>
      </div>
      {textWithheld ? <Withheld /> : <CitedText text={text} facts={facts} />}
      {facts.length ? (
        <ol className="sources mt-0 mb-0">
          {facts.map((f) => (
            <li key={f.id}>
              <span className="source-id">{f.id}</span>
              {f.withheld ? (
                <Withheld />
              ) : (
                <span>
                  {f.about ? <>{typeLabel(f.about.object.slice(0, f.about.object.indexOf("/")))} <Value value={f.about.title} /></> : f.tool ? label(f.tool) : t("Read")}
                  {f.field ? ` · ${label(f.field)}` : ""}
                </span>
              )}
            </li>
          ))}
        </ol>
      ) : null}
      <div className="tp-foot">
        {blocked ? <span className="meta grow" data-blocked>{t("Cites a read above your clearance.")}</span> : <span className="grow" />}
        <Button variant="ghost" disabled={busy} onClick={() => void decide("decline")}>{t("Discard")}</Button>
        {mine ? null : (
          <>
            <Button disabled={busy || textWithheld} onClick={() => onEdit(text)}>{t("Edit")}</Button>
            <Button variant="primary" icon={<IconSend size={16} aria-hidden="true" />} disabled={busy || blocked || run.you_can_decide === false} onClick={() => void decide("approve")} data-send>
              {t("Send")}
            </Button>
          </>
        )}
      </div>
      {mine ? <p className="meta">{t("Waits for a second person.")}</p> : run.you_can_decide === false && !blocked ? <p className="meta">{t("Someone else sends this.")}</p> : null}
      {problem ? <p className="problem">{problem}</p> : null}
    </section>
  );
}

/** A run as it goes: waiting for a person, counting down its window with Stop, then sent or stopped. It reads the run
 * again when its time is up, and while it's being sent. */
export function RunWindow({ id, going, gone, waiting, onSettled }: { id: number; going: ReactNode; gone: ReactNode; waiting?: ReactNode; onSettled?: (state: string) => void }) {
  const [round, setRound] = useState(0);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const read = useLoad<Run>(() => tool("proposal", { id }) as Promise<Run>, [id, round], undefined, { live: { kinds: ["runs"] }, fresh: true });
  const run = read.data;
  const state = run?.state ?? "";
  const settled = ["done", "stopped", "withdrawn", "declined", "rejected", "unknown", "not_done"].includes(state);
  // In its window: Sepia says `scheduled`, or `pending` with the time it goes.
  const inWindow = state === "scheduled" || (state === "pending" && Boolean(run?.goes_at) && (run?.seconds_left ?? 0) > 0);
  useEffect(() => {
    if (!run || settled || state === "waiting" || inWindow) return;
    const timer = window.setTimeout(() => setRound((n) => n + 1), 5000);
    return () => window.clearTimeout(timer);
  }, [run, state, settled]);
  const told = useRef(false);
  useEffect(() => {
    if (settled && !told.current) {
      told.current = true;
      const timer = window.setTimeout(() => onSettled?.(state), 4000);
      return () => window.clearTimeout(timer);
    }
  }, [settled, state]);
  const stop = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("stop_run", { id });
      setRound((n) => n + 1);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  if (!run) return read.problem ? <p className="problem">{read.problem}</p> : null;
  let body: ReactNode;
  if (inWindow) body = <WindowClock key={`${id}:${round}`} run={run} going={going} busy={busy} onStop={() => void stop()} onUp={() => setRound((n) => n + 1)} />;
  else if (state === "waiting") body = <div className="grow small">{waiting ?? t("Waiting for approval.")}</div>;
  else if (state === "pending") body = <div className="grow small">{t("Sending…")}</div>;
  else if (state === "done") body = <div className="grow small">{gone}</div>;
  else if (state === "stopped" || state === "withdrawn") body = <div className="grow small">{t("Stopped. Nothing sent.")}</div>;
  else if (state === "declined") body = <div className="grow small">{t("Discarded.")}</div>;
  else body = <div className="grow small">{label(state)}{plain(run.message) ? `: ${plain(run.message)}` : ""}</div>;
  return (
    <div className={`tp-wait${inWindow ? "" : " info"}`} data-run={id} data-state={state}>
      {body}
      {problem ? <p className="problem">{problem}</p> : null}
    </div>
  );
}

/** A window's countdown, from how long the run had left when it was read. */
function WindowClock({ run, going, busy, onStop, onUp }: { run: Run; going: ReactNode; busy: boolean; onStop: () => void; onUp: () => void }) {
  const [readAt] = useState(() => Date.now());
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const total = Math.max(1, run.seconds_left ?? 1);
  const left = Math.max(0, total - Math.floor((now - readAt) / 1000));
  useEffect(() => {
    if (left > 0) return;
    const timer = window.setTimeout(onUp, 6000);
    return () => window.clearTimeout(timer);
  }, [left === 0]);
  return (
    <>
      <span className="tp-clock" aria-label={t("Time left")}>{clock(left)}</span>
      <div className="grow small min-w-0">
        {left > 0 ? going : t("Sending…")}
        <div className="countdown-bar" aria-hidden="true">
          <span style={{ width: `${Math.min(100, (left / total) * 100)}%` }} />
        </div>
      </div>
      {run.you_can_stop !== false && left > 0 ? <Button disabled={busy} onClick={onStop} data-stop>{t("Stop")}</Button> : null}
    </>
  );
}
