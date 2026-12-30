// An installed app's own place: a tab for each entry in its app.yaml, drawn by the kind it is. Nothing here knows any
// app, and what the reader may not see isn't there.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconChevronRight, IconFileText, IconPhone, IconSettings, IconTrash } from "@tabler/icons-react";
import { manager, tool, type Me, type QueryArgs, type TypeInfo } from "../api";
import { appHref, appIcon, appsChanged, connectKind, connectSourceLabel, useApps, useConnected, type AppEntry, type InstalledApp, type StoreApp } from "../apps";
import { clearLoadCache, useLoad, useTry } from "../load";
import { Link, navigate, openBeside, replace, useSearch } from "../router";
import { formatStamp, label, lower, plural, typeLabel, typePlural } from "../format";
import { readState, stateQuery, type ListState } from "../listquery";
import { t } from "../i18n";
import { Button, Dialog, EmptyState, None, NoPage, PageHead, Problem, Segmented } from "../ui";
import { RequestForms } from "../components/Outside";
import { PlaceBar } from "../components/ListFind";
import { ActionForm, outcomeText } from "../components/Actions";
import { RecordLink } from "../components/Value";
import { DocumentReader, docName, type DocSummary } from "../components/Documents";
import { RecordTable, type Listed as Row } from "../components/RecordTable";
import { CalendarView } from "./Calendar";
import { BoardView } from "./Board";
import { ThreadPlace } from "./ThreadPlace";
import { NewThread, startsThread } from "./ThreadSheet";
import { QuickEdit } from "../components/QuickEdit";
import { useQueueRound, workThrough } from "../queue";
import { useOnScreen } from "../copilot";
import { aboutTarget } from "../components/Moves";
import { AppTabsEditor } from "./AppEditing";
import { OverviewView, QuickActions, type OverviewEntry } from "./Overview";
import { BackupsView } from "./Backups";
import { Loading, LoadingPage } from "../components/Loading";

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
          const read = await tool("query", { type: e.type, limit: 0, fields: [] }).catch(() => ({ total: undefined }));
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
  const [writing, setWriting] = useState(false);
  /** The end of the tabs' row, where a tab puts what it shows by. */
  const [tabsEnd, setTabsEnd] = useState<HTMLElement | null>(null);
  const counts = useCounts(app, made, onSignedOut);
  // Whoever may connect things is offered what the app can't fill itself without.
  const store = useLoad<{ apps?: StoreApp[] }>({ key: "store apps", load: () => (me.may_manage ? manager.apps() : Promise.resolve({})) as Promise<{ apps?: StoreApp[] }> }, [], onSignedOut, { live: { kinds: ["apps"] } });
  useConnected(store.reload);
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

  if (!apps) return <LoadingPage path={window.location.pathname} />;
  if (!app || !entry) {
    return <NoPage title={t("Nothing here")}>{t("No app called {name} that you can open.", { name: id })}</NoPage>;
  }
  const unmet = store.data?.apps?.find((a) => a.app === app.app && !a.source_ready)?.needs_source;
  const type = entry.type ? me.catalog.types.find((ty) => ty.name === entry.type) : undefined;
  const makes = (entry.actions ?? []).filter((a) => a.makes_a_record);
  const letter = type && entry.view === "thread" ? startsThread(type, entry) : undefined;

  return (
    <div className="page app-place" data-app={app.app} data-entry={entry.name}>
      <PageHead
        title={app.name}
        actions={
          <>
            {type && entry.queue_mode ? (
              <Button icon={<IconPhone size={16} aria-hidden="true" />} data-queue-start onClick={() => openQueue(entry, stateQuery(me, type, readState(search)))}>
                {t(entry.queue_mode.label || "Start")}
              </Button>
            ) : null}
            {type && letter ? <Button variant="primary" data-action={letter} onClick={() => setWriting(true)}>{t("New {type}", { type: lower(typeLabel(type.name)) })}</Button> : type && makes.length ? <MakeButtons type={type} entry={entry} onMade={() => setMade((n) => n + 1)} /> : null}
            {entry.view === "overview" ? <QuickActions actions={(entry as OverviewEntry).quick_actions ?? []} onMade={() => setMade((n) => n + 1)} /> : null}
            {me.may_manage ? (
              <Button icon={<IconSettings size={16} aria-hidden="true" />} label={t("App settings")} onClick={() => setSettingsOpen(true)} />
            ) : null}
          </>
        }
      />
      <div className="app-tabs">
        <Segmented
          views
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
        <div className="app-tabs-end" ref={setTabsEnd} />
      </div>
      {entry.view === "overview" ? (
        <OverviewView key={entry.name} app={app.app} entry={entry as OverviewEntry} made={made} at={tabsEnd} onSignedOut={onSignedOut} />
      ) : entry.view === "backups" ? (
        <BackupsView key={entry.name} onSignedOut={onSignedOut} />
      ) : entry.view === "files" ? (
        <FilesView key={entry.name} entry={entry} onSignedOut={onSignedOut} />
      ) : !type ? (
        missing ? <Loading as="table" card /> : <None>{t("Nothing here")}</None>
      ) : unmet && counts.data?.[entry.name] === 0 ? (
        <EmptyState icon={<AppMark app={app} />} action={<Button variant="primary" onClick={() => openBeside(`sources/${connectKind(unmet)}`)}>{connectSourceLabel(unmet)}</Button>}>
          {t("Nothing is connected yet.")}
        </EmptyState>
      ) : entry.view === "thread" ? (
        <MailPlace key={entry.name} me={me} type={type} entry={entry} made={made} onSignedOut={onSignedOut} />
      ) : entry.view === "calendar" && entry.date ? (
        <CalendarPlace key={entry.name} me={me} type={type} entry={entry} made={made} onSignedOut={onSignedOut} />
      ) : entry.view === "board" && entry.group_by ? (
        <BoardPlace key={entry.name} me={me} type={type} entry={entry} made={made} onSignedOut={onSignedOut} />
      ) : (
        <TableView key={entry.name} me={me} type={type} entry={entry} made={made} onSignedOut={onSignedOut} />
      )}
      {type && letter && writing ? <NewThread type={type} action={letter} onClose={() => setWriting(false)} onMade={() => setMade((n) => n + 1)} /> : null}
      {settingsOpen ? (
        <AppSettingsDialog app={app} onClose={() => setSettingsOpen(false)} onUninstalled={() => { setSettingsOpen(false); appsChanged(); onMeChanged?.(); }} onSignedOut={onSignedOut} />
      ) : null}
    </div>
  );
}

