// Agents' models, in Build: every model and the job each does, training one on the firm's own work, and how well each
// answers. For whoever manages the model.

import { useState } from "react";
import { IconCoins, IconCpu, IconDots, IconFlask } from "@tabler/icons-react";
import { agents, setups, type Me } from "../api";
import { Loading } from "../components/Loading";
import { useLoad } from "../load";
import { modelTests, trainingRead } from "../reads";
import { navigate, useSearch } from "../router";
import { Button, Menu, Problem, Section } from "../ui";
import { BuildShell, Restricted, viewPath } from "../components/BuildTabs";
import { EvalsPanel } from "../components/EvalsPanel";
import { ProvidersBoard } from "../components/Providers";
import { FineTuned, TrainingPanel } from "../components/Training";
import type { SetupsRead } from "../components/SetupSpecs";
import { t } from "../i18n";
import { Unread } from "../components/Setups";

export type AgentModelsView = "models" | "training" | "evals";

export function AgentModels({ me, onSignedOut, view }: { me: Me; onSignedOut: () => void; view: AgentModelsView }) {
  // A setup's sheet opens from the address.
  const open = useSearch().get("setup") ?? undefined;
  const [training, setTraining] = useState(false);
  const setupsRead = useLoad<SetupsRead>(() => setups.read(), [], onSignedOut);
  const evalsRead = useLoad(modelTests, [], onSignedOut);
  const agentsRead = useLoad<{ agents: { id: string; endpoint?: string | null; uses_default?: boolean }[] }>({ key: "agents list", load: () => agents.list().catch(() => ({ agents: [] })) }, []);
  const studioRead = useLoad(trainingRead, [], onSignedOut);

  if (!me.may_manage) return <Restricted needs="model" />;

  // One for search or reranking doesn't answer, so there's nothing to evaluate.
  const endpoints = (setupsRead.data?.models ?? []).filter((m) => m.chat).map((m) => ({
    name: m.name,
    model: m.model,
  }));
  const s = studioRead.data;
  const actions =
    view === "models" ? (
      <Menu
        label={t("More")}
        items={[
          { label: t("Spend"), icon: <IconCoins size={16} />, onSelect: () => navigate("/settings?tab=spend") },
          ...(endpoints.length ? [{ label: t("Test the models"), icon: <IconFlask size={16} />, onSelect: () => navigate(viewPath("agents", "evals")) }] : []),
          ...(s ? [{ label: t("Train a model"), icon: <IconCpu size={16} />, onSelect: () => navigate(viewPath("agents", "training")) }] : []),
        ]}
        trigger={<Button icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} />}
      />
    ) : view === "training" ? (
      <Button size="s" variant="primary" icon={<IconCpu size={14} aria-hidden="true" />} disabled={!s?.datasets.length || !s.runners.length} onClick={() => setTraining(true)}>
        {t("Start training")}
      </Button>
    ) : null;

  return (
    <BuildShell at="agents" view={view} list={view === "evals"} loaded={Boolean(setupsRead.data)} actions={actions}>
      <Problem className="mb-4">{setupsRead.problem}</Problem>
      {view === "models" ? (
        <>
          {setupsRead.data ? <ProvidersBoard open={open} read={setupsRead.data} agents={agentsRead.data?.agents} onChanged={() => { setupsRead.reload(); agentsRead.reload(); evalsRead.reload(); }} onSignedOut={onSignedOut} /> : <Unread problem={setupsRead.problem} />}
          {s?.models.length ? (
            <Section title={t("Fine-tuned")}>
              <FineTuned models={s.models} onChanged={() => { studioRead.reload(); setupsRead.reload(); }} />
            </Section>
          ) : null}
        </>
      ) : view === "evals" ? (
        <EvalsPanel endpoints={endpoints} data={evalsRead.data} reload={evalsRead.reload} />
      ) : s ? (
        <TrainingPanel data={s} onChanged={studioRead.reload} starting={training} onStarting={setTraining} />
      ) : studioRead.loading ? (
        <Loading as="table" n={3} />
      ) : null}
    </BuildShell>
  );
}
