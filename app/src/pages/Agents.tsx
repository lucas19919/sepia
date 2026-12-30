// Agents: accounts that work on their own, at their own clearance, within limits a person sets. Only someone cleared for
// everything an agent is sees it at all.

import { useState, type FormEvent, type ReactNode } from "react";
import { IconFlask, IconListCheck, IconPlayerPause, IconPlayerPlay, IconRobot } from "@tabler/icons-react";
import { agents, ai, type Me } from "../api";
import { describe, useEvery, useLoad, useTry } from "../load";
import { replace, useSearch } from "../router";
import { formatStamp, label, levelName, lower, plural, shortModel } from "../format";
import { t } from "../i18n";
import { WorkPanel, WorkRow } from "../components/Work";
import { Blank, Block, FactLine, RecordFrame, TabCard } from "../components/RecordParts";
import { SideSheet } from "../components/SideSheet";
import { Badge, Button, Field, PageHead, Problem, Select, TextArea, TextInput } from "../ui";
import { AgentRecord } from "../components/AgentRecord";
import { AgentEvals } from "../components/AgentEvals";
import { type Agent, type Full, type Tried, money, triggerWords, typesOf, maySay, PreviewResults, alonePerDayOptions, type Endpoints } from "./AgentShared";
import { Timeline } from "./AgentActivity";
import { LoadingPage } from "../components/Loading";

/** An agent's holdout in words: the share of its items it leaves alone, and the measure it's judged by. */
function holdoutWords(agent: Agent): string {
  const held = agent.holdout;
  if (!held) return t("None");
  return `${t("{pct}% left alone", { pct: Math.round(held.share * 100) })}${held.measure ? ` · ${t("judged by {measure}", { measure: lower(label(held.measure.split(".")[1] ?? "")) })}` : ""}`;
}

function Clearance({ agent }: { agent: Agent }) {
  return (
    <Badge title={t("Clearance")}>
      {levelName(agent.level)}{agent.compartments.length ? ` · ${agent.compartments.join(", ")}` : ""}
    </Badge>
  );
}

/** The person an agent works for changes its task, its model and its limits, in its sheet. Only what changed is sent, and the
 * engine ends any room it earned if the change lets it do more alone. */
function EditAgent({ me, agent, onClose, onSaved, onSignedOut }: { me: Me; agent: Agent; onClose: () => void; onSaved: (said?: string) => void; onSignedOut: () => void }) {
  const endpoints = useLoad<Endpoints>(() => ai.endpoints(), [], onSignedOut);
  const [task, setTask] = useState(agent.task);
  const own = agent.uses_default ? "" : agent.endpoint ?? "";
  const [endpoint, setEndpoint] = useState(own);
  const [perDay, setPerDay] = useState(agent.most_runs_per_day == null ? "" : String(agent.most_runs_per_day));
  const savedCap = agent.spend?.most_per_month?.amount?.toString() ?? "";
  const [cap, setCap] = useState(savedCap);
  const savedShare = agent.holdout ? String(Math.round(agent.holdout.share * 100)) : "";
  const [share, setShare] = useState(savedShare);
  const metrics = typesOf(agent).flatMap((ty) => (me.catalog.types.find((x) => x.name === ty)?.members ?? []).filter((m) => m.kind === "metric").map((m) => ({ value: `${ty}.${m.name}`, label: label(m.name) })));
  const savedMeasure = agent.holdout?.measure ?? "";
  const [measure, setMeasure] = useState(savedMeasure || (metrics[0]?.value ?? ""));
  const { busy, problem, attempt } = useTry();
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
  if (cap !== savedCap) body.most_spend_per_month = cap === "" ? null : Number(cap);
  const percent = Number(share || "0");
  if (share !== savedShare || (percent > 0 && measure !== savedMeasure)) body.holdout = percent > 0 ? { share: percent / 100, measure: measure || null } : null;
  const changed = Object.keys(body).length > 0;
  const aloneOptions = alonePerDayOptions();
  const limits = aloneOptions.some((o) => o.value === was.perDay) ? aloneOptions : [...aloneOptions, { value: was.perDay, label: was.perDay }];
  const save = async (event?: FormEvent) => {
    event?.preventDefault();
    if (!changed || !task.trim()) return;
    await attempt(async () => {
      const done = (await agents.update(agent.id, body)) as { why_room_ended?: string };
      onSaved(done.why_room_ended);
    });
  };
  return (
    <SideSheet mark={<span className="glyph agent"><IconRobot size={18} aria-hidden="true" /></span>} title={agent.id} label={t("Edit {name}", { name: agent.id })} onClose={onClose}>
      <form className="sheet-form" onSubmit={save} data-edit-agent>
        <Field label={t("What it does")}>
          <TextArea rows={8} value={task} onChange={(e) => setTask(e.target.value)} />
        </Field>
        <Field label={t("Model")}>
          {choices.length ? <Select value={model} onChange={setEndpoint} options={choices} /> : <TextInput value={endpoints.data ? t("No models configured") : t("Loading…")} readOnly disabled />}
        </Field>
        <Field label={t("Daily autonomous cap")}>
          <Select value={perDay} onChange={setPerDay} options={limits} />
        </Field>
        <Field label={t("Monthly spend cap")}>
          <TextInput inputMode="decimal" placeholder={t("No cap")} value={cap} onChange={(e) => setCap(e.target.value.replace(/[^\d.]/g, ""))} />
        </Field>
        <Field label={t("Share left alone (%)")} hint={t("To compare with what it does.")}>
          <TextInput inputMode="numeric" placeholder="0" value={share} onChange={(e) => setShare(e.target.value.replace(/\D/g, ""))} />
        </Field>
        {percent > 0 && metrics.length ? <Field label={t("Judged by")}><Select value={measure} onChange={setMeasure} options={metrics} /></Field> : null}
        <Problem>{problem}</Problem>
        <div className="sheet-foot"><Button type="submit" className="wide" variant="primary" disabled={busy || !changed || !task.trim()}>{busy ? t("Saving…") : t("Save")}</Button></div>
      </form>
    </SideSheet>
  );
}

