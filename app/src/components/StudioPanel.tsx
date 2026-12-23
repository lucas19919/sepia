// Fine-Tune Studio panel under Settings -> AI & Spend:
// Lets managers freeze clearance-checked datasets, register training servers, start and sync LoRA/DPO jobs,
// inspect registered fine-tuned models with their eval scores, promote with optional clearance-tiered routing,
// and roll back in one click.

import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  IconArrowBackUp,
  IconCpu,
  IconDatabaseExport,
  IconPlus,
  IconRefresh,
  IconRocket,
  IconServer,
  IconSparkles,
  IconTrash,
} from "@tabler/icons-react";
import { studio, type StudioModel, type StudioOverview } from "../api";
import { ago, levelName } from "../format";
import { describe, useLoad } from "../load";
import { t } from "../i18n";
import {
  Button,
  Checkbox,
  Dialog,
  Field,
  Section,
  Segmented,
  Select,
  TextInput,
  useToast,
} from "../ui";

export type StudioView = "datasets" | "training" | "models";

const levelLabel = (l?: string | null): string => levelName(l) || t("Public");

function toggled(list: string[], item: string): string[] {
  return list.includes(item) ? list.filter((x) => x !== item) : [...list, item];
}

export function StudioPanel({
  data,
  reload,
  onModelsChanged,
  onSignedOut,
  controlledView,
  actionSignal,
}: {
  data?: StudioOverview;
  reload?: () => void;
  onModelsChanged?: () => void;
  onSignedOut?: () => void;
  controlledView?: StudioView;
  actionSignal?: { kind: "freeze" | "server" | "train"; n: number };
}) {
  const toast = useToast();
  const own = useLoad<StudioOverview>(
    () => (data ? Promise.resolve(data) : studio.overview()),
    [Boolean(data)],
    onSignedOut,
  );
  const s = data ?? own.data;
  const refresh = () => {
    (reload ?? own.reload)();
    onModelsChanged?.();
  };

  const [internalView, setInternalView] = useState<StudioView>("datasets");
  const view = controlledView ?? internalView;
  const setView = setInternalView;
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();

  // Dialog states
  const [freezeOpen, setFreezeOpen] = useState(false);
  const [dsName, setDsName] = useState("");
  const [dsJob, setDsJob] = useState("all");
  const [dsFormat, setDsFormat] = useState("sft");
  const [dsLevel, setDsLevel] = useState("");
  const [dsUnrated, setDsUnrated] = useState(false);

  const [serverOpen, setServerOpen] = useState(false);
  const [srvName, setSrvName] = useState("");
  const [srvUrl, setSrvUrl] = useState("");
  const [srvLocation, setSrvLocation] = useState("inside");
  const [srvLevel, setSrvLevel] = useState("");
  const [srvComps, setSrvComps] = useState<string[]>([]);
  const [srvKey, setSrvKey] = useState("");

  const [trainOpen, setTrainOpen] = useState(false);
  const [trainDataset, setTrainDataset] = useState("");
  const [trainServer, setTrainServer] = useState("");
  const [trainBase, setTrainBase] = useState("Qwen/Qwen2.5-7B-Instruct");
  const [trainMethod, setTrainMethod] = useState("lora");

  const [promoteTarget, setPromoteTarget] = useState<StudioModel>();
  const [promoteJob, setPromoteJob] = useState("copilot");
  const [promoteTiered, setPromoteTiered] = useState(true);

  const lastSignalRef = useRef(actionSignal?.n ?? 0);

  useEffect(() => {
    if (!actionSignal || actionSignal.n <= lastSignalRef.current) return;
    lastSignalRef.current = actionSignal.n;
    if (actionSignal.kind === "freeze") setFreezeOpen(true);
    if (actionSignal.kind === "server") setServerOpen(true);
    if (actionSignal.kind === "train") {
      if (!trainDataset && s?.datasets[0]) setTrainDataset(String(s.datasets[0].id));
      if (!trainServer && s?.runners[0]) setTrainServer(s.runners[0].name);
      setTrainOpen(true);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [actionSignal?.kind, actionSignal?.n]);

  if (!s) return null;

  const levels = s.levels ?? [];
  const compartments = s.compartments ?? [];

  const perform = async (call: () => Promise<unknown>, okText: string, onDone?: () => void) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await call();
      toast({ text: okText });
      onDone?.();
      refresh();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  const submitFreeze = (e: FormEvent) => {
    e.preventDefault();
    const body: Record<string, unknown> = {
      name: dsName.trim() || undefined,
      job: dsJob,
      format: dsFormat,
      include_unrated: dsUnrated,
    };
    if (dsLevel) body.level = dsLevel;
    void perform(
      () => studio.freezeDataset(body),
      t("Dataset frozen with clearance seal."),
      () => {
        setFreezeOpen(false);
        setDsName("");
      },
    );
  };

  const submitServer = (e: FormEvent) => {
    e.preventDefault();
    const body: Record<string, unknown> = {
      name: srvName.trim(),
      url: srvUrl.trim(),
      runs: srvLocation,
      highest_level: srvLevel || levels[0] || "internal",
      compartments: srvComps,
    };
    if (srvKey.trim()) body.api_key = srvKey.trim();
    void perform(
      () => studio.manageRunner(body),
      t("Added training server {name}.", { name: srvName.trim() }),
      () => {
        setServerOpen(false);
        setSrvName("");
        setSrvUrl("");
        setSrvKey("");
        setSrvComps([]);
      },
    );
  };

  const submitTrain = (e: FormEvent) => {
    e.preventDefault();
    const dsId = Number(trainDataset || s.datasets[0]?.id);
    const srv = trainServer || s.runners[0]?.name;
    if (!dsId || !srv || !trainBase.trim()) return;
    void perform(
      () =>
        studio.startJob({
          dataset_id: dsId,
          runner: srv,
          base_model: trainBase.trim(),
          method: trainMethod,
        }),
      t("Training job started."),
      () => setTrainOpen(false),
    );
  };

  const submitPromote = (e: FormEvent) => {
    e.preventDefault();
    if (!promoteTarget) return;
    void perform(
      () =>
        studio.promoteModel(promoteTarget.id, {
          job: promoteJob.trim() || "copilot",
          tiered: promoteTiered,
        }),
      t("Promoted {name}.", { name: promoteTarget.name }),
      () => setPromoteTarget(undefined),
    );
  };

  const content = (
    <>
      {problem ? (
        <p className="problem mb-3" role="alert">
          {problem}
        </p>
      ) : null}

      {view === "datasets" ? (
        <div key="datasets" className="page-enter">
          {s.datasets.length === 0 ? (
            <div className="card rows"><div className="row soft small">{t("No frozen datasets yet.")}</div></div>
          ) : (
            <div className="card rows setup-rows">
              {s.datasets.map((d) => (
                <div key={d.id} className="row setup-row" data-studio-dataset={d.id}>
                  <IconDatabaseExport size={16} aria-hidden="true" />
                  <span className="grow row-title">
                    {d.name}{" "}
                    <span className="quiet t-s">
                      · {d.format.toUpperCase()} · {t("{n} examples", { n: d.examples })}
                      {d.redacted_values ? ` · ${t("{n} redacted", { n: d.redacted_values })}` : ""}
                    </span>
                  </span>
                  <span className="badge">{levelLabel(d.trained_level)}</span>
                  <span className="meta">{d.sha256.slice(0, 10)}</span>
                  <span className="meta">{ago(d.created_at)}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      ) : null}

      {view === "training" ? (
        <div key="training" className="page-enter">
          {s.runners.length > 0 ? (
            <div className="card rows setup-rows mb-3">
              {s.runners.map((r) => (
                <div key={r.name} className="row setup-row" data-studio-server={r.name}>
                  <IconServer size={16} aria-hidden="true" />
                  <span className="grow row-title">
                    {r.name} <span className="quiet t-s">· {r.url}</span>
                  </span>
                  <span className="badge">{t("Up to {level}", { level: levelLabel(r.highest_level) })}</span>
                  <span className="meta">{r.runs === "inside" ? t("Inside network") : t("External")}</span>
                  <Button
                    variant="ghost"
                    size="s"
                    disabled={busy}
                    icon={<IconTrash size={14} />}
                    label={t("Remove {name}", { name: r.name })}
                    onClick={() =>
                      void perform(
                        () => studio.manageRunner({ do: "remove", name: r.name }),
                        t("Removed training server {name}.", { name: r.name }),
                      )
                    }
                  />
                </div>
              ))}
            </div>
          ) : (
            <div className="card rows"><div className="row soft small">{t("No training servers connected yet.")}</div></div>
          )}

          {s.jobs.length > 0 ? (
            <div className="card rows setup-rows">
              {s.jobs.map((j) => (
                <div key={j.id} className="row setup-row" data-studio-job={j.id}>
                  <IconCpu size={16} aria-hidden="true" />
                  <span className="grow row-title">
                    {j.base_model}{" "}
                    <span className="quiet t-s">
                      · {j.method.toUpperCase()} · {t("{dataset} on {runner}", { dataset: j.dataset_name, runner: j.runner_name })}
                    </span>
                  </span>
                  <span className={j.state === "failed" ? "badge decision-badge" : "badge"}>
                    {j.state} · {Math.round(j.progress * 100)}%
                  </span>
                  <Button
                    variant="ghost"
                    size="s"
                    disabled={busy}
                    aria-label={t("Refresh job {id}", { id: j.id })}
                    onClick={() =>
                      void perform(() => studio.syncJob(j.id), t("Synced training job #{id}.", { id: j.id }))
                    }
                  >
                    <IconRefresh size={14} aria-hidden="true" /> {t("Refresh")}
                  </Button>
                </div>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}

      {view === "models" ? (
        <div key="models" className="page-enter">
          {s.models.length === 0 ? (
            <div className="card rows"><div className="row soft small">{t("No fine-tuned models registered yet.")}</div></div>
          ) : (
            <div className="card rows setup-rows">
              {s.models.map((m) => {
                const ev = m.eval;
                const pct = ev ? Math.round(ev.pass_rate * 100) : null;
                return (
                  <div key={m.id} className="row setup-row" data-studio-model={m.id}>
                    <IconSparkles size={16} aria-hidden="true" />
                    <span className="grow row-title">
                      {m.name}{" "}
                      <span className="quiet t-s">
                        · {m.base_model}
                        {m.promoted_job ? ` · ${m.promoted_job}` : ""}
                      </span>
                    </span>
                    <span className="badge">{levelLabel(m.trained_level)}</span>
                    {ev ? (
                      <span className={ev.ok ? "badge" : "badge decision-badge"}>
                        {t("Eval {pct}% ({passed}/{total})", { pct: String(pct), passed: ev.passed, total: ev.total })}
                      </span>
                    ) : (
                      <span className="meta">{t("Not checked")}</span>
                    )}
                    <span className="meta">{m.state}</span>
                    {m.state !== "live" ? (
                      <Button
                        variant="ghost"
                        size="s"
                        disabled={busy}
                        aria-label={t("Promote {name}", { name: m.name })}
                        onClick={() => {
                          setPromoteTarget(m);
                          setPromoteJob(m.promoted_job || "copilot");
                        }}
                      >
                        <IconRocket size={14} aria-hidden="true" /> {t("Promote")}
                      </Button>
                    ) : (
                      <Button
                        variant="ghost"
                        size="s"
                        disabled={busy}
                        aria-label={t("Roll back {name}", { name: m.name })}
                        onClick={() =>
                          void perform(
                            () => studio.rollbackModel(m.id, { job: m.promoted_job || "copilot" }),
                            t("Rolled back {name}.", { name: m.name }),
                          )
                        }
                      >
                        <IconArrowBackUp size={14} aria-hidden="true" /> {t("Roll back")}
                      </Button>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      ) : null}

      <Dialog open={freezeOpen} onOpenChange={setFreezeOpen} title={t("Freeze dataset")}>
        <form className="ui-form" onSubmit={submitFreeze}>
          <Field label={t("Dataset name")}>
            <TextInput
              value={dsName}
              onChange={(e) => setDsName(e.target.value)}
              placeholder="procurement-sft-v1"
              autoFocus
            />
          </Field>
          <div className="ui-form-row">
            <Field label={t("Source")}>
              <Select
                value={dsJob}
                onChange={setDsJob}
                options={[
                  { value: "all", label: t("All jobs") },
                  { value: "copilot", label: t("Copilot") },
                  { value: "agent", label: t("Agents") },
                ]}
              />
            </Field>
            <Field label={t("Format")}>
              <Select
                value={dsFormat}
                onChange={setDsFormat}
                options={[
                  { value: "sft", label: t("SFT (chat traces)") },
                  { value: "dpo", label: t("DPO (preferences)") },
                ]}
              />
            </Field>
          </div>
          {levels.length > 0 ? (
            <Field label={t("Clearance cap")} hint={t("Leave blank to use your own clearance.")}>
              <Select
                value={dsLevel}
                onChange={setDsLevel}
                options={[
                  { value: "", label: t("My clearance") },
                  ...levels.map((l) => ({ value: l, label: levelLabel(l) })),
                ]}
              />
            </Field>
          ) : null}
          <Checkbox
            label={t("Include unrated answers without negative feedback")}
            checked={dsUnrated}
            onChange={setDsUnrated}
          />
          <div className="settings-end">
            <Button type="submit" variant="primary" disabled={busy}>
              {t("Freeze dataset")}
            </Button>
          </div>
        </form>
      </Dialog>

      <Dialog open={serverOpen} onOpenChange={setServerOpen} title={t("Add training server")}>
        <form className="ui-form" onSubmit={submitServer}>
          <div className="ui-form-row">
            <Field label={t("Name")}>
              <TextInput
                value={srvName}
                onChange={(e) => setSrvName(e.target.value)}
                placeholder="eu-gpu-1"
                autoFocus
              />
            </Field>
            <Field label={t("Hosted at")}>
              <Select
                value={srvLocation}
                onChange={setSrvLocation}
                options={[
                  { value: "inside", label: t("Inside network") },
                  { value: "external", label: t("External HTTPS") },
                ]}
              />
            </Field>
          </div>
          <Field label={t("Server address")}>
            <TextInput
              value={srvUrl}
              onChange={(e) => setSrvUrl(e.target.value)}
              placeholder="http://127.0.0.1:8090"
            />
          </Field>
          <Field label={t("Clearance ceiling")}>
            <Select
              value={srvLevel || levels[0] || "internal"}
              onChange={setSrvLevel}
              options={levels.map((l) => ({ value: l, label: levelLabel(l) }))}
            />
          </Field>
          {compartments.length > 0 ? (
            <div className="ui-field">
              <span className="ui-label">{t("Compartments it may receive")}</span>
              <div className="settings-compartments">
                {compartments.map((c) => (
                  <Checkbox
                    key={c}
                    label={c}
                    checked={srvComps.includes(c)}
                    onChange={() => setSrvComps((prev) => toggled(prev, c))}
                  />
                ))}
              </div>
            </div>
          ) : null}
          <Field
            label={t("API key (optional)")}
            hint={s.sealing ? t("Sealed once and never shown again.") : t("Set SEPIA_SECRETS_KEY to seal keys.")}
          >
            <TextInput
              type="password"
              value={srvKey}
              onChange={(e) => setSrvKey(e.target.value)}
              autoComplete="new-password"
            />
          </Field>
          <div className="settings-end">
            <Button type="submit" variant="primary" disabled={busy || !srvName.trim() || !srvUrl.trim()}>
              {t("Add server")}
            </Button>
          </div>
        </form>
      </Dialog>

      <Dialog open={trainOpen} onOpenChange={setTrainOpen} title={t("Start training")}>
        <form className="ui-form" onSubmit={submitTrain}>
          <Field label={t("Frozen dataset")}>
            <Select
              value={trainDataset}
              onChange={setTrainDataset}
              options={s.datasets.map((d) => ({
                value: String(d.id),
                label: `${d.name} (${d.examples} · ${levelLabel(d.trained_level)})`,
              }))}
            />
          </Field>
          <Field label={t("Training server")}>
            <Select
              value={trainServer}
              onChange={setTrainServer}
              options={s.runners.map((r) => ({
                value: r.name,
                label: `${r.name} (${t("up to {level}", { level: levelLabel(r.highest_level) })})`,
              }))}
            />
          </Field>
          <div className="ui-form-row">
            <Field label={t("Base model")}>
              <TextInput value={trainBase} onChange={(e) => setTrainBase(e.target.value)} />
            </Field>
            <Field label={t("Method")}>
              <Select
                value={trainMethod}
                onChange={setTrainMethod}
                options={[
                  { value: "lora", label: "LoRA (SFT)" },
                  { value: "dpo", label: t("DPO (preferences)") },
                ]}
              />
            </Field>
          </div>
          <div className="settings-end">
            <Button type="submit" variant="primary" disabled={busy || !trainBase.trim()}>
              {t("Start training")}
            </Button>
          </div>
        </form>
      </Dialog>

      <Dialog
        open={Boolean(promoteTarget)}
        onOpenChange={(open) => {
          if (!open) setPromoteTarget(undefined);
        }}
        title={promoteTarget ? t("Promote {name}", { name: promoteTarget.name }) : t("Promote model")}
      >
        <form className="ui-form" onSubmit={submitPromote}>
          <Field label={t("Assigned job")} hint={t("Use copilot, or agent:<id> for a specific agent.")}>
            <TextInput value={promoteJob} onChange={(e) => setPromoteJob(e.target.value)} autoFocus />
          </Field>
          <Checkbox
            label={t("Use clearance-tiered routing (auto-selects highest adapter each person clears)")}
            checked={promoteTiered}
            onChange={setPromoteTiered}
          />
          <div className="settings-end">
            <Button type="submit" variant="primary" disabled={busy || !promoteJob.trim()}>
              {t("Promote")}
            </Button>
          </div>
        </form>
      </Dialog>
    </>
  );

  if (controlledView) return content;

  return (
    <Section
      title={t("Fine-tune studio")}
      className="setup-section"
      actions={
        <div className="row-flex">
          <Segmented
            aria-label={t("Studio sections")}
            value={view}
            onChange={(v) => setView(v as StudioView)}
            options={[
              { value: "datasets", label: t("Datasets ({n})", { n: s.datasets.length }) },
              { value: "training", label: t("Training ({n})", { n: s.jobs.length }) },
              { value: "models", label: t("Models ({n})", { n: s.models.length }) },
            ]}
          />
          {view === "datasets" ? (
            <Button size="s" variant="primary" disabled={busy} onClick={() => setFreezeOpen(true)}>
              <IconDatabaseExport size={14} aria-hidden="true" /> {t("Freeze dataset")}
            </Button>
          ) : null}
          {view === "training" ? (
            <>
              <Button size="s" disabled={busy} onClick={() => setServerOpen(true)}>
                <IconPlus size={14} aria-hidden="true" /> {t("Add server")}
              </Button>
              <Button
                size="s"
                variant="primary"
                disabled={busy || s.datasets.length === 0 || s.runners.length === 0}
                onClick={() => {
                  if (!trainDataset && s.datasets[0]) setTrainDataset(String(s.datasets[0].id));
                  if (!trainServer && s.runners[0]) setTrainServer(s.runners[0].name);
                  setTrainOpen(true);
                }}
              >
                <IconCpu size={14} aria-hidden="true" /> {t("Start training")}
              </Button>
            </>
          ) : null}
        </div>
      }
    >
      {content}
    </Section>
  );
}
