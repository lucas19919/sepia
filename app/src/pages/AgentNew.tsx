// Making an agent, in the sheet beside the agents, a step at a time: when it starts, what it does, what it may do, and
// its name, tried on the real data before it's saved.

import { useMemo, useState } from "react";
import { IconFlask, IconRobot } from "@tabler/icons-react";
import { agents, ai, type Me } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { label, levelName, plural, typePlural } from "../format";
import { t } from "../i18n";
import { FilterBar } from "../components/Filters";
import { stateFilter, type Row } from "../listquery";
import { ChoiceRows, SheetSteps, SideSheet, type SheetStep } from "../components/SideSheet";
import { Button, Checkbox, Field, Select, TextArea, TextInput } from "../ui";
import { shortModel } from "../components/SetupSpecs";
import { type Trigger, type Tried, everyOptions, MayDo, PreviewResults, alonePerDayOptions, type Endpoints } from "./AgentShared";

type When = "flags" | "every" | "changed" | "goal";

export function NewAgentSheet({
  me,
  suggest,
  initialHandles,
  onClose,
  onCreated,
  onSignedOut,
}: {
  me: Me;
  suggest?: string;
  initialHandles?: string[];
  onClose: () => void;
  onCreated: (id: string) => void;
  onSignedOut: () => void;
}) {
  const endpoints = useLoad<Endpoints>(() => ai.endpoints(), [], onSignedOut);
  const mine = me.levels.indexOf(me.level);
  const rules = me.catalog.types.flatMap((ty) => (ty.rules ?? []).map((r) => ({ handle: `${ty.name}.${r.name}`, type: ty, ...r })));
  const fromSuggestion = rules.find((r) => r.handle === suggest);
  const [when, setWhen] = useState<When>("flags");
  const [handles, setHandles] = useState<string[]>(fromSuggestion ? [fromSuggestion.handle] : initialHandles ?? []);
  const [typeName, setTypeName] = useState(me.catalog.types[0]?.name ?? "");
  const [rows, setRows] = useState<Row[]>([]);
  const [cel, setCel] = useState("");
  const [every, setEvery] = useState("1440");
  const [perDay, setPerDay] = useState("1");
  const [alonePerDay, setAlonePerDay] = useState("20");
  const [spendCap, setSpendCap] = useState("");
  const [task, setTask] = useState(() => {
    if (!fromSuggestion) return "";
    const actions = fromSuggestion.type.actions.filter((a) => fromSuggestion.suggests?.includes(a.name));
    return [
      `Handle each ${label(fromSuggestion.name).toLowerCase()} on ${typePlural(fromSuggestion.type.name).toLowerCase()}: ${fromSuggestion.meaning}`,
      ...actions.map((a) => `${label(a.name)} when ${a.use_when.replace(/^./, (c) => c.toLowerCase())}`),
      "Note what you did on the record. If you can't decide, or it's outside what you may do, hand the work to a person with your notes.",
    ].join("\n");
  });
  const [id, setId] = useState(fromSuggestion ? `${fromSuggestion.name}_${fromSuggestion.type.name.toLowerCase()}`.slice(0, 40) : "");
  const [asked, setLevel] = useState<string>();
  const [compartments, setCompartments] = useState<string[]>(me.compartments);
  const [endpoint, setEndpoint] = useState("");
  const [problem, setProblem] = useState<string>();
  const [testing, setTesting] = useState(false);
  const [creating, setCreating] = useState(false);
  const [tried, setTried] = useState<Tried[]>();
  // One Sepia suggests comes with when it starts and what it does already said.
  const [step, setStep] = useState(fromSuggestion ? 2 : 0);
  const type = me.catalog.types.find((ty) => ty.name === typeName);
  // The model set for agents, unless another is picked; without one, the first there is.
  const usual = endpoints.data?.endpoints.find((e) => e.jobs?.includes("agents"))?.name;
  const model = endpoint || usual || endpoints.data?.endpoints[0]?.name || "";
  const chosen = endpoints.data?.endpoints.find((e) => e.name === model);
  // An agent reads at its person's level, or at its model's when that's lower, unless it's set lower still.
  const most = chosen ? Math.min(mine, me.levels.indexOf(chosen.highest_level)) : mine;
  const level = asked && me.levels.indexOf(asked) <= most ? asked : me.levels[most];
  const busy = testing || creating;

  const filter = type ? stateFilter(me, type, { rows, cel }) : undefined;
  const trigger: Trigger | undefined = useMemo(() => {
    if (when === "flags") return handles.length ? { flags: handles } : undefined;
    if (when === "goal") return { goal: true, every_minutes: Number(every), most_per_day: Number(perDay) };
    if (!typeName) return undefined;
    if (when === "changed") return { changed: typeName, filter: filter ?? null };
    return { every_minutes: Number(every), type: typeName, filter: filter ?? null };
  }, [when, handles, every, perDay, typeName, filter]);
  const relevant = when === "flags" ? me.catalog.types.filter((ty) => handles.some((h) => h.startsWith(`${ty.name}.`))) : when === "goal" ? me.catalog.types : type ? [type] : [];
  const actions = relevant.flatMap((ty) => ty.actions.map((a) => ({ type: ty.name, ...a })));
  const body = {
    id: id.trim(),
    task,
    level,
    compartments,
    trigger,
    endpoint: model && model !== usual ? model : undefined,
    most_runs_per_day: alonePerDay === "" ? null : Number(alonePerDay),
    most_spend_per_month: spendCap === "" ? null : Number(spendCap),
  };
  const ready = Boolean(trigger && task.trim() && model);

  const submit = async () => {
    if (busy || !trigger || !task.trim() || !id.trim()) return;
    setCreating(true);
    setProblem(undefined);
    try {
      await agents.create(body);
      onCreated(id.trim());
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setCreating(false);
    }
  };
  const tryIt = async () => {
    setTesting(true);
    setProblem(undefined);
    try {
      setTried((await agents.preview(undefined, { ...body, records: 5 })).preview);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setTesting(false);
    }
  };
  const flip = (list: string[], value: string) => (list.includes(value) ? list.filter((v) => v !== value) : [...list, value]);

  const starts: [When, string, string][] = [
    ["flags", t("Signal"), t("When Sepia raises one")],
    ["changed", t("Record change"), t("When a record is new or different")],
    ["every", t("Schedule"), t("Every so often, over a list")],
    ["goal", t("Goal scan"), t("It finds the work itself")],
  ];
  const everyName = everyOptions().find((o) => o.value === every)?.label;
  const whenSaid =
    when === "flags" ? handles.map((h) => label(h.split(".")[1])).join(", ")
    : when === "changed" ? typePlural(typeName)
    : when === "every" ? `${typePlural(typeName)} · ${everyName}`
    : `${t("Goal scan")} · ${everyName}`;
  /** A name to start from, once it's known when the agent starts. */
  const named = () => {
    if (id) return;
    const from = when === "flags" ? handles[0]?.split(".")[1] : when === "goal" ? "goal_scan" : `${typeName.replace(/(?!^)([A-Z])/g, "_$1").toLowerCase()}_agent`;
    setId((from ?? "").slice(0, 40));
  };

  const steps: SheetStep[] = [
    {
      title: t("When it starts"),
      ready: Boolean(trigger),
      said: whenSaid,
      body: (
        <div className="stack-3">
          <ChoiceRows label={t("When it starts")} value={when} choices={starts.map(([value, name, from]) => ({ value, name, from }))} onChange={setWhen} />
          {when === "flags" ? (
            <div className="card connect-checks" role="group" aria-label={t("Signals")}>
              {rules.length === 0 ? <div className="connect-check soft">{t("No signals in the model.")}</div> : null}
              {rules.map((r) => (
                <div key={r.handle} className="connect-check">
                  <Checkbox checked={handles.includes(r.handle)} onChange={() => setHandles((h) => flip(h, r.handle))} label={<>{label(r.name)} <span className="quiet">· {typePlural(r.type.name)}</span></>} />
                </div>
              ))}
            </div>
          ) : null}
          {when === "every" || when === "changed" ? (
            <Field label={t("Records")}>
              <Select value={typeName} onChange={(v) => { setTypeName(v); setRows([]); setCel(""); }} options={me.catalog.types.map((ty) => ({ value: ty.name, label: typePlural(ty.name) }))} />
            </Field>
          ) : null}
          {(when === "every" || when === "changed") && type ? (
            <div className="ui-field">
              <span className="ui-label">{t("Filter")}</span>
              <div className="list-filters mb-0"><FilterBar me={me} type={type} rows={rows} cel={cel} onChange={(r, c) => { setRows(r); setCel(c); }} /></div>
            </div>
          ) : null}
          {when === "every" || when === "goal" ? (
            <Field label={t("Interval")}><Select value={every} onChange={setEvery} options={everyOptions()} /></Field>
          ) : null}
          {when === "goal" ? (
            <Field label={t("Max/day")}>
              <Select value={perDay} onChange={setPerDay} options={["1", "2", "4", "8", "24"].map((n) => ({ value: n, label: n === "1" ? t("Once") : t("{n} times", { n }) }))} />
            </Field>
          ) : null}
        </div>
      ),
    },
    {
      title: t("What it does"),
      ready: Boolean(task.trim()),
      said: task.trim().split("\n")[0].slice(0, 90),
      body: <TextArea aria-label={t("Instructions")} rows={8} value={task} onChange={(e) => setTask(e.target.value)} placeholder={t("Describe what this agent should check and do.")} autoFocus />,
    },
    {
      title: t("What it may do"),
      ready: Boolean(model),
      said: [levelName(level), chosen ? shortModel(chosen.model) : t("no model"), plural(actions.length, t("action"), t("actions"))].join(" · "),
      body: (
        <div className="stack-3">
          {!model && endpoints.data ? <Link className="btn wide" href="/build/agents?view=models">{t("Connect a model")}</Link> : null}
          {model ? (
            <Field label={t("Model")}>
              <Select value={model} onChange={setEndpoint} options={(endpoints.data?.endpoints ?? []).map((e) => ({ value: e.name, label: shortModel(e.model), hint: t("Up to {level}", { level: levelName(e.highest_level) }) }))} />
            </Field>
          ) : null}
          <Field label={t("Clearance")}>
            <Select value={level} onChange={setLevel} options={me.levels.slice(0, most + 1).map((l) => ({ value: l, label: levelName(l) }))} />
          </Field>
          {me.compartments.length > 0 ? (
            <div className="card connect-checks" role="group" aria-label={t("Compartments")}>
              {me.compartments.map((c) => (
                <div key={c} className="connect-check"><Checkbox checked={compartments.includes(c)} onChange={() => setCompartments((all) => flip(all, c))} label={c} /></div>
              ))}
            </div>
          ) : null}
          {actions.length > 0 ? <dl className="pairs mb-0"><MayDo actions={actions} /></dl> : null}
          <Field label={t("Daily autonomous cap")}><Select value={alonePerDay} onChange={setAlonePerDay} options={alonePerDayOptions()} /></Field>
          <Field label={t("Monthly spend cap")}>
            <TextInput inputMode="decimal" placeholder={t("No cap")} value={spendCap} onChange={(e) => setSpendCap(e.target.value.replace(/[^\d.]/g, ""))} />
          </Field>
        </div>
      ),
    },
    {
      title: t("Name"),
      ready: Boolean(id.trim()),
      said: id,
      body: (
        <div className="stack-3">
          <TextInput aria-label={t("Name")} value={id} onChange={(e) => setId(e.target.value.toLowerCase().replace(/[\s-]+/g, "_").replace(/[^a-z0-9_]/g, ""))} placeholder="late_order_helper" autoComplete="off" spellCheck={false} autoFocus />
          <Button className="wide" icon={<IconFlask size={14} aria-hidden="true" />} onClick={() => void tryIt()} disabled={busy || !ready}>{testing ? t("Trying…") : t("Try it on 5 records")}</Button>
          {tried ? <PreviewResults tried={tried} /> : null}
        </div>
      ),
    },
  ];
  const title = fromSuggestion ? label(fromSuggestion.name) : t("New agent");
  return (
    <SideSheet mark={<span className="glyph brand"><IconRobot size={16} aria-hidden="true" /></span>} label={title} onClose={onClose}>
      <h2 className="h2 connect-title">{title}</h2>
      <SheetSteps steps={steps} at={step} onAt={(next) => { if (next === steps.length - 1) named(); setStep(next); }} />
      {problem ? <p className="problem mt-4" role="alert">{problem}</p> : null}
      <div className="connect-foot">
        <Button className="wide" variant="primary" disabled={busy || step < steps.length - 1 || !ready || !id.trim()} onClick={() => void submit()}>{creating ? t("Creating…") : t("Create agent")}</Button>
      </div>
    </SideSheet>
  );
}
