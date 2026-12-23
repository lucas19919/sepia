// An installed app's own place: one page with a tab for each entry in its app.yaml, as the app's segmented choice
// with counts. A table lists a type's records with the entry's columns and narrows like a list in Explore; a thread
// is worked in three panes, its mailboxes, its threads and the open thread (ThreadPlace.tsx); files lists the
// documents linked to records of the entry's types; an overview shows the app's numbers and queues (Overview.tsx); a
// calendar places records on days by a date (Calendar.tsx); a board puts them in columns by an enum (Board.tsx);
// backups is the Backups app's own view of Sepia's backups (Backups.tsx). A table's `quick_edit` fields are changed in
// place (QuickEdit.tsx), and with `queue_mode` its records are worked one after another in the side sheet (queue.ts).
// A record opens in the side sheet, and its title opens the dossier. Everything comes from the `apps` read, at the
// reader's clearance: nothing here knows any app, and a tab, column or button the reader may not see isn't there.

import { useEffect, useRef, useState } from "react";
import { IconArrowUpRight, IconDatabase, IconFileText, IconPhone, IconPlus, IconRobot, IconSchema, IconSettings, IconTrash } from "@tabler/icons-react";
import { manager, tool, type Me, type QueryArgs, type TypeInfo } from "../api";
import { appHref, appIcon, appsChanged, connectKind, useApps, type AppEntry, type InstalledApp, type StoreApp } from "../apps";
import { clearLoadCache, describe, useLoad } from "../load";
import { Link, navigate, openSheet, replace, useSearch } from "../router";
import { formatStamp, label, plural, typeLabel, typePlural } from "../format";
import { readState, stateQuery, type ListState } from "../listquery";
import { language, t } from "../i18n";
import { Button, Dialog, PageHead, Segmented } from "../ui";
import { RequestForms } from "../components/Outside";
import { FilterBar } from "../components/Filters";
import { ActionForm, outcomeText } from "../components/Actions";
import { RecordLink } from "../components/Value";
import { DocumentReader, type DocSummary } from "../components/Documents";
import { RecordTable, type Listed as Row } from "./RecordList";
import { CalendarView } from "./Calendar";
import { BoardView } from "./Board";
import { ThreadPlace } from "./ThreadPlace";
import { QuickEdit } from "../components/QuickEdit";
import { startQueue, useQueueRound } from "../queue";
import { AppTabsEditor } from "./AppEditing";
import { OverviewView, QuickActions, type OverviewEntry } from "./Overview";
import { BackupsView } from "./Backups";

/** What a tab counts: the records of its type, or the documents it lists, as the reader may read them. */
function useCounts(app: InstalledApp | undefined, made: number, onSignedOut: () => void) {
  const load = async () => {
      const entries = app?.entries ?? [];
      const counted = await Promise.all(
        entries.map(async (e) => {
          if (e.view === "files") return [e.name, (await filesOf(e)).length] as const;
          // An overview counts nothing: its numbers are on it.
          if (e.view === "overview") return [e.name, undefined] as const;
          // Nor does a calendar: its records are counted where they're listed.
          if (e.view === "calendar") return [e.name, undefined] as const;
          // Nor Backups' own view, which isn't records.
          if (e.view === "backups") return [e.name, undefined] as const;
          const read = await tool("query", { type: e.type, limit: 1, fields: [] }).catch(() => ({ total: undefined }));
          return [e.name, read.total as number | undefined] as const;
        }),
      );
      return Object.fromEntries(counted.filter(([, n]) => typeof n === "number")) as Record<string, number>;
  };
  return useLoad<Record<string, number>>(
    app ? { key: `app counts ${app.app} ${app.entries.map((e) => e.name).join(",")}`, load } : load,
    [app?.app, JSON.stringify(app?.entries.map((e) => e.name)), made],
    onSignedOut,
    // The tabs' counts follow what others add and remove, without a reload.
    { live: { kinds: ["records"] } },
  );
}

/** The documents linked to a record of one of the entry's types, newest first, as the reader may read them. */
async function filesOf(entry: AppEntry): Promise<DocSummary[]> {
  const types = entry.of ?? [];
  if (types.length === 0) return [];
  const read = (await tool("documents", { types, limit: 100 }).catch(() => ({ documents: [] }))) as { documents?: DocSummary[] };
  return read.documents ?? [];
}

