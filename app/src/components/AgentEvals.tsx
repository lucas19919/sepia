// An agent's Evaluations: how it does on cases people already decided, replayed in a dry run, before
// it's switched on or its model is changed. The latest run's action match, citations, guard and spend; its runs side by
// side by model; each case beside what a person decided; and its eval sets, with Create from Decided. Run replays the
// agent on a set with a model, and nothing is written or put in the outbox. The engine's `agent_evals` counts only the
// cases the reader may read, so a reader cleared for less sees the scores over those, and nothing else is counted.

import { useState } from "react";
import { IconPlayerPlay, IconPlus } from "@tabler/icons-react";
import { ai, tool } from "../api";
import { describe, useLoad } from "../load";
import { formatNumber, formatStamp, label } from "../format";
import { k, t } from "../i18n";
import { RecordLink, Value } from "./Value";
import { Button, Dialog, Field, Section, Segmented, Select, TextInput } from "../ui";

type Rate = number | null;
type Run = {
  run: number;
  set: number;
  set_name?: unknown;
  endpoint: string;
  model: string;
  started_at: string;
  total: number;
  matched: number;
  match_rate: Rate;
  citation_rate: Rate;
  cited: number;
  unbacked: number;
  violations: number;
  tokens: number;
  tokens_per_case: number | null;
  millis_per_case: number | null;
  up_to?: string;
  only_what_you_may_read?: boolean;
};
type Proposed = { action: string; object: unknown };
type Case = {
  case: number;
  object: string;
  rule?: string | null;
  decided: { action: string; outcome: string; by?: string | null; at?: string | null; note?: unknown };
  proposed: Proposed[];
  matched: boolean;
  cited: number;
  unbacked: number;
  violations: number;
  said?: unknown;
  problem?: unknown;
};
type EvalSet = { set: number; name: unknown; cases: number; up_to?: string; only_what_you_may_read: boolean; made_by: string; made_at: string };
type Reply = { endpoint?: string | null; may_run: boolean; most_cases: number; latest: Run | null; runs: Run[]; models: Run[]; run: Run | null; cases: Case[]; sets: EvalSet[] };
type Endpoints = { endpoints: { name: string; model: string }[] };

function percent(share: Rate): string {
  return share == null ? "–" : `${Math.round(share * 100)}%`;
}

function plainText(v: unknown): string {
  if (typeof v === "string") return v;
  if (v && typeof v === "object" && "untrusted_text" in v) return String((v as { untrusted_text: unknown }).untrusted_text ?? "");
  return "";
}

function tokens(n: number | null): string {
  if (n == null) return "–";
  return n >= 1000 ? t("{n}k", { n: formatNumber(Math.round(n / 100) / 10) }) : formatNumber(n);
}

/** What a person decided, in words. */
function decidedWords(c: Case): string {
  return c.decided.outcome === "declined" ? t("declined {action}", { action: label(c.decided.action).toLowerCase() }) : t("{action} · approved", { action: label(c.decided.action).toLowerCase() });
}

/** What the agent proposes now, in words. */
function nowWords(c: Case): string {
  if (c.proposed.length === 0) return t("nothing");
  return c.proposed.map((p) => label(p.action).toLowerCase()).join(", ");
}

const SINCE = [
  { value: "", label: k("Any time") },
  { value: "30", label: k("Last 30 days") },
  { value: "90", label: k("Last 90 days") },
];

function NewSet({ agent, actions, open, onClose, onMade }: { agent: string; actions: string[]; open: boolean; onClose: () => void; onMade: (said: string) => void }) {
  const [name, setName] = useState("");
  const [action, setAction] = useState("");
  const [since, setSince] = useState("");
  const [outcomes, setOutcomes] = useState("both");
  const [by, setBy] = useState("anyone");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const make = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      const made = await tool("create_eval_set", {
        agent,
        name,
        actions: action ? [action] : null,
        since_days: since ? Number(since) : null,
        outcomes,
        proposed_by: by,
      });
      onMade(t("Eval set made: {n} cases, frozen up to {level}.", { n: made.cases, level: made.up_to }));
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => (o ? null : onClose())}
      title={t("New eval set")}
      footer={
        <>
          <Button onClick={onClose}>{t("Cancel")}</Button>
          <Button variant="primary" onClick={make} disabled={busy || !name.trim()}>{busy ? t("Creating…") : t("Create")}</Button>
        </>
      }
    >
      <div className="eval-form">
        <Field label={t("Name")}>
          <TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Reminders, November")} />
        </Field>
        <Field label={t("Actions")}>
          <Select value={action} onChange={setAction} options={[{ value: "", label: t("Every action") }, ...actions.map((a) => ({ value: a, label: label(a.split(".")[1] ?? a) }))]} />
        </Field>
        <Field label={t("Decided")}>
          <Select value={since} onChange={setSince} options={SINCE.map((s) => ({ ...s, label: t(s.label) }))} />
        </Field>
        <Field label={t("Outcomes")}>
          <Select value={outcomes} onChange={setOutcomes} options={[{ value: "both", label: t("Approved and declined") }, { value: "approved", label: t("Approved only") }]} />
        </Field>
        <Field label={t("Proposed by")}>
          <Select value={by} onChange={setBy} options={[{ value: "anyone", label: t("Anyone") }, { value: "agent", label: t("This agent") }]} />
        </Field>
        {problem ? <p className="problem">{problem}</p> : null}
      </div>
    </Dialog>
  );
}