function AppMark({ app, className }: { app: InstalledApp; className?: string }) {
  const Icon = appIcon(app.icon);
  return <Icon className={className} size={24} aria-hidden="true" />;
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
  const store = useLoad<{ apps: StoreApp[] }>(() => manager.apps() as Promise<{ apps: StoreApp[] }>, [app.app], onSignedOut, { live: { kinds: ["apps"] } });
  const info = store.data?.apps.find((a) => a.app === app.app);
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const { busy, problem, attempt } = useTry();

  const sourceKind = info?.needs_source ?? info?.optional_source ?? undefined;
  const connected = info?.connected_sources ?? [];
  const typeNames = Object.values(app.types ?? {});
  const agents = app.suggested_agents ?? [];

  const uninstall = () =>
    attempt(async () => {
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
    });

  return (
    <Dialog
      open
      wide
      onOpenChange={(o) => {
        if (!o) onClose();
      }}
      mark={<span className="glyph brand"><AppMark app={app} className="icon" /></span>}
      title={t("{name} settings", { name: app.name })}
      footer={confirmUninstall ? (
        <>
          <Button variant="danger" disabled={busy} onClick={uninstall}>{busy ? t("Uninstalling…") : t("Confirm uninstall")}</Button>
          <Button variant="ghost" disabled={busy} onClick={() => setConfirmUninstall(false)}>{t("Cancel")}</Button>
        </>
      ) : (
        <Button variant="ghost" icon={<IconTrash size={16} aria-hidden="true" />} onClick={() => setConfirmUninstall(true)}>{t("Uninstall")}</Button>
      )}
    >
      <div className="cards">
        <AppTabsEditor app={app.app} onSignedOut={onSignedOut} onDone={onClose} />
        <div className="card rows">
          {sourceKind ? (
            <PlaceRow
              title={t("Data source")}
              sub={connected.length ? connected.join(", ") : t("None connected")}
              onGo={() => { onClose(); openBeside(`sources/${connectKind(sourceKind)}`); }}
            />
          ) : null}
          <PlaceRow href="/build/ontology" title={t("Ontology")} sub={typeNames.map((ty) => typePlural(ty)).join(", ")} onGo={onClose} />
          {agents.length ? <PlaceRow href="/build/agents" title={t("Agents")} sub={agents.map((a) => label(a.id)).join(", ")} onGo={onClose} /> : null}
        </div>
        {/* The app's request forms, for anyone outside to send a request through. */}
        <RequestForms app={app.app} />
        <Problem>{problem}</Problem>
      </div>
    </Dialog>
  );
}