export function AppPlace({ me, onSignedOut, onMeChanged, app: id, entry: picked }: { me: Me; onSignedOut: () => void; onMeChanged?: () => void; app: string; entry?: string }) {
  const apps = useApps();
  const app = apps?.find((a) => a.app === id);
  const [made, setMade] = useState(0);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const counts = useCounts(app, made, onSignedOut);
  const search = useSearch();
  const entry = app?.entries.find((e) => e.name === picked) ?? app?.entries[0];
  // Installed since the person signed in, the app's types aren't in what Sepia told the screen yet, so it asks again.
  const asked = useRef(false);
  const missing = entry?.type && !me.catalog.types.some((ty) => ty.name === entry.type);
  useEffect(() => {
    if (missing && !asked.current) {
      asked.current = true;
      onMeChanged?.();
    }
  }, [missing, onMeChanged]);
  // The apps are read again when the place opens, so one published or rolled back meanwhile shows as it is now.
  useEffect(() => {
    appsChanged();
  }, [id]);

  if (!apps) return <div className="page quiet">{t("Loading…")}</div>;
  if (!app || !entry) {
    return (
      <div className="page">
        <h1 className="title">{t("Nothing here")}</h1>
        <p className="soft">{t("No app called {name} that you can open.", { name: id })}</p>
      </div>
    );
  }
  const type = entry.type ? me.catalog.types.find((ty) => ty.name === entry.type) : undefined;
  const makes = (entry.actions ?? []).filter((a) => a.makes_a_record);

  return (
    <div className="page app-place" data-app={app.app} data-entry={entry.name}>
      <PageHead
        title={app.name}
        actions={
          <>
            {type && entry.queue_mode ? (
              <Button icon={<IconPhone size={16} aria-hidden="true" />} data-queue-start onClick={() => openQueue(type.name, entry, stateQuery(me, type, readState(search)))}>
                {t(entry.queue_mode.label || "Start")}
              </Button>
            ) : null}
            {type && makes.length ? <MakeButtons type={type} entry={entry} onMade={() => setMade((n) => n + 1)} /> : null}
            {entry.view === "overview" ? <QuickActions actions={(entry as OverviewEntry).quick_actions ?? []} onMade={() => setMade((n) => n + 1)} /> : null}
            {me.may_manage ? (
              <Button variant="ghost" icon={<IconSettings size={16} aria-hidden="true" />} onClick={() => setSettingsOpen(true)}>
                {t("App settings")}
              </Button>
            ) : null}
          </>
        }
      />
      <div className="app-tabs">
        <Segmented
          aria-label={app.name}
          value={entry.name}
          onChange={(name) => navigate(appHref(app.app, name))}
          options={app.entries.map((e) => ({
            value: e.name,
            label: (
              <span className="app-tab" data-tab={e.name}>
                {t(e.label)}
                {counts.data?.[e.name] !== undefined ? <span className="count">{counts.data[e.name]}</span> : null}
              </span>
            ),
          }))}
        />
      </div>
      {entry.view === "overview" ? (
        <OverviewView key={entry.name} app={app.app} entry={entry as OverviewEntry} made={made} onSignedOut={onSignedOut} />
      ) : entry.view === "backups" ? (
        <BackupsView key={entry.name} onSignedOut={onSignedOut} />
      ) : entry.view === "files" ? (
        <FilesView key={entry.name} entry={entry} onSignedOut={onSignedOut} />
      ) : !type ? (
        <p className="soft small">{missing ? t("Loading…") : t("Nothing here")}</p>
      ) : entry.view === "thread" ? (
        <ThreadPlace key={entry.name} me={me} type={type} entry={entry} made={made} onSignedOut={onSignedOut} />
      ) : entry.view === "calendar" && entry.date ? (
        <CalendarPlace key={entry.name} me={me} type={type} entry={entry} made={made} onSignedOut={onSignedOut} />
      ) : entry.view === "board" && entry.group_by ? (
        <BoardPlace key={entry.name} me={me} type={type} entry={entry} made={made} onSignedOut={onSignedOut} />
      ) : (
        <TableView key={entry.name} me={me} type={type} entry={entry} made={made} onMade={() => setMade((n) => n + 1)} onSignedOut={onSignedOut} />
      )}
      {settingsOpen ? (
        <AppSettingsDialog app={app} onClose={() => setSettingsOpen(false)} onUninstalled={() => { setSettingsOpen(false); appsChanged(); onMeChanged?.(); }} onSignedOut={onSignedOut} />
      ) : null}
    </div>
  );
}

/** Centered settings modal opened straight from an installed app page: change its tabs, edit its types, manage
 * its connected source, configure its agents, or uninstall. */
