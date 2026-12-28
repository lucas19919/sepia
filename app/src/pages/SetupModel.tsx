// Setup's step 3: pick a provider, give its key, and get a model for each
// job, each tried at once with a tiny request, and what they may read. A model is only added once it has answered: until
// then nothing is kept, and the key stays on this page. Once added, its key is sealed. From the key on, each view is one
// card headed by its provider, as signing in to a system is.

import { useEffect, useRef, useState, type FormEvent } from "react";
import { IconCheck, IconPlus, IconServer2, IconPlugConnected } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import { Refused, setup as setupApi, setups, type SetupRead } from "../api";
import { levelName } from "../format";
import { describe } from "../load";
import { k, t } from "../i18n";
import { Button, Field, Segmented, Select, TextInput } from "../ui";
import { type Added, Foot, Head, Problem, Tile } from "./SetupFrame";
import { shortModel } from "../components/SetupSpecs";

type Provider = {
  id: string;
  /** The setup in Agents' setups it's added through. */
  setup: string;
  name: string;
  line: string;
  logo?: string;
  /** Its API key: needed, may be left empty, or none. */
  key: "needed" | "optional" | "none";
  /** Where its API answers, when it's asked for, and what it starts as. */
  address?: string;
};

/** OpenCode's two plans, each an OpenAI-compatible API, added as Any other API (docs/shakedown.md). */
const OPENCODE: Record<"zen" | "go", string> = { zen: "https://opencode.ai/zen/v1", go: "https://opencode.ai/zen/go/v1" };

const PROVIDERS: Provider[] = [
  { id: "anthropic", setup: "anthropic", name: "Anthropic", line: "Claude", logo: "anthropic", key: "needed" },
  { id: "openai", setup: "openai", name: "OpenAI", line: "GPT", logo: "openai", key: "needed" },
  { id: "gemini", setup: "gemini", name: "Google", line: "Gemini", logo: "gemini", key: "needed" },
  { id: "opencode", setup: "other", name: "OpenCode", line: k("Zen and Go"), key: "needed" },
  { id: "local", setup: "ollama", name: k("On this server"), line: "Ollama, vLLM", logo: "ollama", key: "none", address: "http://localhost:11434" },
  { id: "other", setup: "other", name: k("Any other"), line: k("OpenAI-compatible"), key: "optional", address: "" },
];

type Job = "copilot" | "modelling" | "embeddings";

const JOBS: { id: Job; label: string }[] = [
  { id: "copilot", label: k("Answers and agents") },
  { id: "modelling", label: k("Drafting your model") },
  { id: "embeddings", label: k("Search") },
];

/** What the key's check found: the models for chat, those for search, and the one suggested for each job. */
type Checked = { line: string; chat: string[]; vectors: string[]; suggested: Partial<Record<Job, string>> };

/** How a model's tiny request went. */
type Trial = { state: "trying" } | { state: "works"; seconds: number } | { state: "failed"; why: string; said?: string };

type View = "pick" | "key" | "choose" | "added";

/** A chat model is tried once for both chat jobs; a search model on its own. */
const trialOf = (job: Job, model: string) => `${job === "embeddings" ? "vectors" : "chat"}:${model}`;

const FORM = "setup-model-key";

