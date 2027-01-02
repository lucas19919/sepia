// Setup's AI: pick whose it is and paste its key. Sepia picks the models for each job, and keeps one only once it has
// answered a tiny request. Until then the key stays on this page. Once kept, it's sealed.

import { useState } from "react";
import { IconDots } from "@tabler/icons-react";
import { Refused, setup as setupApi, setups, type SetupRead } from "../api";
import { shortModel } from "../format";
import { describe } from "../load";
import { k, t } from "../i18n";
import { Field, LinkButton, Problem, Select, TextInput } from "../ui";
import { Line, Panel, Tile } from "./SetupFrame";

/** Whose AI it is, by the setup in Agents it's added through: where its key is made, or where a server answers. */
type Provider = { id: string; name: string; logo?: string; keys?: string; address?: string };

const PROVIDERS: Provider[] = [
  { id: "anthropic", name: "Claude", logo: "anthropic", keys: "https://console.anthropic.com/settings/keys" },
  { id: "openai", name: "GPT", logo: "openai", keys: "https://platform.openai.com/api-keys" },
  { id: "gemini", name: "Gemini", logo: "gemini", keys: "https://aistudio.google.com/apikey" },
  { id: "mistral", name: "Mistral", logo: "mistral", keys: "https://console.mistral.ai/api-keys" },
  { id: "ollama", name: k("Own server"), logo: "ollama", address: "http://localhost:11434" },
  // Any other API that speaks OpenAI's language, by its address.
  { id: "other", name: k("Other"), address: "" },
];

type Job = "copilot" | "modelling" | "embeddings";
/** What the key's check found: the models for chat, those for search, and the one suggested for each job. */
type Checked = { chat: string[]; vectors: string[]; suggested?: Partial<Record<Job, string>> };
type Trial = { works: boolean; why?: string; said?: string };