/** What of the app's is set somewhere else, and the way there: another page, or without one, what opens beside. */
function PlaceRow({ href, title, sub, onGo }: { href?: string; title: string; sub: string; onGo: () => void }) {
  const said = (
    <>
      <span className="grow min-w-0">
        <span className="row-title block truncate">{title}</span>
        <span className="row-sub block truncate">{sub}</span>
      </span>
      <IconChevronRight size={16} className="chevron" aria-hidden="true" />
    </>
  );
  return href ? <Link className="row open-row" href={href} onClick={onGo}>{said}</Link> : <button type="button" className="row open-row" onClick={onGo}>{said}</button>;
}

/** The entry's actions that make a record, as buttons above its table, each opening its form in a dialog. */
function MakeButtons({ type, entry, onMade }: { type: TypeInfo; entry: AppEntry; onMade: () => void }) {
  const [acting, setActing] = useState<string>();
  const [outcome, setOutcome] = useState<string>();
  const makes = (entry.actions ?? []).filter((a) => a.makes_a_record && type.actions.some((x) => x.name === a.name));
  const named = (action: string) => (action === "new" ? t("New {type}", { type: lower(typeLabel(type.name)) }) : label(action));
  return (
    <>
      {outcome ? <span className="meta" role="status">{outcome}</span> : null}
      {makes.map((a, i) => (
        <Button key={a.name} variant={i === 0 ? "primary" : "secondary"} title={a.meaning} data-action={a.name} onClick={() => { setOutcome(undefined); setActing(a.name); }}>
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
      table={(changed, end) => <TableView me={me} type={type} entry={entry} made={changed} end={end} onSignedOut={onSignedOut} />}
      onSignedOut={onSignedOut}
    />
  );
}

/** A calendar, narrowed by the address as a table is. */
function CalendarPlace({ me, type, entry, made, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; onSignedOut: () => void }) {
  const [state, setState] = useNarrowing();
  return <CalendarView me={me} type={type} entry={entry} made={made} state={state} setState={setState} onSignedOut={onSignedOut} />;
}

/** An app's mail, narrowed by the address as a table is. */
function MailPlace({ me, type, entry, made, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; onSignedOut: () => void }) {
  const [state, setState] = useNarrowing();
  return <ThreadPlace me={me} type={type} entry={entry} made={made} state={state} setState={setState} onSignedOut={onSignedOut} />;
}

/** Starts a table's queue: its records as the reader may read them, in the table's order, opened at `at` or at
 * the first. */
const openQueue = (entry: AppEntry, query: QueryArgs, sort?: { by: string; descending: boolean }, at?: string) =>
  workThrough(query, { mode: entry.queue_mode ?? {}, quick: entry.quick_edit ?? [] }, sort ?? entry.sort ?? undefined, at);

/** The values other records shown have for a field, to offer when it has no fixed values. */
function knownValues(rows: Row[], path: string): string[] {
  return Array.from(new Set(rows.map((r) => r.fields[path]).filter((v): v is string => typeof v === "string" && v.trim() !== ""))).sort();
}

function TableView({ me, type, entry, made, end, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; /** What stands at the end of the field's row. */ end?: ReactNode; onSignedOut: () => void }) {
  const [state, setState] = useNarrowing();
  const query = stateQuery(me, type, state);
  const [changed, setChanged] = useState(0);
  const [total, setTotal] = useState<number>();
  const narrowed = Boolean(state.rows?.length || state.cel?.trim() || state.text);
  const round = useQueueRound();
  const quick = new Map((entry.quick_edit ?? []).map((f) => [f.path, f]));
  // The title is the table's first column already.
  const columns = (entry.columns ?? []).map((c) => c.path).filter((p) => p !== type.title);
  const one = lower(typeLabel(type.name));
  const many = lower(typePlural(type.name));
  useOnScreen(aboutTarget({ kind: "set", type: type.name, query }));
  return (
    <section aria-label={t(entry.label)} data-view="table">
      <PlaceBar me={me} type={type} state={state} go={setState} onSignedOut={onSignedOut}>
        {/* The tab says how many there are, so this only says how many are left. */}
        {narrowed && total !== undefined ? <span className="page-count">{plural(total, one, many)}</span> : null}
        {end}
      </PlaceBar>
      <RecordTable
        me={me}
        type={type}
        columns={columns}
        sorted={entry.sort ?? undefined}
        titleOpensPage
        narrow={{ state, go: setState, fixed: true }}
        counted={[one, many]}
        onTotal={setTotal}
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
        changes={[...quick.keys()]}
        onOpen={entry.queue_mode ? (object, sort) => void openQueue(entry, query, sort, object) : undefined}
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
      <Problem>{files.problem}</Problem>
      {files.data && docs.length === 0 ? <None>{t("No documents yet.")}</None> : null}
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
                      {docName(d)}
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
      {open ? <DocumentReader doc={open} onClose={() => setOpen(undefined)} /> : null}
    </section>
  );
}
