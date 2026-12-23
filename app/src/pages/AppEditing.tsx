// Apps a workspace writes. An installed app's tabs are changed from its settings: their order, which columns each
// shows, and whether a table is shown as a board, or its whole app.yaml in a text editor. Either becomes a change in
// Build's Changes, checked against the live model as an install is, and published at once or reviewed there. An app
// of the workspace's own is saved here as its ontology.yaml and app.yaml, checked as installing it would be, and
// offered in the store beside the built-in ones. Only whoever may manage apps sees any of this, and nothing here knows
// any app: what a tab could show comes from the model.

import { useState } from "react";
import { IconArrowDown, IconArrowUp, IconChevronDown, IconChevronRight, IconCode, IconLayoutList } from "@tabler/icons-react";
import { manager, Refused } from "../api";
import { appsChanged, type StoreApp } from "../apps";
import { clearLoadCache, describe, useLoad } from "../load";
import { navigate } from "../router";
import { label } from "../format";
import { t } from "../i18n";
import { Button, Checkbox, Dialog, Field, Segmented, TextArea, TextInput } from "../ui";

/** One tab of an app's app.yaml as it's installed: its columns and actions are names, not what the reader may see. */
type RawEntry = {
  name: string;
  label?: string;
  view: string;
  type?: string;
  of?: string[];
  columns?: string[];
  filters?: string[];
  sort?: { by: string; descending?: boolean } | null;
  actions?: string[];
  group_by?: string;
  move_action?: string;
};

type AppYaml = { name: string; icon?: string | null; summary?: string | null; version?: number | null; entries: RawEntry[]; agents?: unknown[] | null };

type Member = { path: string; kind?: string; meaning?: string | null; to?: string };

type ViewsRead = {
  app: string;
  views: AppYaml;
  app_yaml: string;
  types: Record<string, { columns: Member[]; group_by: string[]; actions: string[]; title?: string | null }>;
};

/** Every problem a check found, or else what went wrong. */
export function problemsOf(error: unknown): string[] {
  if (error instanceof Refused && error.problems?.length) return error.problems;
  return [describe(error)];
}

function Problems({ problems }: { problems: string[] }) {
  if (!problems.length) return null;
  return (
    <ul className="app-edit-problems" role="alert">
      {problems.map((p, i) => (
        <li key={i} className="problem">{p}</li>
      ))}
    </ul>
  );
}

/** Whether a tab can be switched between a table and a board: it's one of them, over a type with an enum to group by. */
function switchable(entry: RawEntry, read: ViewsRead): boolean {
  return (entry.view === "table" || entry.view === "board") && Boolean(entry.type && read.types[entry.type]?.group_by.length);
}

/** The tab as a board: grouped by what it was grouped by, or the type's first enum, and moved by the action that sets
 * it, if the type has one. */
function asBoard(entry: RawEntry, read: ViewsRead): RawEntry {
  const type = entry.type ? read.types[entry.type] : undefined;
  const group = entry.group_by && type?.group_by.includes(entry.group_by) ? entry.group_by : type?.group_by[0];
  const move = entry.move_action ?? type?.actions.find((a) => a === `set_${group}`);
  return { ...entry, view: "board", group_by: group, ...(move ? { move_action: move } : {}) };
}

/** The Tabs card of an installed app's settings: reorder its tabs, add or hide columns, switch a table to a board, or
 * edit its app.yaml whole. Saving makes a change; it's published at once, or reviewed in Changes. */
