// Training a model on the firm's own work, in Agents: datasets frozen from what was asked and answered, checked against
// clearances, the servers that train, and their jobs. Then the fine-tuned models, each promoted to a job or taken back.

import { useState, type FormEvent } from "react";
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
import { ago, formatNumber, label, levelName } from "../format";
import { useTry } from "../load";
import { t } from "../i18n";
import { RowsTable, type Col } from "./RowsTable";
import { Button, Checkbox, Dialog, Field, Problem, Section, Select, TextInput, useToast } from "../ui";
import { toggled } from "../values";

const levelLabel = (l?: string | null): string => levelName(l) || t("Public");

/** Runs a change, says it's done, and reads what changed. */
function usePerform(onChanged: () => void) {
  const toast = useToast();
  const { busy, problem, attempt } = useTry();
  const perform = (call: () => Promise<unknown>, okText: string, onDone?: () => void) =>
    attempt(async () => {
      await call();
      toast({ text: okText });
      onDone?.();
      onChanged();
    });
  return { busy, problem, perform };
}

/** `starting` opens Start training, whose button is in the page's head. */
export function TrainingPanel({ data: s, onChanged, starting: trainOpen, onStarting: setTrainOpen }: { data: StudioOverview; onChanged: () => void; starting: boolean; onStarting: (open: boolean) => void }) {
  const { busy, problem, perform } = usePerform(onChanged);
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

  const [trainDataset, setTrainDataset] = useState("");
  const [trainServer, setTrainServer] = useState("");
  const [trainBase, setTrainBase] = useState("Qwen/Qwen2.5-7B-Instruct");
  const [trainMethod, setTrainMethod] = useState("lora");

  const levels = s.levels ?? [];
  const compartments = s.compartments ?? [];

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
      t("Training data collected."),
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

  const datasets: Col<StudioOverview["datasets"][number]>[] = [
    { key: "name", label: t("Name"), by: (d) => d.name, cell: (d) => <><IconDatabaseExport size={14} aria-hidden="true" />{d.name}</> },
    { key: "format", label: t("Format"), cell: (d) => d.format.toUpperCase() },
    { key: "level", label: t("Who can see it"), cell: (d) => levelLabel(d.trained_level) },
    { key: "at", label: t("Collected"), by: (d) => d.created_at, cell: (d) => ago(d.created_at) },
    { key: "redacted", label: t("Redacted"), number: true, by: (d) => d.redacted_values, cell: (d) => (d.redacted_values ? formatNumber(d.redacted_values) : null) },
    { key: "examples", label: t("Examples"), number: true, by: (d) => d.examples, cell: (d) => formatNumber(d.examples) },
  ];
  const servers: Col<StudioOverview["runners"][number]>[] = [
    { key: "name", label: t("Name"), by: (r) => r.name, cell: (r) => <><IconServer size={14} aria-hidden="true" />{r.name}</> },
    { key: "url", label: t("Address"), cell: (r) => r.url },
    { key: "level", label: t("Who can see it"), cell: (r) => t("Up to {level}", { level: levelLabel(r.highest_level) }) },
    { key: "runs", label: t("Runs"), cell: (r) => (r.runs === "inside" ? t("Inside network") : t("External")) },
    {
      key: "remove",
      label: "",
      cell: (r) => (
        <Button
          variant="ghost"
          size="s"
          disabled={busy}
          icon={<IconTrash size={14} />}
          label={t("Remove {name}", { name: r.name })}
          onClick={() => void perform(() => studio.manageRunner({ do: "remove", name: r.name }), t("Removed training server {name}.", { name: r.name }))}
        />
      ),
    },
  ];
  const jobs: Col<StudioOverview["jobs"][number]>[] = [
    { key: "model", label: t("Model"), by: (j) => j.base_model, cell: (j) => <><IconCpu size={14} aria-hidden="true" />{j.base_model}</> },
    { key: "method", label: t("Method"), cell: (j) => j.method.toUpperCase() },
    { key: "dataset", label: t("Training data"), cell: (j) => j.dataset_name },
    { key: "server", label: t("Server"), cell: (j) => j.runner_name },
    { key: "state", label: t("State"), cell: (j) => <span className={j.state === "failed" ? "kind decide" : "kind"}>{label(j.state)} · {Math.round(j.progress * 100)}%</span> },
    {
      key: "refresh",
      label: "",
      cell: (j) => (
        <Button variant="ghost" size="s" disabled={busy} aria-label={t("Refresh job {id}", { id: j.id })} onClick={() => void perform(() => studio.syncJob(j.id), t("Synced training job #{id}.", { id: j.id }))}>
          <IconRefresh size={14} aria-hidden="true" /> {t("Refresh")}
        </Button>
      ),
    },
  ];

  return (
    <>
      <Problem className="mb-3">{problem}</Problem>
      <Section title={t("Training data")} actions={<Button size="s" icon={<IconDatabaseExport size={14} aria-hidden="true" />} disabled={busy} onClick={() => setFreezeOpen(true)}>{t("Collect training data")}</Button>}>
        <RowsTable label={t("Training data")} fill rows={s.datasets} cols={datasets} rowKey={(d) => String(d.id)} rowName={(d) => d.name} attr="data-studio-dataset" empty={t("No training data yet.")} />
      </Section>
      <Section title={t("Training servers")} actions={<Button size="s" icon={<IconPlus size={14} aria-hidden="true" />} disabled={busy} onClick={() => setServerOpen(true)}>{t("Add server")}</Button>}>
        <RowsTable label={t("Training servers")} fill rows={s.runners} cols={servers} rowKey={(r) => r.name} rowName={(r) => r.name} attr="data-studio-server" empty={t("No training servers connected yet.")} />
      </Section>
      {s.jobs.length ? (
        <Section title={t("Jobs")}>
          <RowsTable label={t("Jobs")} fill rows={s.jobs} cols={jobs} rowKey={(j) => String(j.id)} rowName={(j) => j.base_model} attr="data-studio-job" empty={null} />
        </Section>
      ) : null}

      <Dialog open={freezeOpen} onOpenChange={setFreezeOpen} title={t("Collect training data")}>
        <form className="ui-form" onSubmit={submitFreeze}>
          <Field label={t("Name of the training data")}>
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
                  { value: "copilot", label: t("Ask") },
                  { value: "agent", label: t("Agents") },
                ]}
              />
            </Field>
            <Field label={t("Format")}>
              <Select
                value={dsFormat}
                onChange={setDsFormat}
                options={[
                  { value: "sft", label: t("Conversations") },
                  { value: "dpo", label: t("Which answer was better") },
                ]}
              />
            </Field>
          </div>
          {levels.length > 0 ? (
            <Field label={t("Who can see what's in it")} hint={t("Leave empty for everything you can see.")}>
              <Select
                value={dsLevel}
                onChange={setDsLevel}
                options={[
                  { value: "", label: t("Everything I can see") },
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
              {t("Collect training data")}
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
          <Field label={t("It may see")}>
            <Select
              value={srvLevel || levels[0] || "internal"}
              onChange={setSrvLevel}
              options={levels.map((l) => ({ value: l, label: levelLabel(l) }))}
            />
          </Field>
          {compartments.length > 0 ? (
            <div className="ui-field">
              <span className="ui-label">{t("Areas it may see")}</span>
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
            hint={s.sealing ? t("Saved, never shown again") : t("Set SEPIA_SECRETS_KEY where Sepia runs to save keys here.")}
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
          <Field label={t("Training data")}>
            <Select
              value={trainDataset || String(s.datasets[0]?.id ?? "")}
              onChange={setTrainDataset}
              options={s.datasets.map((d) => ({
                value: String(d.id),
                label: `${d.name} (${d.examples} · ${levelLabel(d.trained_level)})`,
              }))}
            />
          </Field>
          <Field label={t("Training server")}>
            <Select
              value={trainServer || (s.runners[0]?.name ?? "")}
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
                  { value: "dpo", label: t("Which answer was better") },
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
    </>
  );
}

/** The models trained here, with how each did when it was checked. */
export function FineTuned({ models, onChanged }: { models: StudioModel[]; onChanged: () => void }) {
  const { busy, problem, perform } = usePerform(onChanged);
  const [promoteTarget, setPromoteTarget] = useState<StudioModel>();
  const [promoteJob, setPromoteJob] = useState("copilot");
  const [promoteTiered, setPromoteTiered] = useState(true);

  const submitPromote = (e: FormEvent) => {
    e.preventDefault();
    if (!promoteTarget) return;
    void perform(
      () =>
        studio.promoteModel(promoteTarget.id, {
          job: promoteJob.trim() || "copilot",
          tiered: promoteTiered,
        }),
      t("{name} is in use.", { name: promoteTarget.name }),
      () => setPromoteTarget(undefined),
    );
  };

  const cols: Col<StudioModel>[] = [
    { key: "name", label: t("Name"), by: (m) => m.name, cell: (m) => <><IconSparkles size={14} aria-hidden="true" />{m.name}</> },
    { key: "base", label: t("Made from"), cell: (m) => m.base_model },
    { key: "job", label: t("Used for"), cell: (m) => m.promoted_job },
    { key: "level", label: t("Who can see it"), cell: (m) => levelLabel(m.trained_level) },
    {
      key: "eval",
      label: t("Result"),
      by: (m) => m.eval?.pass_rate,
      cell: (m) => (m.eval ? <span className={m.eval.ok ? "kind ok" : "kind decide"}>{Math.round(m.eval.pass_rate * 100)}% ({m.eval.passed}/{m.eval.total})</span> : <span className="same">{t("Not checked")}</span>),
    },
    { key: "state", label: t("State"), cell: (m) => label(m.state) },
    {
      key: "act",
      label: "",
      cell: (m) =>
        m.state === "live" ? (
          <Button variant="ghost" size="s" disabled={busy} aria-label={t("Roll back {name}", { name: m.name })} onClick={() => void perform(() => studio.rollbackModel(m.id, { job: m.promoted_job || "copilot" }), t("Rolled back {name}.", { name: m.name }))}>
            <IconArrowBackUp size={14} aria-hidden="true" /> {t("Roll back")}
          </Button>
        ) : (
          <Button variant="ghost" size="s" disabled={busy} aria-label={t("Use {name}", { name: m.name })} onClick={() => { setPromoteTarget(m); setPromoteJob(m.promoted_job || "copilot"); }}>
            <IconRocket size={14} aria-hidden="true" /> {t("Use")}
          </Button>
        ),
    },
  ];

  return (
    <>
      <Problem className="mb-3">{problem}</Problem>
      <RowsTable label={t("Fine-tuned")} fill rows={models} cols={cols} rowKey={(m) => String(m.id)} rowName={(m) => m.name} attr="data-studio-model" empty={null} />

      <Dialog
        open={Boolean(promoteTarget)}
        onOpenChange={(open) => {
          if (!open) setPromoteTarget(undefined);
        }}
        title={promoteTarget ? t("Use {name}", { name: promoteTarget.name }) : t("Use this model")}
      >
        <form className="ui-form" onSubmit={submitPromote}>
          <Field label={t("Assigned job")} hint={t("Use copilot, or agent:<id> for a specific agent.")}>
            <TextInput value={promoteJob} onChange={(e) => setPromoteJob(e.target.value)} autoFocus />
          </Field>
          <Checkbox
            label={t("Give each person the best model they may use")}
            checked={promoteTiered}
            onChange={setPromoteTiered}
          />
          <div className="settings-end">
            <Button type="submit" variant="primary" disabled={busy || !promoteJob.trim()}>
              {t("Use")}
            </Button>
          </div>
        </form>
      </Dialog>
    </>
  );
}
