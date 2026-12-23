// Making an agent: when it runs, what it watches and what it may do, tried on the real data before it's saved.

import { useMemo, useState, type FormEvent } from "react";
import { IconChevronDown, IconChevronRight, IconFlask } from "@tabler/icons-react";
import { agents, ai, type Me } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { label, levelName, plural, typePlural } from "../format";
import { t } from "../i18n";
import { FilterBar } from "../components/Filters";
import { stateFilter, type Row } from "../listquery";
import { Button, Checkbox, Dialog, Field, Segmented, Select, TextArea, TextInput } from "../ui";
import { shortModel } from "../components/SetupSpecs";
import { type Trigger, type Tried, everyOptions, MayDo, PreviewResults, alonePerDayOptions, type Endpoints } from "./AgentShared";

type When = "flags" | "every" | "changed" | "goal";

export function NewAgentDialog({
  open,
  me,
  suggest,
  initialHandles,
  onClose,
  onCreated,
  onSignedOut,
}: {
  open: boolean;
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
  const [advancedOpen, setAdvancedOpen] = useState(false);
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

  const submit = async (event?: FormEvent) => {
    event?.preventDefault();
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

  return (
    <Dialog
      open={open}
      wide
      onOpenChange={(next) => (next ? undefined : onClose())}
      title={fromSuggestion ? label(fromSuggestion.name) : t("New agent")}
      footer={
        <>
          <Button icon={<IconFlask size={14} aria-hidden="true" />} onClick={tryIt} disabled={busy || !ready}>
            {testing ? t("Previewing…") : t("Preview (5)")}
          </Button>
          <span className="grow" />
          <Button variant="ghost" onClick={onClose}>{t("Cancel")}</Button>
          <Button variant="primary" disabled={busy || !trigger || !task.trim() || !id.trim()} onClick={() => void submit()}>
            {creating ? t("Creating…") : t("Create agent")}
          </Button>
        </>
      }
    >
      <form className="ui-form" onSubmit={submit}>
        {!model && endpoints.data ? (
          <p className="problem t-s">{t("Add an AI model in")} <Link href="/settings?tab=ai">{t("Settings → AI & Spend")}</Link> {t("first.")}</p>
        ) : null}

        <Field label={t("Name")}>
          <TextInput value={id} onChange={(e) => setId(e.target.value.toLowerCase().replace(/[\s-]+/g, "_").replace(/[^a-z0-9_]/g, ""))} placeholder="late_order_helper" autoComplete="off" spellCheck={false} autoFocus />
        </Field>

        <div className="ui-field">
          <span className="ui-label">{t("Trigger")}</span>
          <Segmented
            aria-label={t("Trigger")}
            size="s"
            value={when}
            onChange={setWhen}
            options={[
              { value: "flags", label: t("Signal") },
              { value: "every", label: t("Schedule") },
              { value: "changed", label: t("Record change") },
              { value: "goal", label: t("Goal scan") },
            ]}
          />
        </div>

        {when === "flags" ? (
          <div className="card stat-grid">
            {rules.length === 0 ? <div className="soft small">{t("No signals in the model.")}</div> : null}
            {rules.map((r) => (
              <Checkbox
                key={r.handle}
                checked={handles.includes(r.handle)}
                onChange={() => setHandles((h) => flip(h, r.handle))}
                label={<>{label(r.name)} <span className="quiet">· {typePlural(r.type.name).toLowerCase()}</span></>}
              />
            ))}
          </div>
        ) : null}

        {when === "every" || when === "changed" ? (
          <>
            <div className="ui-form-row">
              <Field label={t("Records")}>
                <Select value={typeName} onChange={(v) => { setTypeName(v); setRows([]); setCel(""); }} options={me.catalog.types.map((ty) => ({ value: ty.name, label: typePlural(ty.name) }))} />
              </Field>
              {when === "every" ? (
                <Field label={t("Interval")}>
                  <Select value={every} onChange={setEvery} options={everyOptions()} />
                </Field>
              ) : null}
            </div>
            {type ? (
              <div className="builder-filters">
                <span className="ui-label">{t("Filter")}</span>
                <div className="list-filters mb-0">
                  <FilterBar me={me} type={type} rows={rows} cel={cel} onChange={(r, c) => { setRows(r); setCel(c); }} />
                </div>
              </div>
            ) : null}
          </>
        ) : null}

        {when === "goal" ? (
          <div className="ui-form-row">
            <Field label={t("Interval")}>
              <Select value={every} onChange={setEvery} options={everyOptions()} />
            </Field>
            <Field label={t("Max/day")}>
              <Select value={perDay} onChange={setPerDay} options={["1", "2", "4", "8", "24"].map((n) => ({ value: n, label: n === "1" ? t("Once") : t("{n} times", { n }) }))} />
            </Field>
          </div>
        ) : null}

        <Field label={t("Instructions")}>
          <TextArea aria-label={t("Instructions")} rows={4} value={task} onChange={(e) => setTask(e.target.value)} placeholder={t("Describe what this agent should check and do.")} />
        </Field>

        <Button
          variant="ghost"
          size="s"
          className="settings-toggle self-start"
          icon={advancedOpen ? <IconChevronDown size={14} aria-hidden="true" /> : <IconChevronRight size={14} aria-hidden="true" />}
          aria-expanded={advancedOpen}
          aria-controls="agent-settings"
          onClick={() => setAdvancedOpen((o) => !o)}
        >
          {t("Limits & access")}
          <span className="quiet t-s">· {levelName(level)} · {chosen ? shortModel(chosen.model) : t("no model")} · {plural(actions.length, t("action"), t("actions"))}</span>
        </Button>

        {advancedOpen ? (
          <div id="agent-settings" className="ui-form">
            <div className="ui-form-row">
              <Field label={t("Clearance")}>
                <Select value={level} onChange={setLevel} options={me.levels.slice(0, most + 1).map((l) => ({ value: l, label: levelName(l) }))} />
              </Field>
              <Field label={t("Model")}>
                {model ? (
                  <Select value={model} onChange={setEndpoint} options={(endpoints.data?.endpoints ?? []).map((e) => ({ value: e.name, label: shortModel(e.model), hint: t("Up to {level}", { level: levelName(e.highest_level) }) }))} />
                ) : (
                  <TextInput value={endpoints.data ? t("No models configured") : t("Loading…")} readOnly disabled />
                )}
              </Field>
            </div>
            <div className="ui-form-row">
              <Field label={t("Daily autonomous cap")}>
                <Select value={alonePerDay} onChange={setAlonePerDay} options={alonePerDayOptions()} />
              </Field>
              <Field label={t("Monthly spend cap")}>
                <TextInput inputMode="decimal" placeholder={t("No cap")} value={spendCap} onChange={(e) => setSpendCap(e.target.value.replace(/[^\d.]/g, ""))} />
              </Field>
            </div>
            {me.compartments.length > 0 ? (
              <div className="ui-field">
                <span className="ui-label">{t("Compartments")}</span>
                <div className="settings-compartments">
                  {me.compartments.map((c) => (
                    <Checkbox key={c} checked={compartments.includes(c)} onChange={() => setCompartments((all) => flip(all, c))} label={c} />
                  ))}
                </div>
              </div>
            ) : null}
            {actions.length > 0 ? (
              <div className="card rows">
                <MayDo actions={actions} />
              </div>
            ) : null}
          </div>
        ) : null}

        {tried ? <PreviewResults tried={tried} /> : null}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
      </form>
    </Dialog>
  );
}
