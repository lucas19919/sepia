// Making an agent, in the sheet beside the agents: say what it should do, or pick work no agent does yet from the list.
// Sepia fills in when it starts, what it may do and its limits, each on one line that opens to be changed.

import { useMemo, useState, type ReactNode } from "react";
import { IconChevronDown, IconFlask, IconRobot } from "@tabler/icons-react";
import { agents, ai, type Me, type TypeInfo } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { label, levelName, lower, shortModel, typePlural } from "../format";
import { t } from "../i18n";
import { FilterBar } from "../components/Filters";
import { stateFilter, type Row } from "../listquery";
import { eyesText } from "../components/Actions";
import { ChoiceRows, SideSheet } from "../components/SideSheet";
import { Button, Checkbox, Field, Problem, Select, TextArea, TextInput } from "../ui";
import { type Trigger, type Tried, alonePerDayOptions, everyOptions, PreviewResults, type Endpoints } from "./AgentShared";

type When = "flags" | "every" | "changed" | "goal";
type Rule = NonNullable<TypeInfo["rules"]>[number] & { handle: string; type: TypeInfo };
type Part = "when" | "does" | "settings";

/** What an agent on a signal is told: what the signal means, and when to take each action it suggests. */
function taskFor(rule: Rule): string {
  const actions = rule.type.actions.filter((a) => rule.suggests?.includes(a.name));
  return [
    `Handle each ${label(rule.name).toLowerCase()} on ${typePlural(rule.type.name).toLowerCase()}: ${rule.meaning}`,
    ...actions.map((a) => `${label(a.name)} when ${a.use_when.replace(/^./, (c) => c.toLowerCase())}`),
    "Note what you did on the record. If you can't decide, or it's outside what you may do, hand the work to a person with your notes.",
  ].join("\n");
}

const UMLAUTS: Record<string, string> = { ä: "ae", ö: "oe", ü: "ue", ß: "ss" };

/** A name no other agent has, from what it's for. */
function nameFrom(words: string, taken: string[]): string {
  const plain = words.toLowerCase().replace(/[äöüß]/g, (c) => UMLAUTS[c]).normalize("NFD").replace(/\p{M}/gu, "");
  const base = plain.replace(/[^a-z0-9]+/g, " ").trim().split(" ").filter((w) => w.length > 2).slice(0, 4).join("_").replace(/^[^a-z]+/, "").slice(0, 36) || "agent";
  if (!taken.includes(base)) return base;
  let n = 2;
  while (taken.includes(`${base}_${n}`)) n += 1;
  return `${base}_${n}`;
}

/** One line of what it'll be: its name, what Sepia chose, and what opens under it to change that. */
function Line({ name, said, sub, open, onOpen, children }: { name: string; said: string; sub?: string; open: boolean; onOpen: () => void; children: ReactNode }) {
  return (
    <>
      <button type="button" className="row top agent-line" aria-expanded={open} onClick={onOpen}>
        <span className="agent-line-name">{name}</span>
        <span className="grow">
          <span className="row-title block">{said}</span>
          {sub ? <span className="row-sub block">{sub}</span> : null}
        </span>
        <IconChevronDown size={16} aria-hidden="true" />
      </button>
      {open ? <div className="agent-line-body stack-3">{children}</div> : null}
    </>
  );
}

