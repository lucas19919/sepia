// Studio's Models: where models come from, and which one does what. A provider is connected once, with one key; its sheet
// adds more of its models with the key it has, says what each may see, replaces the key and disconnects it. This machine
// is among them, with the models Sepia runs itself. Under them, the model for answers, drafting and PDFs, the one every
// agent uses and any agent's own, and those for search and reranking.

import { useEffect, useState, type FormEvent } from "react";
import { IconChevronRight, IconPlus, IconX } from "@tabler/icons-react";
import { settings as settingsApi, setups } from "../api";
import { describe, useLoad } from "../load";
import { navigate } from "../router";
import { t } from "../i18n";
import { Button, Combobox, Field, Menu, Section, Select, TextInput, useToast } from "../ui";
import { AskPanel, CopyField, Frame, SetupSheet } from "./SetupSheet";
import { HERE, JOBS, LOCAL_JOBS, Mark, PROVIDER_TILES, SPECS, isSetup, nameOf, pathFor, shortModel, type Connection, type LocalModel, type ModelRow, type SetupsRead } from "./SetupSpecs";
import { Problem, Tile } from "./Setups";

/** What a job is called on screen. */
const jobName = (job: string) => t(JOBS.find(([id]) => id === job)?.[1] ?? job);

const specOf = (c: Connection) => (isSetup(c.provider) ? SPECS[c.provider] : SPECS.other);

const doesOf = (m: ModelRow) => (m.rerank ? t("Reranking") : m.search ? t("Search") : undefined);

type Agent = { id: string; endpoint?: string | null; uses_default?: boolean };

export function ProvidersBoard({ open, data, agents, reload, onChanged, onSignedOut }: { open?: string; data?: SetupsRead; agents?: Agent[]; reload?: () => void; onChanged?: () => void; onSignedOut?: () => void }) {
  const own = useLoad<SetupsRead>(() => (data ? Promise.resolve(data) : setups.read()), [Boolean(data)], onSignedOut);
  const r = data ?? own.data;
  const changed = () => {
    (reload ?? own.reload)();
    onChanged?.();
  };
  if (!r && own.problem) return <Problem text={own.problem} />;
  if (!r) return <div className="quiet">{t("Loading…")}</div>;
  const spec = isSetup(open) && SPECS[open].where === "ai" ? SPECS[open] : undefined;
  // `provider:<model>` opens the provider one of its models is from, and so does an older link to a model.
  const named = open?.match(/^(?:provider|model):(.+)$/)?.[1];
  const managed = named ? r.connections.find((c) => c.models.includes(named)) : undefined;
  const machine = (
    <button type="button" className="row setup-row" data-machine onClick={() => navigate(pathFor("ai", "machine"))}>
      <Mark spec={HERE} />
      <span className="grow">
        <span className="row-title block">{nameOf(HERE)}</span>
        <span className="row-sub block">{[...new Set(r.local.models.filter((m) => m.there).map((m) => jobName(m.job)))].join(" · ") || t("No models yet")}</span>
      </span>
      <IconChevronRight size={16} className="soft" aria-hidden="true" />
    </button>
  );
  return (
    <div data-loaded>
      {r.connections.length ? (
          <Section
            title={t("Providers")}
            className="setup-section"
            actions={
              <Menu
                label={t("Add a provider")}
                trigger={<Button size="s" icon={<IconPlus size={14} aria-hidden="true" />}>{t("Add a provider")}</Button>}
                items={PROVIDER_TILES.map((id) => ({ label: nameOf(SPECS[id]), icon: <Mark spec={SPECS[id]} />, onSelect: () => navigate(pathFor("ai", id)) }))}
              />
            }
          >
            <div className="card rows setup-rows" aria-label={t("Providers")}>
              {r.connections.map((c) => (
                <button key={c.id} type="button" className="row setup-row" data-provider={c.id} onClick={() => navigate(pathFor("ai", `provider:${c.id}`))}>
                  <Mark spec={specOf(c)} />
                  <span className="grow">
                    <span className="row-title block">{t(c.name)}</span>
                    <span className="row-sub block">{c.models.map((m) => shortModel(r.models.find((x) => x.name === m)?.model ?? m)).join(" · ")}</span>
                  </span>
                  {!c.keyless && !c.key ? <span className="tag decide">{t("Key missing")}</span> : null}
                  <IconChevronRight size={16} className="soft" aria-hidden="true" />
                </button>
              ))}
              {machine}
            </div>
          </Section>
      ) : (
        <section className="ui-section setup-section" aria-label={t("Add a provider")}>
          <div className="setup-board short" aria-label={t("Add a provider")}>
            {PROVIDER_TILES.map((id) => <Tile key={id} spec={SPECS[id]} where="ai" />)}
          </div>
          <div className="card rows setup-rows mt-3">{machine}</div>
        </section>
      )}
      <Defaults read={r} agents={agents ?? []} onChanged={changed} />
      {open === "machine" ? <MachineSheet read={r} /> : null}
      {spec ? <SetupSheet key={spec.id} spec={spec} read={r} onChanged={changed} onSignedOut={onSignedOut} /> : null}
      {managed ? <ProviderSheet key={managed.host + managed.provider} c={managed} read={r} onChanged={changed} /> : null}
    </div>
  );
}