/** Step 3: models, optional. */
export function ModelsStep({ read, added, onAdded, onBack, onNext, onLater }: { read: SetupRead; added: Added[]; onAdded: (added: Added[]) => void; onBack: () => void; onNext: () => void; onLater: () => void }) {
  const [view, setView] = useState<View>(added.length ? "added" : "pick");
  const [picked, setPicked] = useState(PROVIDERS[0].id);
  const [key, setKey] = useState("");
  const [address, setAddress] = useState("");
  const [plan, setPlan] = useState<"zen" | "go">("go");
  const [checked, setChecked] = useState<Checked>();
  const [refused, setRefused] = useState<{ line: string; said?: string }>();
  const [picks, setPicks] = useState<Record<Job, string>>({ copilot: "", modelling: "", embeddings: "" });
  const [trials, setTrials] = useState<Record<string, Trial>>({});
  const [sees, setSees] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const trying = useRef(new Set<string>());
  // Which check the tries belong to, so one still going when the key is checked again is dropped.
  const round = useRef(0);
  const provider = PROVIDERS.find((p) => p.id === picked)!;
  const where = provider.id === "opencode" ? OPENCODE[plan] : address.trim() || provider.address;
  // Any other API is known by its host once it's given.
  const host = URL.canParse(where ?? "") ? new URL(where!).hostname : "";
  const who = provider.id === "opencode" ? `OpenCode ${plan === "go" ? "Go" : "Zen"}` : provider.id === "other" && host ? host : t(provider.name);
  const fields = { ...(provider.key !== "none" && key ? { key } : {}), ...(provider.address !== undefined || provider.id === "opencode" ? { address: where } : {}) };
  const cantSeal = provider.key === "needed" && !read.sealing;
  const ready = !cantSeal && (provider.key !== "needed" || key.trim()) && (provider.address === undefined || where);

  // What the models may read: a level, or everything, which is the top level with every compartment.
  const levels = read.levels;
  const top = levels[levels.length - 1];
  const EVERYTHING = "\u0000everything";
  const readOptions = [
    ...levels.map((l) => ({ value: l, label: !read.compartments.length && l === top ? t("Everything") : t("Up to {level}", { level: levelName(l) }) })),
    ...(read.compartments.length ? [{ value: EVERYTHING, label: t("Everything") }] : []),
  ];
  const firstSees = levels.includes("internal") ? "internal" : (levels[1] ?? levels[0] ?? "");
  const ceiling = (v: string) => (v === EVERYTHING ? { level: top, compartments: read.compartments } : { level: v, compartments: [] });

  const forget = () => {
    setChecked(undefined);
    setRefused(undefined);
    setTrials({});
    trying.current.clear();
    round.current += 1;
  };
  const pick = (id: string) => {
    if (id !== picked) {
      setKey("");
      setAddress("");
      forget();
    }
    setPicked(id);
    setView("key");
  };

  // Lists the provider's models with the key, and picks the suggested one for each job.
  const check = (event?: FormEvent) => {
    event?.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    forget();
    setups.change({ do: "check", setup: provider.setup, fields })
      .then((found: Checked) => {
        const first = (job: Job, list: string[]) => found.suggested?.[job] ?? list[0] ?? "";
        setChecked(found);
        setPicks({ copilot: first("copilot", found.chat), modelling: first("modelling", found.chat), embeddings: first("embeddings", found.vectors) });
        setView("choose");
      })
      .catch((error) => setRefused({ line: describe(error), said: error instanceof Refused ? error.said : undefined }))
      .finally(() => setBusy(false));
  };

  // Each chosen model is tried at once, once.
  useEffect(() => {
    if (view !== "choose") return;
    for (const job of JOBS) {
      const model = picks[job.id];
      const at = trialOf(job.id, model);
      if (!model || trials[at] || trying.current.has(at)) continue;
      const now = round.current;
      trying.current.add(at);
      setTrials((was) => ({ ...was, [at]: { state: "trying" } }));
      setups.change({ do: "try_model", setup: provider.setup, fields, choices: { model, job: job.id } })
        .then((r: { works: boolean; seconds?: number; why?: string; said?: string }) =>
          r.works ? ({ state: "works", seconds: r.seconds ?? 0 } as Trial) : ({ state: "failed", why: r.why ?? "", said: r.said } as Trial),
        )
        .catch((error): Trial => ({ state: "failed", why: describe(error), said: error instanceof Refused ? error.said : undefined }))
        .then((trial) => {
          if (round.current !== now) return;
          trying.current.delete(at);
          setTrials((was) => ({ ...was, [at]: trial }));
        });
    }
  }, [view, picks, trials]); // eslint-disable-line react-hooks/exhaustive-deps

  const retry = (at: string) =>
    setTrials((now) => {
      const { [at]: _, ...rest } = now;
      return rest;
    });

  // The models that answered, once each, with the jobs each was picked for.
  const working = new Map<string, Job[]>();
  for (const job of JOBS) {
    const model = picks[job.id];
    if (model && trials[trialOf(job.id, model)]?.state === "works") working.set(model, [...(working.get(model) ?? []), job.id]);
  }
  const jobsLine = (jobs: string[]) => jobs.map((j) => t(JOBS.find((x) => x.id === j)?.label ?? j)).join(" · ");

  // Adds each model that answered with its jobs and what it may read, which seals the key, then goes on.
  const add = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      const made: Added[] = [];
      for (const [model, jobs] of working) {
        const r = (await setups.change({ do: "add_model", setup: provider.setup, fields, choices: { model, jobs, ceiling: ceiling(sees ?? firstSees) } })) as { added: string };
        made.push({ name: r.added, model, jobs });
      }
      // What was pasted is sealed in Sepia now, so the page lets go of it.
      setKey("");
      forget();
      const all = [...added.filter((a) => !made.some((m) => m.name === a.name)), ...made];
      onAdded(all);
      await finish(all);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  // The model drafting the workspace's model and apps: the one picked for it, else the first; with none, the step is
  // done without one.
  const finish = async (all: Added[]) => {
    const endpoint = all.find((a) => a.jobs?.includes("modelling"))?.name ?? (read.modelling && all.some((a) => a.name === read.modelling) ? read.modelling : all[0]?.name);
    await setupApi.change({ do: "model", ...(endpoint ? { endpoint } : {}) });
    onNext();
  };
  const go = (work: () => Promise<void>) => {
    setBusy(true);
    setProblem(undefined);
    work()
      .catch((error) => setProblem(describe(error)))
      .finally(() => setBusy(false));
  };
  const remove = (name: string) =>
    go(async () => {
      await setups.change({ do: "remove_model", name });
      const left = added.filter((a) => a.name !== name);
      onAdded(left);
      if (!left.length) setView("pick");
    });

  const back = { pick: onBack, key: () => setView("pick"), choose: () => setView("key"), added: onBack }[view];
  const head = (
    <div className="wizard-card-head">
      {provider.logo ? <Logo name={provider.logo} /> : <span className="glyph">{provider.id === "opencode" ? <IconPlugConnected size={20} aria-hidden="true" /> : <IconServer2 size={20} aria-hidden="true" />}</span>}
      <b>{who}</b>
    </div>
  );

  let body;
  let next;
  if (view === "added") {
    body = (
      <div className="card wizard-sheets">
        <ul className="rows" aria-label={t("Models added")}>
          {added.map((a) => (
            <li key={a.name} className="row" data-added={a.name}>
              <span className="grow">
                <span className="row-title">{shortModel(a.model)}</span>
                {a.jobs?.length ? <span className="row-sub">{jobsLine(a.jobs)}</span> : null}
              </span>
              <Button variant="ghost" disabled={busy} onClick={() => remove(a.name)}>{t("Remove")}</Button>
            </li>
          ))}
        </ul>
        <div className="wizard-sheets-foot">
          <Button variant="ghost" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => setView("pick")}>{t("Add another")}</Button>
        </div>
      </div>
    );
    next = <Button variant="primary" disabled={busy} onClick={() => go(() => finish(added))}>{t("Continue")}</Button>;
  } else if (view === "pick") {
    body = (
      <div className="wizard-tiles" role="group" aria-label={t("Providers")}>
        {PROVIDERS.map((p, i) => (
          <Tile
            key={p.id}
            index={i}
            data={p.id}
            on={false}
            name={t(p.name)}
            line={t(p.line)}
            logo={p.logo}
            icon={p.id === "opencode" ? <IconPlugConnected size={20} aria-hidden="true" /> : <IconServer2 size={20} aria-hidden="true" />}
            onClick={() => pick(p.id)}
          />
        ))}
      </div>
    );
    next = <Button variant="primary" disabled>{t("Continue")}</Button>;
  } else if (view === "key") {
    body = (
      <div className="card wizard-card">
        {head}
        <form id={FORM} className="ui-form" onSubmit={check} autoComplete="off" data-provider={provider.id}>
          {provider.id === "opencode" ? (
            <Field label={t("Plan")}>
              <Segmented<"zen" | "go"> aria-label={t("Plan")} value={plan} onChange={(v) => { setPlan(v); forget(); }} options={[{ value: "zen", label: "Zen" }, { value: "go", label: "Go" }]} />
            </Field>
          ) : provider.address !== undefined ? (
            <Field label={t("Address")} error={provider.key === "none" ? refused?.line : undefined}>
              <TextInput autoFocus spellCheck={false} value={address} placeholder={provider.address || "https://…/v1"} onChange={(e) => { setAddress(e.target.value); forget(); }} />
            </Field>
          ) : null}
          {provider.key !== "none" ? (
            <Field label={provider.key === "optional" ? t("Key, if it needs one") : t("API key")} hint={cantSeal ? undefined : t("Sealed, and never shown again.")} error={refused?.line}>
              <TextInput type="password" autoFocus={provider.address === undefined} autoComplete="off" spellCheck={false} value={key} disabled={cantSeal} onChange={(e) => { setKey(e.target.value); setRefused(undefined); }} />
            </Field>
          ) : null}
          {refused?.said ? <Details said={refused.said} /> : null}
          {cantSeal ? <p className="small connect-env" data-sealing="off">{t("A key can't be sealed here yet: set SEPIA_SECRETS_KEY where Sepia runs to 64 hex digits, such as from openssl rand -hex 32, and restart Sepia.")}</p> : null}
        </form>
      </div>
    );
    next = (
      <Button variant="primary" type="submit" form={FORM} disabled={busy || !ready}>
        {busy ? t("Checking…") : provider.key === "none" ? t("Check") : t("Check key")}
      </Button>
    );
  } else if (view === "choose") {
    body = (
      <div className="card wizard-card">
        {head}
        <ul className="stack-3 firstrun-jobs">
          {JOBS.map((job) => {
            const list = job.id === "embeddings" ? checked?.vectors ?? [] : checked?.chat ?? [];
            const model = picks[job.id];
            const at = trialOf(job.id, model);
            const trial = model ? trials[at] : undefined;
            const suggested = checked?.suggested?.[job.id];
            const options = [
              ...list.map((m) => ({ value: m, label: m === suggested ? t("{model} · recommended", { model: shortModel(m) }) : shortModel(m) })),
              ...(job.id === "embeddings" ? [{ value: "", label: t("Sepia's own") }] : []),
            ];
            return (
              <li key={job.id} data-job={job.id} data-trial={trial?.state}>
                <span className="name">{t(job.label)}{trial ? <Mark trial={trial} /> : null}</span>
                {list.length ? (
                  <Select aria-label={t(job.label)} value={model} onChange={(m) => setPicks((now) => ({ ...now, [job.id]: m }))} options={options} />
                ) : (
                  <span className="meta none">{t("None from {provider}", { provider: who })}</span>
                )}
                {trial?.state === "failed" ? <Failed trial={trial} onRetry={() => retry(at)} /> : null}
              </li>
            );
          })}
          <li className="may-read">
            <span className="name">{t("May read")}</span>
            <Select aria-label={t("What they may read")} value={sees ?? firstSees} onChange={setSees} options={readOptions} />
          </li>
        </ul>
      </div>
    );
    // Each one picked has to have answered, or failed, first, so none is left out by going on early.
    const trying = JOBS.some((job) => picks[job.id] && (trials[trialOf(job.id, picks[job.id])]?.state ?? "trying") === "trying");
    next = <Button variant="primary" disabled={busy || trying || !working.size} onClick={() => void add()}>{t("Continue")}</Button>;
  }

  return (
    <>
      <Head title={view === "choose" ? t("Pick your models") : view === "added" ? t("Your AI models") : t("Connect AI models")} />
      {body}
      <Problem text={problem} />
      <Foot onBack={back} onSkip={view === "pick" || view === "key" ? onLater : undefined}>
        {next}
      </Foot>
    </>
  );
}

/** How a model's tiny request is going, beside its job: turning while it's tried, and a tick once it answered. */
function Mark({ trial }: { trial: Trial }) {
  if (trial.state === "trying") return <span className="spinner" role="status" aria-label={t("Trying it…")} />;
  if (trial.state === "works") return <IconCheck size={16} role="img" aria-label={t("Works")} />;
  return null;
}

/** Why a model wasn't added, with the provider's reply behind a click. */
function Failed({ trial, onRetry }: { trial: { why: string; said?: string }; onRetry: () => void }) {
  return (
    <>
      <span className="firstrun-st" role="alert">
        <span className="kind alert">{t("Not added")}</span>
        <span className="soft">
          {trial.why} {t("Pick another model, or")} <button type="button" className="link" onClick={onRetry}>{t("try again")}</button>.
        </span>
      </span>
      {trial.said ? <Details said={trial.said} /> : null}
    </>
  );
}

/** What the provider said, only when asked for. */
function Details({ said }: { said: string }) {
  return (
    <details className="firstrun-details">
      <summary>{t("Details")}</summary>
      <pre>{said}</pre>
    </details>
  );
}
