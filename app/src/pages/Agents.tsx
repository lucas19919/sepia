// Agents: accounts that work on their own, at their own clearance, within limits a person sets. The list suggests
// agents from the model itself: each rule that names actions to take is a job an agent could do. Making one is four
// steps: when it works, what it may do, how, and trying it on a few cases where nothing it would do happens. An
// agent's page says what it's on now, what it did, its record on each action, what it may do, and what it has spent.
// Only someone cleared for everything an agent is sees it at all.

import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { IconFlask, IconPlayerPause, IconPlayerPlay } from "@tabler/icons-react";
import { agents, ai, type Me } from "../api";
import { describe, useLoad } from "../load";
import { navigate, useSearch } from "../router";
import { formatStamp, label, levelName, plural } from "../format";
import { t } from "../i18n";
import { WorkPanel, WorkRow } from "../components/Work";
import { Button, Dialog, Field, PageHead, Section, Segmented, Select, TextArea, TextInput } from "../ui";
import { shortModel } from "../components/SetupSpecs";
import { AgentRecord } from "../components/AgentRecord";
import { AgentEvals } from "../components/AgentEvals";
import { type Agent, type Full, type Tried, agentEyebrow, money, triggerWords, typesOf, MayDo, PreviewResults, alonePerDayOptions, type Endpoints } from "./AgentShared";
import { Timeline } from "./AgentActivity";

/** An agent's holdout: the share of its items it leaves alone, and the measure it's judged by. The person it works for
 * changes it; anyone else who may see it reads it. */
function HoldoutSetting({ me, agent, mine, change }: { me: Me; agent: Agent; mine: boolean; change: (body: Record<string, unknown>) => Promise<boolean> }) {
  const [share, setShare] = useState<string>();
  const [measure, setMeasure] = useState<string>();
  const held = agent.holdout;
  const metrics = typesOf(agent).flatMap((ty) => (me.catalog.types.find((x) => x.name === ty)?.members ?? []).filter((m) => m.kind === "metric").map((m) => ({ value: `${ty}.${m.name}`, label: label(m.name) })));
  const words = held
    ? `${t("{pct}% left alone", { pct: Math.round(held.share * 100) })}${held.measure ? ` · ${t("judged by {measure}", { measure: label(held.measure.split(".")[1] ?? "").toLowerCase() })}` : ""}`
    : t("None");
  if (!mine) return <>{words}</>;
  const shown = share ?? (held ? String(Math.round(held.share * 100)) : "");
  const picked = measure ?? held?.measure ?? metrics[0]?.value ?? "";
  const editing = share !== undefined || measure !== undefined;
  return (
    <form
      className="inline-form"
      onSubmit={async (e: FormEvent) => {
        e.preventDefault();
        const percent = Number(shown || "0");
        const body = percent > 0 ? { holdout: { share: percent / 100, measure: picked || null } } : { holdout: null };
        if (await change(body)) {
          setShare(undefined);
          setMeasure(undefined);
        }
      }}
    >
      <TextInput aria-label={t("Share left alone")} inputMode="numeric" className="cap-input" value={shown} onChange={(e) => setShare(e.target.value.replace(/[^\d]/g, ""))} placeholder="0" />
      <span className="quiet">{t("% left alone")}</span>
      {metrics.length ? <Select size="s" aria-label={t("Judged by")} value={picked} onChange={setMeasure} options={metrics} /> : null}
      {editing ? <Button size="s" type="submit">{t("Save")}</Button> : null}
    </form>
  );
}

function Clearance({ agent }: { agent: Agent }) {
  return (
    <span className="badge" title={t("Clearance")}>
      {levelName(agent.level)}{agent.compartments.length ? ` · ${agent.compartments.join(", ")}` : ""}
    </span>
  );
}

/** The person an agent works for changes its task, its model and its daily limit. Only what changed is sent, and the
 * engine ends any room it earned if the change lets it do more alone. */