/** The model for each job, and under Agents, each agent's own where it has one. */
function Defaults({ read, agents, onChanged }: { read: SetupsRead; agents: Agent[]; onChanged: () => void }) {
  const [busy, setBusy] = useState<string>();
  const [problem, setProblem] = useState<string>();
  const nameFor = (id?: string | null) => {
    const found = read.models.find((m) => m.name === id);
    return found ? shortModel(found.model) : id ?? undefined;
  };
  const assign = async (job: string, id: string) => {
    setBusy(job);
    setProblem(undefined);
    try {
      await settingsApi.change(id ? { do: "assign", id, job } : { do: "unassign", job });
      if (job === "embeddings") toast({ text: t("Search is being rebuilt. Until then, some is found by its words only.") });
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(undefined);
    }
  };
  const toast = useToast();
  const several = read.connections.length > 1;
  const local = read.local;
  /** The model on this machine a job uses, as its choice says: the one chosen, `off`, or empty for what Sepia picks. */
  const chosenHere = (job: string) => {
    const mine = LOCAL_JOBS.find((x) => x === job);
    const use = mine && local[mine];
    return use?.chosen ? (use.model ? `local:${use.model}` : "off") : "";
  };
  const optionsFor = (job: string, value: string) => {
    const does = (m: ModelRow) => (job === "embeddings" ? m.search : job === "reranking" ? m.rerank : job !== "scans" && m.chat);
    const here = local.models.filter((m) => m.job === job);
    // The one Sepia picks by itself is the first choice already.
    const own = here.find((m) => m.there)?.name;
    const shown = here.filter((m) => value === `local:${m.name}` || (m.there && m.name !== own));
    // One that was chosen stays chosen when its files are gone, and says so.
    const gone = value.startsWith("local:") && !shown.some((m) => value === `local:${m.name}`) ? [{ value, label: value.slice("local:".length), hint: t("Not installed") }] : [];
    return [
      ...gone,
      ...shown.map((m) => ({ value: `local:${m.name}`, label: m.name, hint: m.there ? nameOf(HERE) : t("Not installed") })),
      ...read.models
        .filter((m) => m.name === value || does(m))
        .map((m) => ({ value: m.name, label: shortModel(m.model), hint: several || here.length ? t(read.connections.find((c) => c.models.includes(m.name))?.name ?? "") : undefined })),
      ...(job === "reranking" || job === "scans" ? [{ value: "off", label: t("Off"), hint: undefined }] : []),
    ];
  };
  const reads = async (n: string) => {
    setBusy("reranking");
    setProblem(undefined);
    try {
      await settingsApi.change({ do: "set_reads", reads: Number(n) });
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(undefined);
    }
  };
  const reranks = Boolean(read.defaults.reranking || local.reranking.model);
  const row = (job: string, label: string, value: string, none: string, agent?: boolean) => (
    <div key={job} className={`row setup-row${agent ? " of-agents" : ""}`} data-job={job}>
      <span className="grow job-name">
        <span className="row-title">{label}</span>
        {job === "reranking" && reranks ? (
          <Select className="job-reads" aria-label={t("Passages it reads")} disabled={busy === job} value={String(local.reads)} onChange={(n) => void reads(n)} options={[...new Set([5, 10, 20, 30, 50, local.reads])].sort((a, b) => a - b).map((n) => ({ value: String(n), label: t("Top {n}", { n }) }))} />
        ) : null}
      </span>
      <Select className="job-model" aria-label={t("Model for {job}", { job: label })} disabled={busy === job} value={value} onChange={(id) => void assign(job, id)} options={[{ value: "", label: none }, ...optionsFor(job, value)]} />
    </div>
  );
  // What a job without its own model falls back to.
  const ours = (job: string) => (local.models.some((m) => m.job === job && m.there) ? t("Sepia's own") : t("Not installed"));
  const none: Record<string, string> = { documents: t("Same as drafting"), embeddings: ours("embeddings"), reranking: ours("reranking"), scans: ours("scans") };
  // Until a provider's connected, only what this machine does has anything to choose.
  const jobs = JOBS.filter(([job]) => read.connections.length || LOCAL_JOBS.some((x) => x === job));
  const last = jobs.findIndex(([job]) => job === "agents") + 1;
  const jobRow = ([job, label]: [string, string]) => row(job, t(label), read.defaults[job] ?? chosenHere(job), none[job] ?? t("None"));
  const fallback = nameFor(read.defaults.agents);
  return (
    <Section title={t("Default models")} className="setup-section">
      {problem ? <Problem text={problem} /> : null}
      <div className="card rows setup-rows" aria-label={t("Default models")}>
        {jobs.slice(0, last).map(jobRow)}
        {(last ? agents : []).map((a) => row(`agent:${a.id}`, a.id, a.uses_default ? "" : a.endpoint ?? "", fallback ? t("Default ({model})", { model: fallback }) : t("Default"), true))}
        {jobs.slice(last).map(jobRow)}
      </div>
    </Section>
  );
}

