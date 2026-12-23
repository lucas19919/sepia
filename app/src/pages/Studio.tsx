// Build -> Studio: unified single-focus view with clean Sources-style pill bar
// (Datasets, Training, Models, Evaluations) and one primary action in the page header.

import { useState } from "react";
import { IconCpu, IconDatabaseExport, IconPlus } from "@tabler/icons-react";
import { evals, setups, studio, type EvalSummary, type Me, type StudioOverview } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { Button } from "../ui";
import { BuildShell, Restricted } from "../components/BuildTabs";
import { EvalsPanel } from "../components/EvalsPanel";
import { StudioPanel, type StudioView } from "../components/StudioPanel";
import type { SetupsRead } from "../components/SetupSpecs";
import { t } from "../i18n";

type StudioTab = StudioView | "evals";

export function StudioPage({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const [tab, setTab] = useState<StudioTab>("datasets");
  const [signal, setSignal] = useState<{ kind: "freeze" | "server" | "train"; n: number }>({ kind: "freeze", n: 0 });
  const setupsRead = useLoad<SetupsRead>(() => setups.read(), [], onSignedOut);
  const evalsRead = useLoad<{ evals: EvalSummary[]; total: number }>(
    { key: "evals list", load: () => evals.list().catch(() => ({ evals: [], total: 0 })) },
    [],
    onSignedOut,
  );
  const studioRead = useLoad<StudioOverview | undefined>(
    { key: "studio overview", load: () => studio.overview().catch(() => undefined) },
    [],
    onSignedOut,
  );

  if (!me.may_manage) return <Restricted needs="model" />;

  const endpoints = (setupsRead.data?.models ?? []).map((m) => ({
    name: m.name,
    model: m.model,
    sees: m.sees,
  }));
  const s = studioRead.data;
  const fire = (kind: "freeze" | "server" | "train") => setSignal((prev) => ({ kind, n: prev.n + 1 }));

  const pills: [StudioTab, string][] = [
    ["datasets", s?.datasets.length ? t("Datasets ({n})", { n: s.datasets.length }) : t("Datasets")],
    ["training", s?.jobs.length ? t("Training ({n})", { n: s.jobs.length }) : t("Training")],
    ["models", s?.models.length ? t("Models ({n})", { n: s.models.length }) : t("Models")],
    ["evals", endpoints.length ? t("Evaluations ({n})", { n: endpoints.length }) : t("Evaluations")],
  ];

  const actions = (
    <>
      <Link className="btn ghost small" href="/settings?tab=ai">{t("Providers & spend")}</Link>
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

      {tab === "evals" ? (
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