function EditAgent({ agent, open, onClose, onSaved, onSignedOut }: { agent: Agent; open: boolean; onClose: () => void; onSaved: (said?: string) => void; onSignedOut: () => void }) {
  const endpoints = useLoad<Endpoints>(() => ai.endpoints(), [], onSignedOut);
  const [task, setTask] = useState(agent.task);
  const own = agent.uses_default ? "" : agent.endpoint ?? "";
  const [endpoint, setEndpoint] = useState(own);
  const [perDay, setPerDay] = useState(agent.most_runs_per_day == null ? "" : String(agent.most_runs_per_day));
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const was = { task: agent.task, endpoint: own, perDay: agent.most_runs_per_day == null ? "" : String(agent.most_runs_per_day) };
  const choices = (endpoints.data?.endpoints ?? []).map((e) => ({ value: e.name, label: shortModel(e.model), hint: t("Up to {level}", { level: levelName(e.highest_level) }) }));
  const usual = endpoints.data?.endpoints.find((e) => e.jobs?.includes("agents"));
  if (usual) choices.unshift({ value: "", label: t("Default ({model})", { model: shortModel(usual.model) }), hint: "" });
  if (was.endpoint && !choices.some((c) => c.value === was.endpoint)) choices.unshift({ value: was.endpoint, label: was.endpoint, hint: "" });
  // An agent with no model yet is given the one shown first, unless another is picked.
  const model = endpoint || (usual ? "" : choices[0]?.value || "");
  const body: Record<string, unknown> = {};
  if (task.trim() !== was.task) body.task = task.trim();
  if (model !== was.endpoint) body.endpoint = model;
  if (perDay !== was.perDay) body.most_runs_per_day = perDay === "" ? null : Number(perDay);
  const changed = Object.keys(body).length > 0;
  const aloneOptions = alonePerDayOptions();
  const limits = aloneOptions.some((o) => o.value === was.perDay) ? aloneOptions : [...aloneOptions, { value: was.perDay, label: was.perDay }];
  const save = async (event?: FormEvent) => {
    event?.preventDefault();
    if (!changed || !task.trim()) return;
    setBusy(true);
    setProblem(undefined);
    try {
      const done = (await agents.update(agent.id, body)) as { why_room_ended?: string };
      onSaved(done.why_room_ended);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => (o ? undefined : onClose())}
      title={t("Edit {name}", { name: agent.id })}
      wide
      footer={
        <>
          <span className="grow" />
          <Button onClick={onClose}>{t("Cancel")}</Button>
          <Button variant="primary" disabled={busy || !changed || !task.trim()} onClick={() => save()}>{busy ? t("Saving…") : t("Save")}</Button>
        </>
      }
    >
      <form className="ui-form" onSubmit={save} data-edit-agent>
        <Field label={t("Instructions")}>
          <TextArea rows={6} value={task} onChange={(e) => setTask(e.target.value)} />
        </Field>
        <div className="ui-form-row">
          <Field label={t("Model")}>
            {choices.length ? <Select value={model} onChange={setEndpoint} options={choices} /> : <TextInput value={endpoints.data ? t("No models configured") : t("Loading…")} readOnly disabled />}
          </Field>
          <Field label={t("Daily autonomous cap")}>
            <Select value={perDay} onChange={setPerDay} options={limits} />
          </Field>
        </div>
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
      </form>
    </Dialog>
  );
}

