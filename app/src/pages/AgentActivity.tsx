// What an agent did: each session's steps, the tools it called and what they read, and its timeline.

import { useState } from "react";
import { IconChevronDown, IconChevronRight, IconNote } from "@tabler/icons-react";
import { agents } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { ago, asOfPath, formatStamp, label, plural } from "../format";
import { t } from "../i18n";
import { RecordLink, Value } from "../components/Value";
import { Cited, Sources, type Answer } from "../components/Copilot";
import { type Session, type AgentRun, type Note, type Full, STATES, ACTION_STATES, TOOL_LABELS, type Step } from "./AgentShared";

/** The record a read gave the agent, so the person can open it as it stood then. */
function readObject(step: Step): string | undefined {
  if (!("tool" in step) || step.tool !== "read" || !step.at) return undefined;
  const object = (step.result as { object?: unknown } | undefined)?.object;
  return typeof object === "string" ? object : undefined;
}

function toolLabel(name: string): string {
  return TOOL_LABELS[name] ? t(TOOL_LABELS[name]) : label(name);
}

function formatArgValue(v: unknown): string {
  if (typeof v === "string") return v.length > 60 ? `${v.slice(0, 57)}…` : v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  if (Array.isArray(v)) return v.map(formatArgValue).join(", ");
  if (v && typeof v === "object") {
    if ("untrusted_text" in v) return formatArgValue((v as { untrusted_text: unknown }).untrusted_text);
    if ("amount" in v && "currency" in v) return `${(v as { amount: unknown }).amount} ${(v as { currency: unknown }).currency}`;
  }
  return JSON.stringify(v);
}

function formatArgs(args?: Record<string, unknown>): string {
  return Object.entries(args ?? {})
    .filter(([, v]) => v !== undefined && v !== null && v !== "")
    .map(([k, v]) => `${label(k)}: ${formatArgValue(v)}`)
    .join(" · ");
}

function Steps({ agent, session, calls }: { agent: string; session: number; calls: number }) {
  const steps = useLoad<{ steps: Step[]; answer?: Answer | null }>(() => agents.steps(agent, session), [agent, session, calls]);
  if (steps.problem) return <p className="problem steps">{steps.problem}</p>;
  if (!steps.data) return <div className="skeleton short" aria-label={t("Loading")} />;
  const answer = steps.data.answer;
  return (
    <div className="steps">
      {answer?.written_as ? (
        <div className="agent-answer">
          <Cited answer={answer} />
          <Sources facts={answer.facts} />
        </div>
      ) : null}
      <ol>
        {steps.data.steps.map((step, i) => {
          if (!("tool" in step)) {
            return <li key={i} className="soft"><Value value={step.said} /></li>;
          }
          const argsText = formatArgs(step.args);
          return (
            <li key={i}>
              <details className="step-call">
                <summary>
                  <span className="strong">{toolLabel(step.tool)}</span>
                  {argsText ? <span className="quiet" data-said>{argsText}</span> : null}
                </summary>
                {readObject(step) ? (
                  <p className="t-s">
                    <Link href={asOfPath(readObject(step)!, step.at)} data-saw={readObject(step)}>{t("Record as of {when}", { when: formatStamp(step.at!) })}</Link>
                  </p>
                ) : null}
                <pre className="step-result" data-said>{JSON.stringify(step.result, null, 2)}</pre>
              </details>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

type Moment =
  | { kind: "session"; at: string; session: Session }
  | { kind: "run"; at: string; run: AgentRun }
  | { kind: "note"; at: string; note: Note };

/** What an agent did, newest first: the cases it worked, the actions it ran or proposed, and its notes. */
export function Timeline({ agent }: { agent: Full }) {
  const [open, setOpen] = useState<number>();
  const moments: Moment[] = [
    ...agent.sessions.map((s) => ({ kind: "session" as const, at: s.started_at, session: s })),
    ...agent.runs.map((r) => ({ kind: "run" as const, at: r.created_at, run: r })),
    ...(agent.notes ?? []).map((n) => ({ kind: "note" as const, at: n.written_at, note: n })),
  ].sort((a, b) => (a.at < b.at ? 1 : -1));
  if (moments.length === 0) return <p className="quiet small">{t("No activity.")}</p>;
  return (
    <ol className="agent-timeline">
      {moments.slice(0, 60).map((m, i) => (
        <li key={i} className={`timeline-item ${m.kind}`}>
          <span className="timeline-dot" aria-hidden="true" />
          {m.kind === "session" ? (
            <div className="timeline-body">
              <button className="timeline-head" onClick={() => setOpen(open === m.session.session ? undefined : m.session.session)} aria-expanded={open === m.session.session} disabled={m.session.withheld}>
                {open === m.session.session ? <IconChevronDown size={14} aria-hidden="true" /> : <IconChevronRight size={14} aria-hidden="true" />}
                <span className="small">
                  {m.session.rule ? label(m.session.rule) : m.session.reason === "goal" ? t("Scan") : m.session.reason === "check_again" ? t("Follow-up") : t("Action")}
                  {m.session.object ? <> · <RecordLink object={m.session.object} /></> : null}
                </span>
                <span className={`badge${m.session.state === "gave_up" || m.session.state === "failed" ? " decision-badge" : ""}`}>{STATES[m.session.state] ? t(STATES[m.session.state]) : label(m.session.state)}</span>
                <span className="quiet t-s push nowrap">{plural(m.session.tool_calls, t("step"), t("steps"))} · {ago(m.at)}</span>
              </button>
              <div className="soft t-s timeline-said">
                {m.session.withheld ? t("Withheld") : m.session.said ? <Value value={m.session.said} /> : m.session.problem ?? ""}
              </div>
              {open === m.session.session ? <Steps agent={agent.id} session={m.session.session} calls={m.session.tool_calls} /> : null}
            </div>
          ) : m.kind === "run" ? (
            <div className="timeline-body">
              <div className="timeline-head static">
                <span className="small">{label(m.run.action)}{m.run.object ? <> · <RecordLink object={m.run.object} /></> : null}</span>
                <span className="badge">{ACTION_STATES[m.run.state] ? t(ACTION_STATES[m.run.state]) : label(m.run.state)}</span>
                <span className="quiet t-s push nowrap">{ago(m.at)}</span>
              </div>
              {m.run.state === "stopped" && m.run.stopped_by ? (
                <div className="soft t-s" data-stopped-by={m.run.stopped_by}>
                  {m.run.stopped_by === "sepia" ? t("It didn't go ahead when its time was up.") : t("Stopped by {name} before it went ahead.", { name: m.run.stopped_by })}
                </div>
              ) : null}
            </div>
          ) : (
            <div className="timeline-body">
              <div className="timeline-head static">
                <IconNote size={14} aria-hidden="true" />
                <span className="small">{t("Note on")} <RecordLink object={m.note.object} /></span>
                <span className="quiet t-s push nowrap">{ago(m.at)}</span>
              </div>
              <div className="soft t-s timeline-said"><Value value={m.note.text} /></div>
            </div>
          )}
        </li>
      ))}
    </ol>
  );
}