export function AgentPage({ me, id, onSignedOut }: { me: Me; id: string; onSignedOut: () => void }) {
  const found = useLoad<Full>(() => agents.read(id), [id], onSignedOut);
  const [problem, setProblem] = useState<string>();
  const [trying, setTrying] = useState(false);
  const [tried, setTried] = useState<Tried[]>();
  const [item, setItem] = useState<number>();
  const [editing, setEditing] = useState(false);
  const [asking, setAsking] = useState(false);
  const [said, setSaid] = useState<string>();
  // Which tab is open is kept in the address.
  const search = useSearch();
  const asked = search.get("tab");
  const tab = asked === "evaluations" || asked === "activity" || asked === "record" ? asked : "work";
  // While it's working, the page follows along.
  const working = found.data?.sessions.some((s) => s.state === "running") ?? false;
  useEvery(4000, working, found.refresh);
  if (found.problem) {
    return (
      <div className="page">
        <PageHead title={t("Agent not found")} meaning={found.problem} />
      </div>
    );
  }
  const a = found.data;
  if (!a) return <LoadingPage path={window.location.pathname} />;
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
  const figures: [string, ReactNode, string?][] = [
    [t("Taken this week"), a.week?.taken ?? 0],
    [t("Resolved"), a.week?.dealt_with ?? 0],
    [t("Handed off"), a.week?.passed_to_a_person ?? 0],
    [t("Pending approval"), a.week?.waiting_for_approval ?? 0],
    [t("Spent this month"), a.spend ? money(a.spend.this_month) : "–", a.spend?.most_per_month ? t("of {amount}", { amount: money(a.spend.most_per_month) }) : undefined],
  ];
  const work = a.items ?? [];
  const onPick = (v: string) => replace(`/build/agents/${encodeURIComponent(a.id)}${v === "work" ? "" : `?tab=${v}`}`);
  const does = a.may_do ?? [];

  return (
    <RecordFrame
      data-loaded
      title={a.id}
      tags={
        <>
          <Clearance agent={a} />
          {a.enabled ? null : <Badge>{t("Paused")}</Badge>}
          {a.spend?.reached ? <Badge tone="decide">{t("Spend cap reached")}</Badge> : null}
        </>
      }
      sub={[t("Agent"), triggerWords(a)].join(" · ")}
      moves={mine ? (
        <>
          <Button icon={<IconFlask size={16} aria-hidden="true" />} onClick={tryIt} disabled={trying || !a.endpoint}>
            {trying ? t("Previewing…") : t("Preview")}
          </Button>
          <Button icon={<IconListCheck size={16} aria-hidden="true" />} onClick={() => { onPick("evaluations"); setAsking(true); }}>{t("Evaluate")}</Button>
          <Button icon={a.enabled ? <IconPlayerPause size={16} aria-hidden="true" /> : <IconPlayerPlay size={16} aria-hidden="true" />} onClick={() => change({ enabled: !a.enabled })}>
            {a.enabled ? t("Pause") : t("Resume")}
          </Button>
        </>
      ) : null}
      above={
        <>
          <Problem>{problem}</Problem>
          {said ? <p className="soft" role="status">{said}</p> : null}
          <section className="card record-figures" aria-label={t("At a glance")}>
            {figures.map(([name, value, of]) => (
              <div key={name} className="record-figure">
                <span className="figure-label">{name}</span>
                <span className="figure-value">{value}{of ? <span className="meta"> {of}</span> : null}</span>
              </div>
            ))}
          </section>
          {tried ? <Block title={t("Preview (no actions taken)")}><PreviewResults tried={tried} /></Block> : null}
        </>
      }
      main={
        <TabCard
          label={t("Agent")}
          at={tab}
          onPick={onPick}
          tabs={[
            { id: "work", name: t("Work"), count: a.items_total ?? 0 },
            { id: "record", name: t("Track record") },
            { id: "activity", name: t("Activity") },
            { id: "evaluations", name: t("Evaluations") },
          ]}
        >
          <div className="tab-panel" key={tab}>
            {tab === "work" ? (
              <>
                {work.length ? <div className="rows">{work.slice(0, 8).map((w) => <WorkRow key={w.id} item={w} onOpen={() => setItem(w.id)} />)}</div> : <Blank>{t("Nothing open.")}</Blank>}
                {a.follow_ups?.due ? (
                  <Blank>
                    {t("{followups} due", { followups: plural(a.follow_ups.due, t("follow-up"), t("follow-ups")) })}
                    {a.follow_ups.next_at ? ` · ${t("next {when}", { when: formatStamp(a.follow_ups.next_at) })}` : ""}
                  </Blank>
                ) : null}
              </>
            ) : null}
            {tab === "record" ? <AgentRecord agent={a.id} mine={mine} mayManage={!!me.may_manage} onSignedOut={onSignedOut} /> : null}
            {tab === "activity" ? <Timeline agent={a} /> : null}
            {tab === "evaluations" ? <AgentEvals agent={a.id} actions={does.map((d) => `${d.type}.${d.action}`)} asking={asking} onAsk={setAsking} onSignedOut={onSignedOut} /> : null}
          </div>
        </TabCard>
      }
      side={
        <Block title={t("Details")} className="record-details" end={mine ? <Button variant="ghost" onClick={() => setEditing(true)}>{t("Edit")}</Button> : undefined}>
          <p className="block-text pre-wrap" data-said>{a.task}</p>
          {does.length ? maySay(does.map((d) => ({ type: d.type, name: d.action, eyes: d.eyes, cases: d.eyes_when }))).map(([type, words]) => <FactLine key={type} name={type}>{words}</FactLine>)
            : <FactLine name={t("What it may do")}>{t("Read and annotate only.")}</FactLine>}
          <FactLine name={t("Autonomous limit")}>
            {a.most_runs_per_day == null
              ? t("No daily limit · {n} today", { n: a.ran_alone_today ?? 0 })
              : a.most_runs_per_day === 0
                ? t("Never (approval required)")
                : t("Max {max}/day · {n} today", { max: a.most_runs_per_day, n: a.ran_alone_today ?? 0 })}
          </FactLine>
          <FactLine name={t("Spend cap")}>{money(a.spend?.most_per_month)}</FactLine>
          <FactLine name={t("Holdout")}>{holdoutWords(a)}</FactLine>
          <FactLine name={t("Model")}>
            {a.endpoint ?? t("None")}
            {a.eval ? (
              <>
                {" "}
                <Badge tone={a.eval.ok ? "neutral" : "decide"} title={t("Checked {when}", { when: a.eval.finished_at })}>
                  {t("Eval {pct}% ({passed}/{total})", { pct: Math.round(a.eval.pass_rate * 100), passed: a.eval.passed, total: a.eval.total })}
                </Badge>
              </>
            ) : null}
          </FactLine>
          <FactLine name={t("Owner")}>{a.works_for ?? t("None")}</FactLine>
        </Block>
      }
    >
      {item !== undefined ? <WorkPanel id={item} me={me.id} onClose={() => setItem(undefined)} onChanged={found.reload} /> : null}
      {mine && editing ? (
        <EditAgent
          me={me}
          agent={a}
          onClose={() => setEditing(false)}
          onSaved={(why) => {
            setEditing(false);
            setSaid(why);
            found.reload();
          }}
          onSignedOut={onSignedOut}
        />
      ) : null}
    </RecordFrame>
  );
}