/** This machine: the models Sepia runs itself, and how to get one that isn't there. */
function MachineSheet({ read }: { read: SetupsRead }) {
  const [asking, setAsking] = useState(false);
  const inUse = (m: LocalModel) => !read.defaults[m.job] && LOCAL_JOBS.some((job) => job === m.job && read.local[job].model === m.name);
  return (
    <Frame spec={HERE} where="ai" asking={asking} onAsk={() => setAsking(!asking)} label={nameOf(HERE)}>
      <h2 className="h2 connect-title">{nameOf(HERE)}</h2>
      {asking ? <AskPanel spec={HERE} help={HERE.ask} /> : null}
      <div className="connect-part">
        <p className="connect-part-title">{t("Models")}</p>
        <div className="card rows provider-models">
          {read.local.models.map((m) => (
            <div key={m.name} className="row" data-model={m.name}>
              <div className="grow min-w-0">
                <div className="row-title">{m.name}</div>
                <div className="row-sub">{jobName(m.job)}{m.there ? "" : ` · ${t("Not installed")}`}</div>
                {m.there ? null : <CopyField label={t("Run in Sepia's folder")} value={`python3 deploy/get_model.py ${m.name}`} />}
              </div>
              {m.there && inUse(m) ? <span className="tag">{t("In use")}</span> : null}
            </div>
          ))}
        </div>
      </div>
    </Frame>
  );
}

