// Studio's Models: where models come from, and which one does what, each a tile. A provider is connected once, with one
// key; its sheet adds more of its models with the key it has, says what each may see, replaces the key and disconnects
// it. This machine is among them, with the models Sepia runs itself. Under them is a tile for each job, with the model
// that does it; its sheet picks another, and Agents' also picks one for a single agent.

import { useEffect, useState, type FormEvent } from "react";
import { IconPlus, IconX } from "@tabler/icons-react";
import { settings as settingsApi, setups } from "../api";
import { describe, useTry } from "../load";
import { navigate } from "../router";
import { t } from "../i18n";
import { ChoiceRows } from "./SideSheet";
import { Button, Combobox, Field, Section, Select, TextInput, useToast } from "../ui";
import { AskPanel, Frame, SetupSheet } from "./SetupSheet";
import { HERE, JOBS, LOCAL_JOBS, Mark, PROVIDER_TILES, SPECS, isSetup, nameOf, pathFor, shortModel, type Connection, type LocalModel, type ModelRow, type SetupsRead, type Spec } from "./SetupSpecs";
import { Tile } from "./Setups";
import { CopyField } from "./Copy";

/** What a job is called on screen. */
const jobName = (job: string) => t(JOBS.find(([id]) => id === job)?.[1] ?? job);

const specOf = (c: Connection) => (isSetup(c.provider) ? SPECS[c.provider] : SPECS.other);

const doesOf = (m: ModelRow) => (m.rerank ? t("Reranking") : m.search ? t("Search") : undefined);

type Agent = { id: string; endpoint?: string | null; uses_default?: boolean };

export function ProvidersBoard({ open, read: r, agents, onChanged, onSignedOut }: { open?: string; read: SetupsRead; agents?: Agent[]; onChanged: () => void; onSignedOut?: () => void }) {
  const spec = isSetup(open) && SPECS[open].where === "ai" ? SPECS[open] : undefined;
  // `provider:<model>` opens the provider one of its models is from, and so does an older link to a model.
  const named = open?.match(/^(?:provider|model):(.+)$/)?.[1];
  const managed = named ? r.connections.find((c) => c.models.includes(named)) : undefined;
  const mine = [...new Set(r.local.models.filter((m) => m.there).map((m) => jobName(m.job)))].join(" · ");
  // One that's connected is its own tile, first. Any other API, and Azure's deployments, can be connected again.
  const again = ["other", "azure"];
  const rest = PROVIDER_TILES.filter((id) => again.includes(id) || !r.connections.some((c) => c.provider === id));
  const job = open?.match(/^job:(.+)$/)?.[1];
  return (
    <div data-loaded>
      <section className="ui-section setup-section" aria-label={t("Providers")}>
        <div className="setup-board" aria-label={t("Providers")}>
          {r.connections.map((c) => (
            <button key={c.id} type="button" className="bento-tile setup-tile" data-provider={c.id} data-on="" aria-label={t(c.name)} onClick={() => navigate(pathFor("ai", `provider:${c.id}`))}>
              <Mark spec={specOf(c)} />
              {!c.keyless && !c.key ? <span className="setup-flag"><span className="tag decide">{t("Key missing")}</span></span> : <span className="bento-on">{t("Connected")}</span>}
              <span className="setup-tile-text">
                <span className="bento-name">{t(c.name)}</span>
                <span className="meta truncate">{c.models.map((m) => shortModel(r.models.find((x) => x.name === m)?.model ?? m)).join(" · ")}</span>
              </span>
            </button>
          ))}
          <button type="button" className="bento-tile setup-tile" data-machine data-on={mine ? "" : undefined} aria-label={nameOf(HERE)} onClick={() => navigate(pathFor("ai", "machine"))}>
            <Mark spec={HERE} />
            <span className="setup-tile-text">
              <span className="bento-name">{nameOf(HERE)}</span>
              <span className="meta truncate">{mine || t("No models yet")}</span>
            </span>
          </button>
          {rest.map((id) => <Tile key={id} spec={SPECS[id]} where="ai" />)}
        </div>
      </section>
      <Jobs read={r} agents={agents ?? []} open={job} onChanged={onChanged} />
      {open === "machine" ? <MachineSheet read={r} /> : null}
      {spec ? <SetupSheet key={spec.id} spec={spec} read={r} onChanged={onChanged} onSignedOut={onSignedOut} /> : null}
      {managed ? <ProviderSheet key={managed.host + managed.provider} c={managed} read={r} onChanged={onChanged} /> : null}
    </div>
  );
}