export function NewAgentSheet({
  me,
  suggest,
  initialHandles,
  taken,
  onClose,
  onCreated,
  onSignedOut,
}: {
  me: Me;
  suggest?: string;
  initialHandles?: string[];
  /** The names agents have already. */
  taken: string[];
  onClose: () => void;
  onCreated: (id: string) => void;
  onSignedOut: () => void;
}) {
  const endpoints = useLoad<Endpoints>(() => ai.endpoints(), [], onSignedOut);
  const mine = me.levels.indexOf(me.level);
  const rules = me.catalog.types.flatMap((ty) => (ty.rules ?? []).map((r): Rule => ({ handle: `${ty.name}.${r.name}`, type: ty, ...r })));
  // The signals it was opened for, from the list of agents or from what waits on someone.
  const picked = rules.filter((r) => r.handle === suggest || initialHandles?.includes(r.handle));
  const [when, setWhen] = useState<When>("flags");
  const [handles, setHandles] = useState(picked.map((r) => r.handle));
  const [typeName, setTypeName] = useState(me.catalog.types[0]?.name ?? "");
  const [rows, setRows] = useState<Row[]>([]);
  const [cel, setCel] = useState("");
  const [every, setEvery] = useState("1440");
  const [perDay, setPerDay] = useState("1");
  // It asks a person before everything it does, until whoever it works for gives it a daily number to do alone.
  const [alonePerDay, setAlonePerDay] = useState("0");
  const [spendCap, setSpendCap] = useState("");
  const [task, setTask] = useState(picked.map(taskFor).join("\n\n"));
  const [about, setAbout] = useState(picked[0]?.name ?? "");
  const [named, setNamed] = useState<string>();
  const id = named ?? nameFrom(about, taken);
  const [asked, setLevel] = useState<string>();
  const [compartments, setCompartments] = useState<string[]>(me.compartments);
  const [endpoint, setEndpoint] = useState("");
  const [problem, setProblem] = useState<string>();
  const [testing, setTesting] = useState(false);
  const [creating, setCreating] = useState(false);
  const [tried, setTried] = useState<Tried[]>();
  // Said or picked, so what it'll be is shown.
  const [known, setKnown] = useState(picked.length > 0);
  const [reading, setReading] = useState(false);
  const [open, setOpen] = useState<Part>();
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
  const everyName = everyOptions().find((o) => o.value === every)?.label ?? "";
  const whenSaid =
    when === "flags" ? handles.map((h) => label(h.split(".")[1])).join(", ")
    : when === "changed" ? t("When {types} change", { types: lower(typePlural(typeName)) })
    : everyName;
  const whenSub = when === "flags" ? relevant.map((ty) => typePlural(ty.name)).join(", ") : when === "every" ? typePlural(typeName) : when === "goal" ? t("It finds the work itself") : undefined;
  // What it's for: the actions its signals suggest, or its own words.
  const suggested = when === "flags" ? rules.filter((r) => handles.includes(r.handle)).flatMap((r) => actions.filter((a) => a.type === r.type.name && r.suggests?.includes(a.name))) : [];
  const does = suggested.length ? [...new Set(suggested.map((a) => label(a.name)))].join(", ") : task.trim().split("\n")[0].slice(0, 90);
  const asks = alonePerDay === "0" ? t("Asks you first") : [...new Set(suggested.map((a) => (a.eyes ? eyesText(a.eyes) : t("Without approval"))))].join(" · ");
  const alone = alonePerDay === "0" ? "" : alonePerDay === "" ? t("No limit") : t("{n} a day alone", { n: alonePerDay });
  const flipOpen = (part: Part) => setOpen((now) => (now === part ? undefined : part));

  // The agents' model reads when it starts and its name from the words. Without one, or without an answer, it looks for the
  // work itself once a day.
  const say = async () => {
    setReading(true);
    const read = await agents.fromWords(task, body.endpoint).catch(() => undefined) as { trigger: Trigger; name?: string | null } | undefined;
    if (read && "flags" in read.trigger) setHandles(read.trigger.flags);
    else setWhen("goal");
    if (read && "goal" in read.trigger) setEvery(String(read.trigger.every_minutes));
    setAbout(read?.name ?? task);
    setReading(false);
    setKnown(true);
  };

  const mark = <span className="glyph agent"><IconRobot size={18} aria-hidden="true" /></span>;
  if (!known) {
    return (
      <SideSheet
        mark={mark}
        title={t("New agent")}
        onClose={onClose}
        foot={<Button className="wide" variant="primary" disabled={reading || !task.trim()} onClick={() => void say()}>{reading ? t("Reading…") : t("Next")}</Button>}
      >
        <TextArea aria-label={t("What should it do?")} rows={4} value={task} onChange={(e) => setTask(e.target.value)} placeholder={t("What should it do?")} autoFocus />
      </SideSheet>
    );
  }

  return (
    <SideSheet
      mark={mark}
      title={label(id)}
      label={label(id)}
      onClose={onClose}
      foot={
        model || !endpoints.data ? (
          <>
            <Button className="wide" variant="primary" disabled={busy || !ready || !id.trim()} onClick={() => void submit()}>{creating ? t("Starting…") : t("Start agent")}</Button>
            <Button className="wide" icon={<IconFlask size={16} aria-hidden="true" />} onClick={() => void tryIt()} disabled={busy || !ready}>{testing ? t("Trying…") : t("Try it on 5 records")}</Button>
          </>
        ) : <Link className="btn primary wide" href="/build/agents?view=models">{t("Connect a model")}</Link>
      }
    >
      <div className="card rows">
        <Line name={t("When")} said={whenSaid || t("Not set")} sub={whenSub} open={open === "when" || !trigger} onOpen={() => flipOpen("when")}>
          <ChoiceRows label={t("When")} value={when} choices={starts.map(([value, name, from]) => ({ value, name, from }))} onChange={setWhen} />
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
        </Line>
        <Line name={t("Does")} said={does} sub={asks || undefined} open={open === "does"} onOpen={() => flipOpen("does")}>
          <TextArea aria-label={t("Instructions")} rows={8} value={task} onChange={(e) => setTask(e.target.value)} />
        </Line>
        <Line name={t("Limits")} said={t("Reads up to {level}", { level: levelName(level) })} sub={[alone, chosen ? shortModel(chosen.model) : ""].filter(Boolean).join(" · ")} open={open === "settings"} onOpen={() => flipOpen("settings")}>
          <Field label={t("Name")}>
            <TextInput value={id} onChange={(e) => setNamed(e.target.value.toLowerCase().replace(/[\s-]+/g, "_").replace(/[^a-z0-9_]/g, ""))} autoComplete="off" spellCheck={false} />
          </Field>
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
          <Field label={t("Daily autonomous cap")}><Select value={alonePerDay} onChange={setAlonePerDay} options={alonePerDayOptions()} /></Field>
          <Field label={t("Monthly spend cap")}>
            <TextInput inputMode="decimal" placeholder={t("No cap")} value={spendCap} onChange={(e) => setSpendCap(e.target.value.replace(/[^\d.]/g, ""))} />
          </Field>
        </Line>
      </div>
      <Problem className="mt-4">{problem}</Problem>
      {tried ? <div className="card mt-4"><PreviewResults tried={tried} /></div> : null}
    </SideSheet>
  );
}