/** A connected provider: its models and what each may see, one more of them, its key, and Disconnect. */
function ProviderSheet({ c, read, onChanged }: { c: Connection; read: SetupsRead; onChanged: () => void }) {
  const spec = specOf(c);
  const toast = useToast();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [listed, setListed] = useState<string[]>();
  const [unlisted, setUnlisted] = useState<string>();
  const [typed, setTyped] = useState<string>();
  const [replacing, setReplacing] = useState(false);
  const [key, setKey] = useState("");
  const [leaving, setLeaving] = useState(false);
  const models = c.models.map((name) => read.models.find((m) => m.name === name)).filter((m): m is ModelRow => Boolean(m));
  const setup = isSetup(c.provider) ? c.provider : "other";
  const sealed = c.key;

  // What it offers is asked for as the sheet opens, with the key it has.
  useEffect(() => {
    let here = true;
    setUnlisted(undefined);
    setups.change({ do: "check", setup, fields: { from: c.id } }).then(
      (found: { chat: string[]; vectors: string[]; rerankers: string[]; unlisted?: boolean }) => {
        if (!here) return;
        if (found.unlisted) setTyped("");
        else setListed([...found.chat, ...found.vectors, ...found.rerankers]);
      },
      (error) => here && setUnlisted(describe(error)),
    );
    return () => {
      here = false;
    };
  }, [c.id, setup, sealed]);

  const act = async (call: () => Promise<unknown>, said?: string, after?: () => void) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await call();
      if (said) toast({ text: said });
      after?.();
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  // One more model may see what the provider's first may, until that's changed.
  const add = (model: string) =>
    act(
      () => setups.change({ do: "add_model", setup, fields: { from: c.id }, choices: { model, ceiling: { level: models[0]?.level ?? read.levels[0], compartments: models[0]?.compartments ?? [] } } }),
      t("{model} is added", { model: shortModel(model) }),
    );
  const see = (m: ModelRow, compartment: string, on: boolean) =>
    act(() => settingsApi.change({ do: "set_endpoint_compartments", id: m.name, compartments: on ? [...m.compartments, compartment] : m.compartments.filter((x) => x !== compartment) }));
  const replace = (event: FormEvent) => {
    event.preventDefault();
    if (!key.trim()) return;
    void act(() => setups.change({ do: "replace_key", name: c.id, fields: { key } }), t("The new key works"), () => {
      setKey("");
      setReplacing(false);
    });
  };
  const more = (listed ?? []).filter((m) => !models.some((x) => x.model === m));
  return (
    <Frame spec={spec} where="ai" asking={asking} onAsk={() => setAsking(!asking)} label={t(c.name)}>
      <h2 className="h2 connect-title">{t(c.name)}</h2>
      {asking ? <AskPanel spec={spec} help={spec.ask} /> : null}
      <div className="connect-part">
        <p className="connect-part-title">{t("Models")}</p>
        <div className="card rows provider-models">
          {models.map((m) => (
            <div key={m.name} className="row" data-model={m.name}>
              <div className="grow">
                <div className="row-title">{shortModel(m.model)}</div>
                <div className="row-sub">{[doesOf(m), m.sees].filter(Boolean).join(" · ")}</div>
                {read.compartments.length ? (
                  <div className="setup-ceiling">
                    {read.compartments.map((x) => (
                      <label key={x} className="setup-pick"><input type="checkbox" disabled={busy} checked={m.compartments.includes(x)} onChange={(e) => void see(m, x, e.target.checked)} />{x}</label>
                    ))}
                  </div>
                ) : null}
              </div>
              {models.length > 1 ? (
                <Button variant="ghost" icon={<IconX size={16} />} label={t("Remove {name}", { name: shortModel(m.model) })} disabled={busy} onClick={() => void act(() => setups.change({ do: "remove_model", name: m.name }), t("{model} is removed", { model: shortModel(m.model) }), () => (m.name === c.id ? navigate(pathFor("ai", `provider:${models.find((x) => x !== m)!.name}`)) : undefined))} />
              ) : null}
            </div>
          ))}
        </div>
        {typed === undefined ? (
          <div className="provider-add">
            <Combobox
              aria-label={t("Add a model")}
              onChange={(model) => void add(model)}
              options={more.map((m) => ({ value: m, label: shortModel(m) }))}
              searchPlaceholder={t("Search models")}
              empty={t("No more models")}
              trigger={<Button disabled={busy || !listed} icon={<IconPlus size={14} aria-hidden="true" />}>{t("Add a model")}</Button>}
            />
          </div>
        ) : (
          // One that has no list: its model's name is typed.
          <form className="setup-copy provider-add" onSubmit={(event) => { event.preventDefault(); void add(typed.trim()).then(() => setTyped("")); }}>
            <TextInput className="grow" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={t("A model's name")} aria-label={t("Add a model")} spellCheck={false} autoComplete="off" />
            <Button type="submit" disabled={busy || !typed.trim()}>{t("Add")}</Button>
          </form>
        )}
        {unlisted ? <p className="problem small" role="alert">{unlisted}</p> : null}
      </div>
      {c.keyless ? null : (
        <div className="connect-part">
          <p className="connect-part-title">{t("Key")}</p>
          {c.key === "env" ? (
            <p className="setup-line">{t("Set where Sepia runs")}</p>
          ) : replacing || !c.key ? (
            <form className="setup-copy" onSubmit={replace}>
              <Field label={t("New key")}>
                <TextInput type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} autoFocus={replacing} />
              </Field>
              <Button type="submit" variant="primary" disabled={busy || !key.trim()}>{t("Replace")}</Button>
            </form>
          ) : (
            <p className="setup-line">{t("Sealed")} · <button type="button" className="link" onClick={() => setReplacing(true)}>{t("Replace")}</button></p>
          )}
        </div>
      )}
      {problem ? <p className="problem connect-problem" role="alert">{problem}</p> : null}
      <div className="connect-foot">
        {leaving ? (
          <Button variant="danger" className="wide" disabled={busy} onClick={() => void act(() => setups.change({ do: "disconnect", name: c.id }), t("{name} is disconnected", { name: t(c.name) }), () => navigate(pathFor("ai")))}>{t("Disconnect, and delete its key")}</Button>
        ) : (
          <Button className="wide" disabled={busy} onClick={() => setLeaving(true)}>{t("Disconnect")}</Button>
        )}
      </div>
    </Frame>
  );
}