/** A model a job can be given: `value` as it's assigned, its name, whose it is and the mark it goes under. */
type Pick = { value: string; name: string; from?: string; spec?: Spec };

/** Which model does each job, a tile each, and the open one's sheet. */
function Jobs({ read, agents, open, onChanged }: { read: SetupsRead; agents: Agent[]; open?: string; onChanged: () => void }) {
  const local = read.local;
  const connection = (name: string) => read.connections.find((c) => c.models.includes(name));
  const ofModel = (m: ModelRow): Pick => {
    const c = connection(m.name);
    return { value: m.name, name: shortModel(m.model), from: c ? t(c.name) : undefined, spec: c ? specOf(c) : SPECS.other };
  };
  const here = (name: string, there: boolean): Pick => ({ value: `local:${name}`, name, from: there ? nameOf(HERE) : t("Not installed"), spec: HERE });
  /** What the job's own choice says: a model, one on this machine, `off`, or empty for what Sepia falls back to. */
  const chosen = (job: string): string => {
    const mine = LOCAL_JOBS.find((x) => x === job);
    const use = mine && local[mine];
    return read.defaults[job] ?? (use?.chosen ? (use.model ? `local:${use.model}` : "off") : "");
  };
  /** What does the job when nothing's chosen for it. */
  const fallback = (job: string): Pick => {
    if (job === "documents") return { ...shown("modelling"), value: "", from: t("Same as drafting") };
    const own = local.models.find((m) => m.job === job && m.there);
    if (own) return { value: "", name: own.name, from: t("Sepia's own"), spec: HERE };
    return { value: "", name: LOCAL_JOBS.some((x) => x === job) ? t("Not installed") : t("None") };
  };
  const choices = (job: string): Pick[] => {
    const does = (m: ModelRow) => (job === "embeddings" ? m.search : job === "reranking" ? m.rerank : job !== "scans" && m.chat);
    const now = chosen(job);
    // The one Sepia picks by itself is the first choice already.
    const own = local.models.find((m) => m.job === job && m.there)?.name;
    const mine = local.models.filter((m) => m.job === job && (now === `local:${m.name}` || (m.there && m.name !== own))).map((m) => here(m.name, m.there));
    // One that was chosen stays chosen when its files are gone, and says so.
    const gone = now.startsWith("local:") && !mine.some((m) => m.value === now) ? [here(now.slice("local:".length), false)] : [];
    return [
      fallback(job),
      ...gone,
      ...mine,
      ...read.models.filter((m) => m.name === now || does(m)).map(ofModel),
      ...(job === "reranking" || job === "scans" ? [{ value: "off", name: t("Off") }] : []),
    ];
  };
  /** The model that does the job now, as its tile shows it. */
  const shown = (job: string): Pick => choices(job).find((c) => c.value === chosen(job)) ?? fallback(job);
  // Until a provider's connected, only what this machine does has anything to choose.
  const jobs = JOBS.filter(([job]) => read.connections.length || LOCAL_JOBS.some((x) => x === job));
  const at = jobs.find(([job]) => job === open);
  return (
    <Section title={t("Used for")} className="setup-section">
      <div className="setup-board" aria-label={t("Used for")}>
        {jobs.map(([job, label]) => {
          const now = shown(job);
          return (
            <button key={job} type="button" className="bento-tile setup-tile" data-job={job} aria-label={t("Model for {job}", { job: t(label) })} onClick={() => navigate(pathFor("ai", `job:${job}`))}>
              {now.spec ? <Mark spec={now.spec} /> : <span className="glyph none" aria-hidden="true" />}
              <span className="setup-tile-text">
                <span className="bento-name">{t(label)}</span>
                <span className="meta truncate">{now.name}</span>
              </span>
            </button>
          );
        })}
      </div>
      {at ? <JobSheet key={at[0]} job={at[0]} label={t(at[1])} now={shown(at[0])} choices={choices(at[0])} agents={at[0] === "agents" ? agents : []} models={read.models.filter((m) => m.chat).map(ofModel)} reads={at[0] === "reranking" && shown("reranking").value !== "off" ? local.reads : undefined} onChanged={onChanged} /> : null}
    </Section>
  );
}