function AppSettingsDialog({
  app,
  onClose,
  onUninstalled,
  onSignedOut,
}: {
  app: InstalledApp;
  onClose: () => void;
  onUninstalled: () => void;
  onSignedOut: () => void;
}) {
  const Icon = appIcon(app.icon);
  const store = useLoad<{ apps: StoreApp[] }>(() => manager.apps() as Promise<{ apps: StoreApp[] }>, [app.app], onSignedOut, { live: { kinds: ["apps"] } });
  const info = store.data?.apps.find((a) => a.app === app.app);
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();

  const sourceKind = info?.needs_source ?? info?.optional_source ?? undefined;
  const connected = info?.connected_sources ?? [];
  const typeNames = Object.values(app.types ?? {});
  const agents = app.suggested_agents ?? [];

  const uninstall = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      const made = await manager.appChange({ uninstall_app: app.app, publish: true });
      const published = Boolean(made.published && !made.published.error);
      if (published) {
        clearLoadCache();
        window.dispatchEvent(new Event("sepia:model-changed"));
      }
      onUninstalled();
      if (published) navigate("/build/apps");
      else if (made.name) navigate(`/build/changes/${encodeURIComponent(made.name)}`);
      else navigate("/build/apps");
    } catch (error) {
      setProblem(describe(error));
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
      title={
        <span className="app-modal-title">
          <span className="glyph brand"><Icon className="icon" aria-hidden="true" /></span>
          <span>{t("{name} settings", { name: app.name })}</span>
        </span>
      }
      description={app.summary ?? undefined}
      footer={
        <div className="app-modal-foot">
          {confirmUninstall ? (
            <div className="btn-row">
              <Button variant="danger" disabled={busy} onClick={uninstall}>
                {busy ? t("Uninstalling…") : t("Confirm uninstall")}
              </Button>
              <Button variant="ghost" disabled={busy} onClick={() => setConfirmUninstall(false)}>
                {t("Cancel")}
              </Button>
            </div>
          ) : (
            <Button variant="ghost" icon={<IconTrash size={15} aria-hidden="true" />} onClick={() => setConfirmUninstall(true)}>
              {t("Uninstall")}
            </Button>
          )}
          <span className="grow" />
          <Button variant="primary" onClick={onClose}>{t("Done")}</Button>
        </div>
      }
    >
      <div className="app-settings-sections">
        <AppTabsEditor app={app.app} onSignedOut={onSignedOut} onDone={onClose} />

        {sourceKind ? (
          <div className="app-settings-card">
            <div className="app-settings-row">
              <span className="app-settings-icon"><IconDatabase size={16} aria-hidden="true" /></span>
              <div className="grow">
                <div className="app-settings-title">{t("Data source")}</div>
                <div className="meta">
                  {connected.length
                    ? t("Connected: {list}", { list: connected.join(", ") })
                    : info?.needs_source
                      ? t("No source connected yet.")
                      : t("Using Sepia-owned records. Connect an external source anytime.")}
                </div>
              </div>
              <Link className="btn small-btn" href={`/build/data?kind=${encodeURIComponent(connectKind(sourceKind))}`} onClick={onClose}>
                {t("Manage source")}
                <IconArrowUpRight size={14} aria-hidden="true" />
              </Link>
            </div>
          </div>
        ) : null}

        <div className="app-settings-card">
          <div className="app-settings-row">
            <span className="app-settings-icon"><IconSchema size={16} aria-hidden="true" /></span>
            <div className="grow">
              <div className="app-settings-title">{t("Model, fields & permissions")}</div>
              <div className="meta">{t("Edit properties, rules, actions, or access levels for this app's types.")}</div>
            </div>
            <Link className="btn small-btn" href="/build/ontology" onClick={onClose}>
              {t("Edit in Ontology")}
              <IconArrowUpRight size={14} aria-hidden="true" />
            </Link>
          </div>
          {typeNames.length ? (
            <div className="app-settings-chips">
              {typeNames.map((ty) => (
                <Link key={ty} className="app-settings-chip" href="/build/ontology" onClick={onClose}>
                  {typeLabel(ty)}
                </Link>
              ))}
            </div>
          ) : null}
        </div>

        {/* The app's request forms, for anyone outside to send a request through. */}
        <RequestForms app={app.app} />

        {agents.length ? (
          <div className="app-settings-card">
            <div className="app-settings-row">
              <span className="app-settings-icon"><IconRobot size={16} aria-hidden="true" /></span>
              <div className="grow">
                <div className="app-settings-title">{t("Agents")}</div>
                <div className="meta">{agents.map((a) => label(a.id)).join(", ")}</div>
              </div>
              <Link className="btn small-btn" href="/build/agents" onClick={onClose}>
                {t("Configure agents")}
                <IconArrowUpRight size={14} aria-hidden="true" />
              </Link>
            </div>
          </div>
        ) : null}

        {problem ? <p className="problem" role="alert">{problem}</p> : null}
      </div>
    </Dialog>
  );
}

