// Agents' models, in Build: every model and the job each does, training one on the firm's own work, and how well each
// answers. For whoever manages the model.

import { useState } from "react";
import { IconCpu } from "@tabler/icons-react";
import { agents, evals, setups, studio, type EvalSummary, type Me, type StudioOverview } from "../api";
import { Loading } from "../components/Loading";
import { useLoad } from "../load";
import { Link, useSearch } from "../router";
import { Button, Section } from "../ui";
import { BuildShell, Restricted } from "../components/BuildTabs";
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
  const evalsRead = useLoad<{ evals: EvalSummary[]; total: number }>(
    { key: "evals list", load: () => evals.list().catch(() => ({ evals: [], total: 0 })) },
    [],
    onSignedOut,
  );
  const agentsRead = useLoad<{ agents: { id: string; endpoint?: string | null; uses_default?: boolean }[] }>({ key: "agents list", load: () => agents.list().catch(() => ({ agents: [] })) }, []);
  const studioRead = useLoad<StudioOverview | undefined>(
    { key: "studio overview", load: () => studio.overview().catch(() => undefined) },
    [],
    onSignedOut,
  );

  if (!me.may_manage) return <Restricted needs="model" />;

  // One for search or reranking doesn't answer, so there's nothing to evaluate.
  const endpoints = (setupsRead.data?.models ?? []).filter((m) => m.chat).map((m) => ({
    name: m.name,
    model: m.model,
    sees: m.sees,
  }));
  const s = studioRead.data;
  const actions =
    view === "models" ? (
      <Link className="btn small" href="/settings?tab=spend">{t("Spend")}</Link>
    ) : view === "training" ? (
      <Button size="s" variant="primary" icon={<IconCpu size={14} aria-hidden="true" />} disabled={!s?.datasets.length || !s.runners.length} onClick={() => setTraining(true)}>
        {t("Start training")}
      </Button>
    ) : null;

  return (
    <BuildShell at="agents" view={view} loaded={Boolean(setupsRead.data)} actions={actions}>
      {setupsRead.problem ? <p className="problem mb-4" role="alert">{setupsRead.problem}</p> : null}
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
        <EvalsPanel bare endpoints={endpoints} data={evalsRead.data} reload={evalsRead.reload} onSignedOut={onSignedOut} />
      ) : s ? (
        <TrainingPanel data={s} onChanged={studioRead.reload} starting={training} onStarting={setTraining} />
      ) : studioRead.loading ? (
        <Loading as="rows" n={3} card />
      ) : null}
    </BuildShell>
  );
}