export function AgentPage({ me, id, onSignedOut }: { me: Me; id: string; onSignedOut: () => void }) {
  const found = useLoad<Full>(() => agents.read(id), [id], onSignedOut);
  const [problem, setProblem] = useState<string>();
  const [trying, setTrying] = useState(false);
  const [tried, setTried] = useState<Tried[]>();
  const [item, setItem] = useState<number>();
  const [cap, setCap] = useState<string>();
  const [editing, setEditing] = useState(false);
  const [said, setSaid] = useState<string>();
  // Its Evaluations are a tab of their own, which the address keeps.
  const search = useSearch();
  const tab = search.get("tab") === "evaluations" ? "evaluations" : "overview";
  // While it's working, the page follows along.
  const working = found.data?.sessions.some((s) => s.state === "running") ?? false;
  useEffect(() => {
    if (!working) return;
    const tick = window.setInterval(found.reload, 4000);
    return () => window.clearInterval(tick);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [working]);
  if (found.problem) {
    return (
      <div className="page">
        <PageHead eyebrow={agentEyebrow()} title={t("Agent not found")} meaning={found.problem} />
      </div>
    );
  }
  const a = found.data;
  if (!a) return <div className="page"><div className="skeleton tall" aria-label={t("Loading")} /></div>;
  const mine = a.works_for === me.id;
  const change = async (body: Record<string, unknown>) => {
    setProblem(undefined);
    try {
      await agents.update(a.id, body);
      found.reload();
      return true;
    } catch (error) {
      setProblem(describe(error));
      return false;
    }
  };
  const tryIt = async () => {
    setTrying(true);
    setProblem(undefined);
    try {
      setTried((await agents.preview(a.id, { records: 5 })).preview);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setTrying(false);
    }
  };
  const currency = a.spend?.this_month?.currency;
  const tiles: [string, ReactNode][] = [
    [t("Taken this week"), a.week?.taken ?? 0],
    [t("Resolved"), a.week?.dealt_with ?? 0],
    [t("Handed off"), a.week?.passed_to_a_person ?? 0],
    [t("Actions taken"), a.week?.ran ?? 0],
    [t("Pending approval"), a.week?.waiting_for_approval ?? 0],
    [
      t("Spent this month"),
      a.spend ? (
        <>
          {money(a.spend.this_month)}
          <div className="quiet t-s">{a.spend.most_per_month ? t("of {amount}", { amount: money(a.spend.most_per_month) }) : t("No cap")}</div>
        </>
      ) : "–",
    ],
  ];

  return (
    <div className="page">
      <PageHead
        eyebrow={agentEyebrow()}
        title={a.id}
        meaning={triggerWords(a)}
        actions={
          <>
            <span className="agent-badges">
              <Clearance agent={a} />
              {!a.enabled ? <span className="badge">{t("Paused")}</span> : null}
              {a.spend?.reached ? <span className="badge decision-badge">{t("Spend cap reached")}</span> : null}
            </span>
            {mine ? (
              <>
                <Button icon={<IconFlask size={14} aria-hidden="true" />} onClick={tryIt} disabled={trying || !a.endpoint}>
                  {trying ? t("Previewing…") : t("Preview")}
                </Button>
                <Button icon={a.enabled ? <IconPlayerPause size={14} aria-hidden="true" /> : <IconPlayerPlay size={14} aria-hidden="true" />} onClick={() => change({ enabled: !a.enabled })}>
                  {a.enabled ? t("Pause") : t("Resume")}
                </Button>
              </>
            ) : null}
          </>
        }
      />
      {problem ? <p className="problem">{problem}</p> : null}
      {said ? <p className="soft" role="status">{said}</p> : null}
      <p className="soft pre-wrap agent-task" data-said>{a.task}</p>

      <div className="agent-tabs">
        <Segmented
          aria-label={t("Agent")}
          value={tab}
          onChange={(v) => navigate(`/build/agents/${encodeURIComponent(a.id)}${v === "evaluations" ? "?tab=evaluations" : ""}`)}
          options={[{ value: "overview", label: t("Overview") }, { value: "evaluations", label: t("Evaluations") }]}
        />
      </div>

      {tab === "evaluations" ? (
        <AgentEvals agent={a.id} actions={(a.may_do ?? []).map((d) => `${d.type}.${d.action}`)} onSignedOut={onSignedOut} />
      ) : (
      <>
      {tried ? (
        <Section title={t("Preview (no actions taken)")}>
          <PreviewResults tried={tried} />
        </Section>
      ) : null}

      <div className="figures plain mb-5">
        {tiles.map(([name, value]) => (
          <div key={name} className="figure">
            <div className="figure-label">{name}</div>
            <div className="figure-value">{value}</div>
          </div>
        ))}
      </div>

      <Section title={t("Track record")} className="mb-5">
        <AgentRecord agent={a.id} mine={mine} mayManage={!!me.may_manage} onSignedOut={onSignedOut} />
      </Section>

      <div className="grid-2 mb-5">
        <Section title={`${t("Work")}${a.items_total ? ` · ${a.items_total}` : ""}`}>
          {(a.items ?? []).length === 0 ? <p className="quiet small">{t("Nothing open.")}</p> : (
            <div className="work-list">
              {(a.items ?? []).slice(0, 8).map((w) => <WorkRow key={w.id} item={w} onOpen={() => setItem(w.id)} />)}
            </div>
          )}
          {a.follow_ups?.due ? (
            <p className="quiet t-s mt-2">
              {t("{followups} due", { followups: plural(a.follow_ups.due, t("follow-up"), t("follow-ups")) })}
              {a.follow_ups.next_at ? ` · ${t("next {when}", { when: formatStamp(a.follow_ups.next_at) })}` : ""}.
            </p>
          ) : null}
        </Section>
        <Section title={t("Permissions")} actions={mine ? <Button onClick={() => setEditing(true)}>{t("Edit")}</Button> : undefined}>
          <div className="card rows">
            {(a.may_do ?? []).length === 0 ? <div className="row quiet small">{t("Read and annotate only.")}</div> : null}
            <MayDo actions={(a.may_do ?? []).map((d) => ({ type: d.type, name: d.action, eyes: d.eyes, cases: d.eyes_when }))} />
          </div>
          <dl className="agent-facts t-s">
            <dt>{t("Autonomous limit")}</dt>
            <dd>
              {a.most_runs_per_day == null
                ? t("No daily limit · {n} today", { n: a.ran_alone_today ?? 0 })
                : a.most_runs_per_day === 0
                  ? t("Never (approval required)")
                  : t("Max {max}/day · {n} today", { max: a.most_runs_per_day, n: a.ran_alone_today ?? 0 })}
            </dd>
            <dt>{t("Spend cap")}</dt>
            <dd>
              {mine ? (
                <form
                  className="inline-form"
                  onSubmit={async (e: FormEvent) => {
                    e.preventDefault();
                    if (await change({ most_spend_per_month: cap === "" ? null : Number(cap) })) setCap(undefined);
                  }}
                >
                  <TextInput aria-label={t("Monthly spend cap")} inputMode="decimal" className="cap-input" value={cap ?? (a.spend?.most_per_month?.amount?.toString() ?? "")} onChange={(e) => setCap(e.target.value.replace(/[^\d.]/g, ""))} placeholder={t("No cap")} />
                  <span className="quiet">{currency ? t("{currency}/month", { currency }) : t("per month")}</span>
                  {cap !== undefined ? <Button size="s" type="submit">{t("Save")}</Button> : null}
                </form>
              ) : money(a.spend?.most_per_month)}
            </dd>
            <dt>{t("Holdout")}</dt>
            <dd><HoldoutSetting me={me} agent={a} mine={mine} change={change} /></dd>
            <dt>{t("Model")}</dt>
            <dd>
              {a.endpoint ?? t("None")}
              {a.eval ? (
                <>
                  {" "}
                  <span className={`badge${a.eval.ok ? "" : " decision-badge"}`} title={t("Checked {when}", { when: a.eval.finished_at })}>
                    {t("Eval {pct}% ({passed}/{total})", { pct: Math.round(a.eval.pass_rate * 100), passed: a.eval.passed, total: a.eval.total })}
                  </span>
                </>
              ) : null}
            </dd>
            <dt>{t("Owner")}</dt>
            <dd>{a.works_for ?? t("None")}</dd>
          </dl>
        </Section>
      </div>

      <Section title={t("Activity")}>
        <Timeline agent={a} />
      </Section>
      </>
      )}
      {item !== undefined ? <WorkPanel id={item} me={me.id} onClose={() => setItem(undefined)} onChanged={found.reload} /> : null}
      {mine && editing ? (
        <EditAgent
          agent={a}
          open
          onClose={() => setEditing(false)}
          onSaved={(why) => {
            setEditing(false);
            setSaid(why);
            found.reload();
          }}
          onSignedOut={onSignedOut}
        />
      ) : null}
    </div>
  );
}