export function ModelStep({ read, onNext, onLater }: { read: SetupRead; onNext: () => void; onLater: () => void }) {
  const [provider, setProvider] = useState(PROVIDERS[0]);
  const [key, setKey] = useState("");
  const [address, setAddress] = useState("");
  // The provider's own list, once the models Sepia picked didn't answer, to pick one by hand.
  const [listed, setListed] = useState<string[]>();
  const [model, setModel] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<{ line: string; said?: string }>();
  const [again, setAgain] = useState(!read.models.length);

  const other = provider.id === "other";
  const local = provider.address !== undefined && !other;
  const sealed = read.sealing || local || (other && !key.trim());
  const where = address.trim() || provider.address;
  const sees = read.levels.includes("internal") ? "internal" : (read.levels[1] ?? read.levels[0] ?? "");

  const pick = (p: Provider) => {
    setProvider(p);
    setKey("");
    setAddress("");
    setListed(undefined);
    setModel("");
    setProblem(undefined);
  };

  const connect = async () => {
    setBusy(true);
    setProblem(undefined);
    const body = { setup: provider.id, fields: { ...(key.trim() ? { key: key.trim() } : {}), ...(where !== undefined ? { address: where } : {}) } };
    try {
      const found = (await setups.change({ do: "check", ...body })) as Checked;
      const chat = model || found.suggested?.copilot || found.chat[0];
      const drafts = model || found.suggested?.modelling || chat;
      const search = found.suggested?.embeddings ?? found.vectors[0];
      const tries = new Map<string, Trial>();
      const attempt = async (name: string | undefined, job: Job) => {
        if (name) tries.set(name, (await setups.change({ do: "try_model", ...body, choices: { model: name, job } })) as Trial);
      };
      await Promise.all([attempt(chat, "copilot"), drafts === chat ? undefined : attempt(drafts, "modelling"), attempt(search, "embeddings")]);
      const works = (name?: string) => Boolean(name && tries.get(name)?.works);
      // One that answers does both jobs when the other doesn't.
      const answers = works(chat) ? chat : works(drafts) ? drafts : undefined;
      if (!answers) {
        const why = chat ? tries.get(chat) : undefined;
        setListed(found.chat);
        setModel(chat ?? "");
        setProblem({ line: why?.why ?? t("It has no model that can answer. Try another provider."), said: why?.said });
        return;
      }
      const jobs = new Map<string, Job[]>([[answers, ["copilot"]]]);
      const modelling = works(drafts) ? drafts : answers;
      jobs.set(modelling, [...(jobs.get(modelling) ?? []), "modelling"]);
      if (search && works(search)) jobs.set(search, [...(jobs.get(search) ?? []), "embeddings"]);
      let endpoint = "";
      for (const [name, its] of jobs) {
        const made = (await setups.change({ do: "add_model", ...body, choices: { model: name, jobs: its, ceiling: { level: sees, compartments: [] } } })) as { added: string };
        if (its.includes("modelling")) endpoint = made.added;
      }
      // What was pasted is sealed in Sepia now, so the page lets go of it.
      setKey("");
      await setupApi.change({ do: "model", endpoint });
      onNext();
    } catch (error) {
      setProblem({ line: describe(error), said: error instanceof Refused ? error.said : undefined });
    } finally {
      setBusy(false);
    }
  };
  const keep = async () => {
    setBusy(true);
    try {
      await setupApi.change({ do: "model", endpoint: read.modelling ?? read.models[0].name });
      onNext();
    } catch (error) {
      setProblem({ line: describe(error) });
    } finally {
      setBusy(false);
    }
  };

  const title = t("Your AI");
  const line = t("It reads your files and answers your questions.");
  if (!again) {
    return (
      <Panel at="model" title={title} line={line} busy={busy && t("Saving…")} onGo={() => void keep()}>
        <Line>{t("Connected: {names}", { names: [...new Set(read.models.map((m) => shortModel(m.model)))].join(", ") })}</Line>
        <Problem>{problem?.line}</Problem>
        <p className="ui-hint"><LinkButton onClick={() => setAgain(true)}>{t("Use another")}</LinkButton></p>
      </Panel>
    );
  }
  const typed = other ? address.trim() : local || key.trim();
  return (
    <Panel at="model" title={title} line={line} busy={busy && t("Trying it")} ready={Boolean(typed) && sealed} onGo={() => void connect()} onLater={onLater}>
      <fieldset className="wizard-tiles" aria-label={t("Providers")}>
        {PROVIDERS.map((p, i) => <Tile key={p.id} index={i} data={p.id} on={p.id === provider.id} name={t(p.name)} logo={p.logo} icon={<IconDots size={24} aria-hidden="true" />} disabled={busy} onClick={() => pick(p)} />)}
      </fieldset>
      {local || other ? (
        <Field key={`${provider.id} at`} label={t("Address")} hint={local ? t("Usually {address}.", { address: provider.address! }) : undefined}>
          <TextInput autoFocus spellCheck={false} value={address} disabled={busy} onChange={(e) => setAddress(e.target.value)} />
        </Field>
      ) : null}
      {local ? null : (
        <Field
          key={provider.id}
          label={other ? t("API key") : t("{provider} key", { provider: provider.name })}
          hint={provider.keys ? <a href={provider.keys} target="_blank" rel="noreferrer noopener">{t("Get a key")}</a> : t("If it needs one.")}
        >
          <TextInput autoFocus={!other} type="password" autoComplete="off" value={key} disabled={busy} onChange={(e) => setKey(e.target.value)} />
        </Field>
      )}
      {listed?.length ? <Select aria-label={t("Model")} value={model} onChange={setModel} options={listed.map((m) => ({ value: m, label: shortModel(m) }))} /> : null}
      <Problem>{problem?.line}</Problem>
      {problem?.said ? (
        <details className="wizard-details">
          <summary>{t("Details")}</summary>
          <pre>{problem.said}</pre>
        </details>
      ) : null}
      {!read.sealing && !local ? (
        <p className="small connect-env" data-sealing="off">{t("A key can't be sealed here yet: set SEPIA_SECRETS_KEY where Sepia runs to 64 hex digits, such as from openssl rand -hex 32, and restart Sepia.")}</p>
      ) : null}
    </Panel>
  );
}