/** A job's sheet: the models that can do it, one of them chosen. Reranking's says how much it reads, and Agents' has
 * each agent under it, with the one it uses instead where it has one. */
function JobSheet({ job, label, now, choices, agents, models, reads, onChanged }: { job: string; label: string; now: Pick; choices: Pick[]; agents: Agent[]; models: Pick[]; reads?: number; onChanged: () => void }) {
  const { busy, problem, attempt } = useTry();
  const toast = useToast();
  const act = (call: () => Promise<unknown>, said?: string) =>
    attempt(async () => {
      await call();
      if (said) toast({ text: said });
      onChanged();
    });
  const assign = (to: string, id: string) =>
    act(() => settingsApi.change(id ? { do: "assign", id, job: to } : { do: "unassign", job: to }), to === "embeddings" ? t("Search is being rebuilt. Until then, some is found by its words only.") : undefined);
  return (
    <Frame spec={now.spec} where="ai" label={label}>
      <h2 className="h2 connect-title">{label}</h2>
      <ChoiceRows
        label={t("Model for {job}", { job: label })}
        value={now.value}
        disabled={busy}
        choices={choices.map((c) => ({ value: c.value, name: c.name, from: c.from, mark: c.spec ? <Mark spec={c.spec} /> : <span className="glyph none" aria-hidden="true" /> }))}
        onChange={(value) => void assign(job, value)}
      />
      {reads === undefined ? null : (
        <div className="connect-part">
          <Field label={t("Passages it reads")}>
            <Select disabled={busy} value={String(reads)} onChange={(n) => void act(() => settingsApi.change({ do: "set_reads", reads: Number(n) }))} options={[...new Set([5, 10, 20, 30, 50, reads])].sort((a, b) => a - b).map((n) => ({ value: String(n), label: t("Top {n}", { n }) }))} />
          </Field>
        </div>
      )}
      {agents.length ? (
        <div className="connect-part">
          <p className="connect-part-title">{t("Each agent")}</p>
          <div className="card rows">
            {agents.map((a) => (
              <div key={a.id} className="row job-agent" data-job={`agent:${a.id}`}>
                <span className="grow row-title truncate">{a.id}</span>
                <Select
                  aria-label={t("Model for {job}", { job: a.id })}
                  disabled={busy}
                  value={a.uses_default ? "" : a.endpoint ?? ""}
                  onChange={(id) => void assign(`agent:${a.id}`, id)}
                  options={[{ value: "", label: t("Same as the rest") }, ...models.map((m) => ({ value: m.value, label: m.name }))]}
                />
              </div>
            ))}
          </div>
        </div>
      ) : null}
      {problem ? <p className="problem mt-4" role="alert">{problem}</p> : null}
    </Frame>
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
  const { busy, problem, attempt } = useTry();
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

  const act = (call: () => Promise<unknown>, said?: string, after?: () => void) =>
    attempt(async () => {
      await call();
      if (said) toast({ text: said });
      after?.();
      onChanged();
    });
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
          <div className="mt-3">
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
          <form className="setup-copy mt-3" onSubmit={(event) => { event.preventDefault(); void add(typed.trim()).then(() => setTyped("")); }}>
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
      {problem ? <p className="problem mt-4" role="alert">{problem}</p> : null}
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
