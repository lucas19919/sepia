// An agent's Evaluations: how it does on cases people already decided, replayed in a dry run, side by side by model.
// Scores count only the cases the reader may read.

import { useState } from "react";
import { IconPlayerPlay, IconPlus } from "@tabler/icons-react";
import { ai, tool } from "../api";
import { useLoad, useTry } from "../load";
import { formatNumber, formatShare, formatStamp, label, lower, plural } from "../format";
import { k, t } from "../i18n";
import { RecordLink, Value } from "./Value";
import { Button, Dialog, EmptyState, Field, Problem, Select, TextInput, useToast } from "../ui";
import { plainText } from "../values";
import { Loading } from "./Loading";
import { RowsTable, type Col } from "./RowsTable";
import { SideSheet } from "./SideSheet";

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

function tokens(n: number | null): string {
  if (n == null) return "–";
  return n >= 1000 ? t("{n}k", { n: formatNumber(Math.round(n / 100) / 10) }) : formatNumber(n);
}

/** What a person decided, in words. */
function decidedWords(c: Case): string {
  return c.decided.outcome === "declined" ? t("declined {action}", { action: lower(label(c.decided.action)) }) : t("{action} · approved", { action: lower(label(c.decided.action)) });
}

/** What the agent proposes now, in words. */
function nowWords(c: Case): string {
  if (c.proposed.length === 0) return t("nothing");
  return c.proposed.map((p) => lower(label(p.action))).join(", ");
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
  const { busy, problem, attempt } = useTry();
  const make = () =>
    attempt(async () => {
      const made = await tool("create_eval_set", {
        agent,
        name,
        actions: action ? [action] : null,
        since_days: since ? Number(since) : null,
        outcomes,
        proposed_by: by,
      });
      onMade(t("Eval set made: {n} cases, frozen up to {level}.", { n: made.cases, level: made.up_to }));
    });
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
      <div className="stack-4">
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
        <Problem>{problem}</Problem>
      </div>
    </Dialog>
  );
}

/** What a run is asked: which cases, and which model answers them. */
function EvaluateSheet({ data, endpoints, running, onRun, onMake, onClose }: {
  data: Reply;
  endpoints: Endpoints["endpoints"];
  running: boolean;
  onRun: (set: EvalSet, endpoint: string) => void;
  onMake: () => void;
  onClose: () => void;
}) {
  const [picked, setPicked] = useState<string>();
  const [endpoint, setEndpoint] = useState(data.endpoint ?? endpoints[0]?.name ?? "");
  const set = data.sets.find((x) => String(x.set) === picked) ?? data.sets[0];
  const about = set && [plural(set.cases, t("case"), t("cases")), set.up_to ? label(set.up_to) : "", set.only_what_you_may_read ? t("those you may read") : "", `${set.made_by}, ${formatStamp(set.made_at)}`].filter(Boolean).join(" · ");
  return (
    <SideSheet
      title={t("Evaluate")}
      sub={t("Dry run, nothing written")}
      onClose={onClose}
      foot={<Button variant="primary" className="wide" icon={<IconPlayerPlay size={16} aria-hidden="true" />} onClick={() => set && onRun(set, endpoint)} disabled={running || !set || !endpoint}>{running ? t("Running…") : t("Run")}</Button>}
    >
      <div className="stack-4">
        {set ? (
          <Field label={t("Cases")} hint={about}>
            <Select value={String(set.set)} onChange={setPicked} options={data.sets.map((x) => ({ value: String(x.set), label: plainText(x.name) }))} />
          </Field>
        ) : null}
        <Button icon={<IconPlus size={16} aria-hidden="true" />} onClick={onMake}>{t("New eval set")}</Button>
        <Field label={t("Model")}>
          <Select value={endpoint} onChange={setEndpoint} options={endpoints.map((e) => ({ value: e.name, label: e.model === e.name ? e.name : `${e.name} · ${e.model}` }))} />
        </Field>
      </div>
    </SideSheet>
  );
}