/** The entry's actions that make a record, as buttons above its table, each opening its form in a dialog. */
function MakeButtons({ type, entry, onMade }: { type: TypeInfo; entry: AppEntry; onMade: () => void }) {
  const [acting, setActing] = useState<string>();
  const [outcome, setOutcome] = useState<string>();
  const makes = (entry.actions ?? []).filter((a) => a.makes_a_record && type.actions.some((x) => x.name === a.name));
  const named = (action: string) => (action === "new" ? t("New {type}", { type: language() === "de" ? typeLabel(type.name) : typeLabel(type.name).toLowerCase() }) : label(action));
  return (
    <>
      {outcome ? <span className="meta" role="status">{outcome}</span> : null}
      {makes.map((a, i) => (
        <Button key={a.name} variant={i === 0 ? "primary" : "secondary"} icon={i === 0 ? undefined : <IconPlus size={16} aria-hidden="true" />} title={a.meaning} data-action={a.name} onClick={() => { setOutcome(undefined); setActing(a.name); }}>
          {named(a.name)}
        </Button>
      ))}
      {acting ? (
        <Dialog open onOpenChange={(o) => (o ? null : setActing(undefined))} title={named(acting)}>
          <ActionForm
            type={type.name}
            action={acting}
            onCancel={() => setActing(undefined)}
            onDone={(state) => {
              setActing(undefined);
              setOutcome(outcomeText(state));
              onMade();
            }}
          />
        </Dialog>
      ) : null}
    </>
  );
}

/** Where the table's narrowing lives: the address, as in Explore, so it can be linked to and back goes back. */
function useNarrowing(): [ListState, (next: ListState) => void] {
  const search = useSearch();
  const state = readState(search);
  const set = (next: ListState) => {
    const kept = Object.fromEntries(Object.entries(next).filter(([, v]) => v !== undefined && !(Array.isArray(v) && v.length === 0) && v !== ""));
    const params = new URLSearchParams(window.location.search);
    if (Object.keys(kept).length) params.set("q", JSON.stringify(kept));
    else params.delete("q");
    const rest = params.toString();
    replace(`${window.location.pathname}${rest ? `?${rest}` : ""}`);
  };
  return [state, set];
}

/** A board, narrowed by the address as a table is, and switched to the table of the same records. */
function BoardPlace({ me, type, entry, made, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; onSignedOut: () => void }) {
  const [state, setState] = useNarrowing();
  return (
    <BoardView
      me={me}
      type={type}
      entry={entry}
      made={made}
      state={state}
      setState={setState}
      table={(changed) => <TableView me={me} type={type} entry={entry} made={changed} onSignedOut={onSignedOut} />}
      onSignedOut={onSignedOut}
    />
  );
}

/** A calendar, narrowed by the address as a table is. */
function CalendarPlace({ me, type, entry, made, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; onSignedOut: () => void }) {
  const [state, setState] = useNarrowing();
  return <CalendarView me={me} type={type} entry={entry} made={made} state={state} setState={setState} onSignedOut={onSignedOut} />;
}

/** The most records a queue holds. */
const QUEUED = 500;

/** Starts a table's queue: its records as the reader may read them, in the table's order, opened at `at` or at
 * the first. */
async function openQueue(type: string, entry: AppEntry, query: QueryArgs, sort?: { by: string; descending: boolean }, at?: string) {
  // A record opened from the table opens at once, and the queue forms around it.
  if (at) openSheet(at);
  const by = sort ?? entry.sort ?? undefined;
  const read = (await tool("query", { ...query, fields: [], sort: by?.by, descending: by ? by.descending : undefined, limit: QUEUED }).catch(() => ({ total: 0, records: [] }))) as { total: number; records: Row[] };
  const objects = read.records.map((r) => r.object);
  const first = at ?? objects[0];
  if (!first) return;
  startQueue({ type, objects, total: read.total, mode: entry.queue_mode ?? {}, quick: entry.quick_edit ?? [] }, first);
}

