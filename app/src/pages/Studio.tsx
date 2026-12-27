// Build -> Studio: every model, and what goes into one of the firm's own, as a Sources-style pill bar (Models, Datasets,
// Training, Evaluations) and one primary action in the page header. Models is where each is added and given its job.

import { useState } from "react";
import { IconCpu, IconDatabaseExport, IconPlus } from "@tabler/icons-react";
import { agents, evals, setups, studio, type EvalSummary, type Me, type StudioOverview } from "../api";
import { useLoad } from "../load";
import { Link, useSearch } from "../router";
import { Button, Section } from "../ui";
import { BuildShell, Restricted } from "../components/BuildTabs";
import { EvalsPanel } from "../components/EvalsPanel";
import { ProvidersBoard } from "../components/Providers";
import { StudioPanel, type StudioView } from "../components/StudioPanel";
import type { SetupsRead } from "../components/SetupSpecs";
import { t } from "../i18n";
import { Unread } from "../components/Setups";

type StudioTab = StudioView | "evals";

export function StudioPage({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const [tab, setTab] = useState<StudioTab>("models");
  // A setup's sheet opens from the address.
  const open = useSearch().get("setup") ?? undefined;
  const [signal, setSignal] = useState<{ kind: "freeze" | "server" | "train"; n: number }>({ kind: "freeze", n: 0 });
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
  const fire = (kind: "freeze" | "server" | "train") => setSignal((prev) => ({ kind, n: prev.n + 1 }));

  const pills: [StudioTab, string][] = [
    ["models", t("Models")],
    ["datasets", s?.datasets.length ? t("Datasets ({n})", { n: s.datasets.length }) : t("Datasets")],
    ["training", s?.jobs.length ? t("Training ({n})", { n: s.jobs.length }) : t("Training")],
    ["evals", endpoints.length ? t("Evaluations ({n})", { n: endpoints.length }) : t("Evaluations")],
  ];

  const actions = (
    <>
      {tab === "models" ? <Link className="btn small" href="/settings?tab=spend">{t("Spend")}</Link> : null}
      {tab === "datasets" ? (
        <Button size="s" variant="primary" onClick={() => fire("freeze")}>
          <IconDatabaseExport size={14} aria-hidden="true" /> {t("Freeze dataset")}
        </Button>
      ) : null}
      {tab === "training" ? (
        <>
          <Button size="s" onClick={() => fire("server")}>
            <IconPlus size={14} aria-hidden="true" /> {t("Add server")}
          </Button>
          <Button
            size="s"
            variant="primary"
            disabled={!s || s.datasets.length === 0 || s.runners.length === 0}
            onClick={() => fire("train")}
          >
            <IconCpu size={14} aria-hidden="true" /> {t("Start training")}
          </Button>
        </>
      ) : null}
    </>
  );

  return (
    <BuildShell at="studio" title={t("Studio")} loaded={Boolean(setupsRead.data)} actions={actions}>
      {setupsRead.problem ? (
        <p className="problem mb-4" role="alert">
          {setupsRead.problem}
        </p>
      ) : null}

      <div className="connect-filter">
        <div className="connect-chips" role="group" aria-label={t("Studio views")}>
          {pills.map(([id, text]) => (
            <button
              key={id}
              type="button"
              className={`connect-chip${tab === id ? " on" : ""}`}
              aria-pressed={tab === id}
              onClick={() => setTab(id)}
            >
              {text}
            </button>
          ))}
        </div>
      </div>

      {tab === "models" ? (
        <div key="models" className="page-enter">
          {setupsRead.data ? <ProvidersBoard open={open} read={setupsRead.data} agents={agentsRead.data?.agents} onChanged={() => { setupsRead.reload(); agentsRead.reload(); evalsRead.reload(); }} onSignedOut={onSignedOut} /> : <Unread problem={setupsRead.problem} />}
          {s?.models.length ? (
            <Section title={t("Fine-tuned")} className="setup-section">
              <StudioPanel controlledView="models" data={s} reload={studioRead.reload} onModelsChanged={setupsRead.reload} onSignedOut={onSignedOut} />
            </Section>
          ) : null}
        </div>
      ) : tab === "evals" ? (
        <div key="evals" className="page-enter">
          <EvalsPanel
            bare
            endpoints={endpoints}
            data={evalsRead.data}
            reload={evalsRead.reload}
            onSignedOut={onSignedOut}
          />
        </div>
      ) : (
        <StudioPanel
          controlledView={tab}
          actionSignal={signal}
          data={studioRead.data}
          reload={studioRead.reload}
          onModelsChanged={() => {
            setupsRead.reload();
            evalsRead.reload();
          }}
          onSignedOut={onSignedOut}
        />
      )}
    </BuildShell>
  );
}