export function AgentEvals({ agent, actions, onSignedOut }: { agent: string; actions: string[]; onSignedOut: () => void }) {
  const [picked, setPicked] = useState<number>();
  const found = useLoad<Reply>(() => tool("agent_evals", picked ? { agent, run: picked } : { agent }), [agent, picked], onSignedOut);
  const [filter, setFilter] = useState<"all" | "missed">("all");
  const [open, setOpen] = useState<number>();
  const [set, setSet] = useState<string>();
  const [endpoint, setEndpoint] = useState<string>();
  const [running, setRunning] = useState<number>();
  const [making, setMaking] = useState(false);
  const [said, setSaid] = useState<string>();
  const [problem, setProblem] = useState<string>();
  const data = found.data;
  const endpoints = useLoad<Endpoints>(() => (data?.may_run ? ai.endpoints() : Promise.resolve({ endpoints: [] })), [data?.may_run], onSignedOut);
  if (found.problem) return <p className="problem">{found.problem}</p>;
  if (!data) return <div className="skeleton tall" aria-label={t("Loading")} />;

  const chosenSet = set ?? (data.sets[0] ? String(data.sets[0].set) : "");
  const chosenEndpoint = endpoint ?? data.endpoint ?? endpoints.data?.endpoints[0]?.name ?? "";
  const run = async () => {
    const s = data.sets.find((x) => String(x.set) === chosenSet);
    setRunning(s?.cases ?? 0);
    setProblem(undefined);
    setSaid(undefined);
    try {
      const done = await tool("run_agent_eval", { agent, set: Number(chosenSet), endpoint: chosenEndpoint || undefined });
      setSaid(done.dry ? t("Run done. Nothing was written.") : t("Run done, but something it did was kept. Tell whoever runs Sepia."));
      setPicked(undefined);
      found.reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setRunning(undefined);
    }
  };

  const shown = data.run;
  const cases = data.cases.filter((c) => filter === "all" || !c.matched);
  const detail = data.cases.find((c) => c.case === open && !c.matched);
  const fewer = shown?.only_what_you_may_read;

  return (
    <div className="agent-evals">
      {problem ? <p className="problem">{problem}</p> : null}
      {said ? <p className="soft" role="status">{said}</p> : null}

      <div className="figures plain mb-5" aria-label={t("Latest run")}>
        <div className="figure"><div className="figure-label">{t("Action match")}</div><div className="figure-value" data-figure="match">{percent(shown?.match_rate ?? null)}</div></div>
        <div className="figure"><div className="figure-label">{t("Citations")}</div><div className="figure-value" data-figure="citations">{percent(shown?.citation_rate ?? null)}</div></div>
        <div className="figure"><div className="figure-label">{t("Guard and spend")}</div><div className="figure-value">{shown ? shown.violations : "–"} <span className="t-s quiet">{t("violations")}</span></div></div>
        <div className="figure"><div className="figure-label">{t("Per case")}</div><div className="figure-value">{shown?.millis_per_case != null ? formatNumber(Math.round(shown.millis_per_case / 100) / 10) : "–"} <span className="t-s quiet">{t("s · {tokens} tokens", { tokens: tokens(shown?.tokens_per_case ?? null) })}</span></div></div>
      </div>

      <Section
        title={t("Runs")}
        className="mb-5"
        actions={data.may_run && data.sets.length ? (
          <div className="eval-run">
            {running !== undefined ? <span className="t-s soft" role="status">{t("Replaying {n} cases · dry run, nothing written", { n: running })}</span> : null}
            <Select aria-label={t("Eval set")} size="s" value={chosenSet} onChange={setSet} options={data.sets.map((s) => ({ value: String(s.set), label: `${plainText(s.name)} · ${s.cases}` }))} />
            <Select aria-label={t("Model")} size="s" value={chosenEndpoint} onChange={setEndpoint} options={(endpoints.data?.endpoints ?? []).map((e) => ({ value: e.name, label: e.model === e.name ? e.name : `${e.name} · ${e.model}` }))} />
            <Button variant="primary" icon={<IconPlayerPlay size={14} aria-hidden="true" />} onClick={run} disabled={running !== undefined || !chosenSet || !chosenEndpoint}>{running !== undefined ? t("Running…") : t("Run")}</Button>
          </div>
        ) : undefined}
      >
        {data.runs.length === 0 ? (
          <p className="quiet small">{data.sets.length ? t("No runs yet.") : t("No runs yet. Make an eval set from Decided first.")}</p>
        ) : (
          <div className="table-wrap">
            <table className="table data" aria-label={t("Runs")}>
              <thead>
                <tr><th>{t("When")}</th><th>{t("Set")}</th><th>{t("Model")}</th><th className="number">{t("Action match")}</th><th className="number">{t("Citations")}</th><th className="number">{t("Violations")}</th><th className="number">{t("Tokens")}</th></tr>
              </thead>
              <tbody>
                {data.runs.map((r) => (
                  <tr key={r.run} className={`clickable${shown?.run === r.run ? " picked" : ""}`} onClick={() => { setPicked(r.run); setOpen(undefined); }} data-run={r.run}>
                    <td>{formatStamp(r.started_at)}</td>
                    <td><Value value={r.set_name} /></td>
                    <td>{r.model}</td>
                    <td className="number">{percent(r.match_rate)} <span className="quiet">{r.matched}/{r.total}</span></td>
                    <td className="number">{percent(r.citation_rate)}</td>
                    <td className="number">{r.violations}</td>
                    <td className="number">{tokens(r.tokens)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Section>

      {shown ? (
        <Section
          title={`${t("Cases")} · ${formatStamp(shown.started_at)} · ${shown.model}${fewer ? ` · ${t("those you may read")}` : ""}`}
          className="mb-5"
          actions={<Segmented size="s" aria-label={t("Which cases")} value={filter} onChange={setFilter} options={[{ value: "all", label: t("All") }, { value: "missed", label: t("Missed") }]} />}
        >
          {cases.length === 0 ? <p className="quiet small">{filter === "missed" ? t("Nothing missed.") : t("No cases you may read.")}</p> : (
            <div className="table-wrap">
              <table className="table data" aria-label={t("Cases")}>
                <thead>
                  <tr><th>{t("Case")}</th><th>{t("Decided")}</th><th>{t("Agent now")}</th><th className="number">{t("Citations")}</th><th /></tr>
                </thead>
                <tbody>
                  {cases.map((c) => (
                    <tr key={c.case} className={`clickable${open === c.case ? " picked" : ""}`} onClick={() => setOpen(open === c.case ? undefined : c.case)} data-case={c.object}>
                      <td><RecordLink object={c.object} /></td>
                      <td>{decidedWords(c)}</td>
                      <td className={c.matched ? "" : "attention"}>{nowWords(c)}</td>
                      <td className="number">{c.cited}/{c.cited + c.unbacked}</td>
                      <td>{c.matched ? <span className="eval-ok">✓</span> : <span className="eval-missed">{t("Missed")}</span>}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {detail ? (
            <div className="eval-diff" aria-label={t("What differs")}>
              <div className="eval-side">
                <div className="t-s quiet">{t("Decided by a person")}</div>
                <div className="small strong">{decidedWords(detail)}</div>
                {detail.decided.by ? <div className="t-s soft">{detail.decided.by}{detail.decided.at ? ` · ${formatStamp(detail.decided.at)}` : ""}</div> : null}
                {detail.decided.note ? <div className="t-s"><Value value={detail.decided.note} /></div> : null}
              </div>
              <div className="eval-side">
                <div className="t-s quiet">{t("Proposed now")}</div>
                <div className="small strong eval-missed">{nowWords(detail)}</div>
                {detail.said ? <div className="t-s pre-wrap"><Value value={detail.said} /></div> : null}
                {detail.problem ? <div className="t-s problem"><Value value={detail.problem} /></div> : null}
                {detail.unbacked ? <div className="t-s soft">{t("{n} numbers it couldn't back with a read", { n: detail.unbacked })}</div> : null}
              </div>
            </div>
          ) : null}
        </Section>
      ) : null}

      <Section title={t("Eval sets")} actions={data.may_run ? <Button icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => setMaking(true)}>{t("Create from Decided")}</Button> : undefined}>
        {data.sets.length === 0 ? <p className="quiet small">{t("No eval sets yet.")}</p> : (
          <div className="table-wrap">
            <table className="table data" aria-label={t("Eval sets")}>
              <thead>
                <tr><th>{t("Set")}</th><th className="number">{t("Cases")}</th><th>{t("Up to")}</th><th>{t("Made")}</th></tr>
              </thead>
              <tbody>
                {data.sets.map((s) => (
                  <tr key={s.set} data-set={s.set}>
                    <td><Value value={s.name} /></td>
                    <td className="number">{s.cases}{s.only_what_you_may_read ? <span className="quiet"> · {t("those you may read")}</span> : null}</td>
                    <td>{s.up_to ? label(s.up_to) : "–"}</td>
                    <td>{s.made_by} · {formatStamp(s.made_at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Section>
      {making ? (
        <NewSet
          agent={agent}
          actions={actions}
          open
          onClose={() => setMaking(false)}
          onMade={(why) => {
            setMaking(false);
            setSaid(why);
            found.reload();
          }}
        />
      ) : null}
    </div>
  );
}