export function AppTabsEditor({ app, onSignedOut, onDone }: { app: string; onSignedOut: () => void; onDone: () => void }) {
  const read = useLoad<ViewsRead>(() => manager.appViews(app) as Promise<ViewsRead>, [app], onSignedOut, { fresh: true });
  const [draft, setDraft] = useState<AppYaml>();
  const [yaml, setYaml] = useState<string>();
  const [mode, setMode] = useState<"tabs" | "yaml">("tabs");
  const [open, setOpen] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [problems, setProblems] = useState<string[]>([]);
  const [done, setDone] = useState<string>();

  if (read.problem) return <p className="problem" role="alert">{read.problem}</p>;
  if (!read.data) return <p className="soft small">{t("Loading…")}</p>;
  const loaded = read.data;
  const views = draft ?? loaded.views;
  const text = yaml ?? loaded.app_yaml;
  const changed = mode === "tabs" ? JSON.stringify(views) !== JSON.stringify(loaded.views) : text !== loaded.app_yaml;

  const put = (entries: RawEntry[]) => {
    setDraft({ ...views, entries });
    setProblems([]);
    setDone(undefined);
  };
  const move = (i: number, by: number) => {
    const entries = [...views.entries];
    const [taken] = entries.splice(i, 1);
    entries.splice(i + by, 0, taken);
    put(entries);
  };
  const change = (i: number, entry: RawEntry) => put(views.entries.map((e, j) => (j === i ? entry : e)));

  const save = async (publish: boolean) => {
    setBusy(true);
    setProblems([]);
    setDone(undefined);
    try {
      const made = await manager.editViews(mode === "yaml" ? { app, app_yaml: text, publish } : { app, views, publish });
      const published = Boolean(made.published && !made.published.error);
      if (published) {
        clearLoadCache();
        appsChanged();
        window.dispatchEvent(new Event("sepia:model-changed"));
        setDraft(undefined);
        setYaml(undefined);
        read.reload();
        setDone(t("Published."));
      } else if (made.published?.error) {
        setProblems([made.published.message ?? made.published.error]);
      } else if (made.name) {
        onDone();
        navigate(`/build/changes/${encodeURIComponent(made.name)}`);
      }
    } catch (error) {
      setProblems(problemsOf(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="app-settings-card" data-editor="tabs">
      <div className="app-settings-row">
        <span className="app-settings-icon"><IconLayoutList size={16} aria-hidden="true" /></span>
        <div className="grow">
          <div className="app-settings-title">{t("Tabs")}</div>
        </div>
        <Segmented
          size="s"
          aria-label={t("How to edit")}
          value={mode}
          onChange={(m) => {
            setMode(m);
            setProblems([]);
            setDone(undefined);
          }}
          options={[
            { value: "tabs", label: t("Tabs") },
            { value: "yaml", label: (<span className="app-edit-mode"><IconCode size={14} aria-hidden="true" />YAML</span>) },
          ]}
        />
      </div>
      {mode === "yaml" ? (
        <Field label={t("app.yaml")}>
          <TextArea className="app-yaml" data-said="" spellCheck={false} rows={16} value={text} onChange={(e) => { setYaml(e.target.value); setProblems([]); setDone(undefined); }} />
        </Field>
      ) : (
        <ol className="app-edit-tabs">
          {views.entries.map((entry, i) => {
            const type = entry.type ? loaded.types[entry.type] : undefined;
            const shown = entry.columns ?? [];
            const expanded = open === entry.name;
            return (
              <li key={entry.name} className="app-edit-tab" data-tab={entry.name}>
                <div className="app-edit-tab-row">
                  <span className="app-edit-order">
                    <Button variant="ghost" icon={<IconArrowUp size={14} />} label={t("Move {name} up", { name: t(entry.label ?? label(entry.name)) })} disabled={i === 0} onClick={() => move(i, -1)} />
                    <Button variant="ghost" icon={<IconArrowDown size={14} />} label={t("Move {name} down", { name: t(entry.label ?? label(entry.name)) })} disabled={i === views.entries.length - 1} onClick={() => move(i, 1)} />
                  </span>
                  <button type="button" className="app-edit-tab-name grow" aria-expanded={type ? expanded : undefined} disabled={!type} onClick={() => setOpen(expanded ? undefined : entry.name)}>
                    {type ? (expanded ? <IconChevronDown size={14} aria-hidden="true" /> : <IconChevronRight size={14} aria-hidden="true" />) : null}
                    <span>{t(entry.label ?? label(entry.name))}</span>
                    {type ? <span className="meta">{t("{n} columns", { n: shown.length })}</span> : <span className="meta">{t(label(entry.view))}</span>}
                  </button>
                  {switchable(entry, loaded) ? (
                    <Segmented
                      size="s"
                      aria-label={t("Show {name} as", { name: t(entry.label ?? label(entry.name)) })}
                      value={entry.view}
                      onChange={(view) => change(i, view === "board" ? asBoard(entry, loaded) : { ...entry, view: "table" })}
                      options={[
                        { value: "table", label: t("Table") },
                        { value: "board", label: t("Board") },
                      ]}
                    />
                  ) : null}
                </div>
                {type && expanded ? (
                  <div className="app-edit-columns">
                    {type.columns.map((c) => (
                      <Checkbox
                        key={c.path}
                        checked={shown.includes(c.path)}
                        label={label(c.path)}
                        hint={c.meaning ?? undefined}
                        onChange={(on) => change(i, { ...entry, columns: on ? [...shown, c.path] : shown.filter((p) => p !== c.path) })}
                      />
                    ))}
                  </div>
                ) : null}
              </li>
            );
          })}
        </ol>
      )}
      <Problems problems={problems} />
      {done ? <p className="meta" role="status">{done}</p> : null}
      <div className="btn-row">
        <Button variant="primary" disabled={!changed || busy} onClick={() => save(true)}>
          {busy ? t("Saving…") : t("Publish tabs")}
        </Button>
        <Button disabled={!changed || busy} onClick={() => save(false)}>
          {t("Review in Changes")}
        </Button>
        {changed ? (
          <Button variant="ghost" disabled={busy} onClick={() => { setDraft(undefined); setYaml(undefined); setProblems([]); }}>
            {t("Undo edits")}
          </Button>
        ) : null}
      </div>
    </div>
  );
}

const STARTER_ONTOLOGY = `language: "0.1"
object_types:
  Visit:
    meaning: "A visit to a site, planned or done."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What the visit is for." }
      due_on: { type: date, meaning: "When it should happen." }
    actions:
      new:
        meaning: "Plan a visit."
        use_when: "Someone needs to go and see a site."
        context: []
        target: none
        params:
          name: { type: string, meaning: "What the visit is for." }
          due_on: { type: date, required: false, meaning: "When it should happen." }
        effects:
          - create: Visit
            set: { name: params.name, due_on: params.due_on }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        new: { run: { level: internal }, eyes: 0 }
`;

const STARTER_APP = `name: Visits
icon: calendar
summary: "Visits planned and done."
entries:
  - name: visits
    label: Visits
    view: table
    type: Visit
    columns: [name, due_on]
    actions: [new]
`;

/** Saves an app of the workspace's own: its ontology.yaml and app.yaml, and its bindings.yaml if a source the model
 * reads fills one of its types. Sepia checks it as installing it would, and offers it in the store. */
export function CustomAppDialog({
  existing,
  onClose,
  onSaved,
}: {
  existing?: StoreApp;
  onClose: () => void;
  onSaved: (id: string) => void;
}) {
  const saved = existing?.custom;
  const [id, setId] = useState(existing?.app ?? "");
  const [ontology, setOntology] = useState(saved?.ontology_yaml ?? STARTER_ONTOLOGY);
  const [appYaml, setAppYaml] = useState(saved?.app_yaml ?? STARTER_APP);
  const [bindings, setBindings] = useState(saved?.bindings_yaml ?? "");
  const [problems, setProblems] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  const save = async () => {
    setBusy(true);
    setProblems([]);
    try {
      const made = await manager.saveApp({ id: id.trim(), ontology_yaml: ontology, app_yaml: appYaml, bindings_yaml: bindings.trim() ? bindings : undefined });
      onSaved(made.saved);
    } catch (error) {
      setProblems(problemsOf(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      wide
      onOpenChange={(o) => {
        if (!o) onClose();
      }}
      title={existing ? t("Edit {name}", { name: existing.name ?? existing.app }) : t("New app")}
      footer={
        <div className="btn-row">
          <Button variant="primary" disabled={busy || !id.trim()} onClick={save}>{busy ? t("Checking…") : t("Check and save")}</Button>
          <Button variant="ghost" disabled={busy} onClick={onClose}>{t("Cancel")}</Button>
        </div>
      }
    >
      <div className="app-edit-form">
        <Field label={t("Name in Sepia")} hint={t("Lower-case letters, digits and underscores, such as field_visits.")}>
          <TextInput value={id} disabled={Boolean(existing)} onChange={(e) => setId(e.target.value)} />
        </Field>
        <Field label="ontology.yaml">
          <TextArea className="app-yaml" data-said="" spellCheck={false} rows={12} value={ontology} onChange={(e) => setOntology(e.target.value)} />
        </Field>
        <Field label="app.yaml">
          <TextArea className="app-yaml" data-said="" spellCheck={false} rows={10} value={appYaml} onChange={(e) => setAppYaml(e.target.value)} />
        </Field>
        <Field label="bindings.yaml" hint={t("Optional.")}>
          <TextArea className="app-yaml" data-said="" spellCheck={false} rows={4} value={bindings} onChange={(e) => setBindings(e.target.value)} />
        </Field>
        <Problems problems={problems} />
      </div>
    </Dialog>
  );
}