/** One run's cases, those it missed first, each with what the agent does now where a person did something else. */
function RunSheet({ agent, run, onClose, onSignedOut }: { agent: string; run: Run; onClose: () => void; onSignedOut: () => void }) {
  const found = useLoad<Reply>(() => tool("agent_evals", { agent, run: run.run }), [agent, run.run], onSignedOut);
  const cases = [...(found.data?.cases ?? [])].sort((a, b) => Number(a.matched) - Number(b.matched));
  return (
    <SideSheet
      title={`${plainText(run.set_name)} · ${run.model}`}
      sub={[formatStamp(run.started_at), t("{n} of {of} match", { n: run.matched, of: run.total }), found.data?.run?.only_what_you_may_read ? t("those you may read") : ""].filter(Boolean).join(" · ")}
      onClose={onClose}
    >
      <Problem>{found.problem}</Problem>
      {found.data ? null : found.problem ? null : <Loading as="lines" card />}
      {found.data && cases.length === 0 ? <EmptyState>{t("No cases you may read.")}</EmptyState> : null}
      {cases.length ? (
        <div className="card rows">
          {cases.map((c) => (
            <div key={c.case} className="row top" data-case={c.case}>
              <span className="grow">
                <span className="row-title block"><RecordLink object={c.object} /></span>
                <span className="row-sub block">{[decidedWords(c), c.decided.by].filter(Boolean).join(" · ")}</span>
                {c.matched ? null : (
                  <>
                    <span className="row-sub block">{t("Agent now")}: {nowWords(c)}</span>
                    {c.said ? <span className="row-sub block pre-wrap"><Value value={c.said} /></span> : null}
                    {c.problem ? <span className="row-sub block"><Value value={c.problem} /></span> : null}
                    {c.unbacked ? <span className="row-sub block">{t("{n} numbers it couldn't back with a read", { n: c.unbacked })}</span> : null}
                  </>
                )}
              </span>
              <span className={c.matched ? "kind ok" : "kind decide"}>{c.matched ? t("Matched") : t("Missed")}</span>
            </div>
          ))}
        </div>
      ) : null}
    </SideSheet>
  );
}

/** Its runs, newest first. `asking` is whether a new one is being set up beside them. */
export function AgentEvals({ agent, actions, asking, onAsk, onSignedOut }: { agent: string; actions: string[]; asking: boolean; onAsk: (asking: boolean) => void; onSignedOut: () => void }) {
  const found = useLoad<Reply>(() => tool("agent_evals", { agent }), [agent], onSignedOut);
  const [open, setOpen] = useState<number>();
  const [running, setRunning] = useState<number>();
  const [making, setMaking] = useState(false);
  const { problem, attempt } = useTry();
  const toast = useToast();
  const data = found.data;
  const endpoints = useLoad<Endpoints>(() => (data?.may_run ? ai.endpoints() : Promise.resolve({ endpoints: [] })), [data?.may_run], onSignedOut);
  if (found.problem) return <Problem>{found.problem}</Problem>;
  if (!data) return <Loading as="plain" />;

  const run = async (set: EvalSet, endpoint: string) => {
    setRunning(set.cases);
    onAsk(false);
    await attempt(async () => {
      const done = await tool("run_agent_eval", { agent, set: set.set, endpoint });
      toast({ text: done.dry ? t("Run done. Nothing was written.") : t("Run done, but something it did was kept. Tell whoever runs Sepia.") });
      found.reload();
    });
    setRunning(undefined);
  };
  const shown = data.runs.find((r) => r.run === open);
  const cols: Col<Run>[] = [
    { key: "when", label: t("When"), by: (r) => r.started_at, cell: (r) => formatStamp(r.started_at) },
    { key: "model", label: t("Model"), by: (r) => r.model, cell: (r) => r.model },
    { key: "set", label: t("Cases"), cell: (r) => <Value value={r.set_name} /> },
    { key: "match", label: t("Action match"), number: true, by: (r) => r.match_rate ?? undefined, cell: (r) => <><span className="same">{r.matched}/{r.total}</span> {formatShare(r.match_rate)}</> },
    { key: "cited", label: t("Citations"), number: true, by: (r) => r.citation_rate ?? undefined, cell: (r) => formatShare(r.citation_rate) },
    { key: "violations", label: t("Violations"), number: true, by: (r) => r.violations, cell: (r) => <span className={r.violations ? "bad" : "same"}>{r.violations}</span> },
    { key: "tokens", label: t("Tokens"), number: true, by: (r) => r.tokens, cell: (r) => tokens(r.tokens) },
  ];
  return (
    <>
      <Problem>{problem}</Problem>
      {running === undefined ? null : <p className="meta block-foot" role="status">{t("Replaying {n} cases · dry run, nothing written", { n: running })}</p>}
      <RowsTable label={t("Runs")} rows={data.runs} cols={cols} rowKey={(r) => String(r.run)} rowName={(r) => formatStamp(r.started_at)} attr="data-run" open={open === undefined ? undefined : String(open)} onOpen={(r) => setOpen(r.run)} empty={t("No runs yet.")} />
      {shown ? <RunSheet key={shown.run} agent={agent} run={shown} onClose={() => setOpen(undefined)} onSignedOut={onSignedOut} /> : null}
      {asking && data.may_run && endpoints.data && !making ? (
        <EvaluateSheet data={data} endpoints={endpoints.data.endpoints} running={running !== undefined} onRun={(set, endpoint) => void run(set, endpoint)} onMake={() => setMaking(true)} onClose={() => onAsk(false)} />
      ) : null}
      {making ? (
        <NewSet
          agent={agent}
          actions={actions}
          open
          onClose={() => setMaking(false)}
          onMade={(why) => {
            setMaking(false);
            toast({ text: why });
            found.reload();
          }}
        />
      ) : null}
    </>
  );
}