/** The values other records shown have for a field, to offer when it has no fixed values. */
function knownValues(rows: Row[], path: string): string[] {
  return Array.from(new Set(rows.map((r) => r.fields[path]).filter((v): v is string => typeof v === "string" && v.trim() !== ""))).sort();
}

function TableView({ me, type, entry, made, onMade, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; onMade?: () => void; onSignedOut: () => void }) {
  const [state, setState] = useNarrowing();
  const query = stateQuery(me, type, state);
  const [changed, setChanged] = useState(0);
  const round = useQueueRound();
  const quick = new Map((entry.quick_edit ?? []).map((f) => [f.path, f]));
  // The title is the table's first column already.
  const columns = (entry.columns ?? []).map((c) => c.path).filter((p) => p !== type.title);
  const one = typeLabel(type.name).toLowerCase();
  const many = typePlural(type.name).toLowerCase();
  const makes = (entry.actions ?? []).filter((a) => a.makes_a_record && type.actions.some((x) => x.name === a.name));
  return (
    <section aria-label={t(entry.label)} data-view="table">
      <div className="list-filters mb-4">
        <FilterBar me={me} type={type} rows={state.rows ?? []} cel={state.cel ?? ""} onChange={(rows, cel) => setState({ ...state, rows, cel })} />
      </div>
      <RecordTable
        me={me}
        type={type}
        columns={columns}
        sorted={entry.sort ?? undefined}
        titleOpensPage
        counted={[one, many]}
        emptyAction={makes.length && onMade ? <MakeButtons type={type} entry={entry} onMade={onMade} /> : undefined}
        keys={[type.name, JSON.stringify(query), made, columns.join("|"), changed, round]}
        onSignedOut={onSignedOut}
        load={(args) => tool("query", { ...query, ...args })}
        cell={
          quick.size
            ? (r, path, shown) => {
                const field = quick.get(path);
                return field ? <QuickEdit object={r.object} field={field} value={r.fields[path]} known={knownValues(shown, path)} onChanged={() => setChanged((n) => n + 1)} /> : undefined;
              }
            : undefined
        }
        onOpen={entry.queue_mode ? (object, sort) => void openQueue(type.name, entry, query, sort, object) : undefined}
      />
    </section>
  );
}

/** The documents linked to records of the entry's types, from Sepia's document engine, each opened through the guard. */
function FilesView({ entry, onSignedOut }: { entry: AppEntry; onSignedOut: () => void }) {
  const files = useLoad<DocSummary[]>({ key: `app-files ${entry.name} ${(entry.of ?? []).join(",")}`, load: () => filesOf(entry) }, [], onSignedOut);
  const [open, setOpen] = useState<DocSummary>();
  const docs = files.data ?? [];
  return (
    <section aria-label={t(entry.label)} data-view="files">
      <div className="quiet small mb-2">{files.data ? plural(docs.length, t("document"), t("documents")) : t("Loading…")}</div>
      {files.problem ? <p className="problem">{files.problem}</p> : null}
      {files.data && docs.length === 0 ? <p className="soft small">{t("No documents yet.")}</p> : null}
      {docs.length ? (
        <div className="table-wrap">
          <table className="table data">
            <thead>
              <tr>
                <th>{t("Document")}</th>
                <th>{t("For")}</th>
                <th className="number">{t("Added")}</th>
              </tr>
            </thead>
            <tbody>
              {docs.map((d) => (
                <tr key={d.id} className="clickable" tabIndex={0} data-document={d.id} onClick={(e) => { if (!(e.target instanceof Element && e.target.closest("a"))) setOpen(d); }} onKeyDown={(e) => { if (e.key === "Enter") setOpen(d); }}>
                  <td>
                    <span className="app-doc">
                      <IconFileText size={16} className="meta" aria-hidden="true" />
                      {d.title || d.filename}
                    </span>
                  </td>
                  <td>
                    {(d.links ?? []).filter((l) => (entry.of ?? []).includes(l.type)).map((l, i) => (
                      <span key={l.object}>
                        {i ? ", " : ""}
                        <RecordLink object={l.object} />
                      </span>
                    ))}
                  </td>
                  <td className="number meta">{d.created_at ? formatStamp(d.created_at) : ""}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}
      {open ? <DocumentReader doc={open} object={(open.links ?? [])[0]?.object ?? ""} onClose={() => setOpen(undefined)} /> : null}
    </section>
  );
}
