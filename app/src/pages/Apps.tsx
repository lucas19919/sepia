// Build's Apps: every pack Sepia has, as a tile on one board like Connect's, with the installed ones marked. A tile
// opens one sheet of numbered steps: what the app adds, what it links to in the firm's model, who may see it, and
// whether it starts empty or takes over a type from a source. Install starts a change to the model, which is reviewed
// and published in Build's Changes like any other, and uninstalling is a change too. Only whoever may manage and has
// Build sees the board, as with Connect. Everything shown comes from the store's read: nothing here knows any app.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconArrowRight, IconCheck, IconCode, IconPlus, IconSearch, IconSparkles, IconX } from "@tabler/icons-react";
import { manager, Refused, type Me } from "../api";
import { appHref, appIcon, appsChanged, connectKind, type StoreApp } from "../apps";
import { clearLoadCache, describe, useLoad } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { label, typeLabel } from "../format";
import { openCopilot } from "../copilot";
import { Button, Checkbox, Select, TextInput } from "../ui";
import { nextInPack, packApps, PACKS, type Pack } from "../packs";
import { BuildShell, Restricted } from "../components/BuildTabs";
import { CustomAppDialog } from "./AppEditing";
import { t } from "../i18n";
import { DockedSheet, DockFull } from "../components/Dock";

type Store = { apps: StoreApp[]; problem?: string };

const store = () => manager.apps() as Promise<Store>;

function nameOf(app: StoreApp): string {
  return app.name ?? app.app;
}

function Glyph({ app, big }: { app: StoreApp; big?: boolean }) {
  const Icon = appIcon(app.icon);
  return (
    <span className={`glyph brand${big ? " big" : ""}`}>
      <Icon className="icon" aria-hidden="true" />
    </span>
  );
}

/** "A, B and C", in the reader's language. */
function andList(items: string[]): string {
  if (items.length <= 1) return items.join("");
  return t("{list} and {last}", { list: items.slice(0, -1).join(", "), last: items[items.length - 1] });
}

function count(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

export function AppsPage({ me, onSignedOut, onMeChanged, tile }: { me: Me; onSignedOut: () => void; onMeChanged?: () => void; tile?: string }) {
  void me;
  const read = useLoad<Store | { restricted: true }>(
    {
      key: "apps store",
      load: () =>
        store().catch((error) => {
          if (error instanceof Refused && (error.code === "not_an_app_manager" || error.code === "people_only")) return { restricted: true as const };
          throw error;
        }),
    },
    [],
    onSignedOut,
  );
  // What the board shows, chosen as Sources chooses a kind of system: all apps, packs of them, or those installed. It's
  // kept in the address, so it stays behind a sheet opened from it and is there again when the sheet closes.
  const asked = useSearch().get("view");
  const which: "all" | "packs" | "installed" = asked === "packs" || asked === "installed" ? asked : tile?.startsWith("pack:") ? "packs" : "all";
  const setWhich = (next: "all" | "packs" | "installed") => replace(`/build/apps${next === "all" ? "" : `?view=${next}`}`);
  const [query, setQuery] = useState("");
  // An app of the workspace's own being written: `true` for a new one, or the one being changed.
  const [writing, setWriting] = useState<StoreApp | true>();
  if (read.data && "restricted" in read.data) return <Restricted needs="data" />;
  const found = read.data && !("restricted" in read.data) ? read.data : undefined;
  const apps = (found?.apps ?? []).filter((a) => !a.problem);
  const words = query.trim().toLowerCase();
  const matches = (...texts: (string | null | undefined)[]) => !words || texts.some((text) => text?.toLowerCase().includes(words));
  const shown = apps.filter((a) => (which === "all" || (which === "installed" && a.installed)) && matches(nameOf(a), a.summary));
  const packs = PACKS.filter((p) => matches(t(p.name), t(p.summary), ...packApps(p, apps).map(nameOf)));
  const open = apps.find((a) => a.app === tile);
  const openPack = PACKS.find((p) => `pack:${p.id}` === tile);
  const installed = (id: string) => apps.some((a) => a.app === id && a.installed);

  return (
    <BuildShell
      at="apps"
      title={t("Apps")}
      loaded={Boolean(found || read.problem)}
      actions={
        found ? (
          <>
            <Button
              onClick={() => {
                if (tile) navigate("/build/apps");
                setWriting(true);
              }}
            >
              {t("Write YAML")}
            </Button>
            {/* Create app opens Ask in Build, which drafts the app with Build's tools; a person publishes it. */}
            <Button
              variant="primary"
              icon={<IconPlus size={15} aria-hidden="true" />}
              onClick={() => {
                if (tile) navigate("/build/apps");
                openCopilot({ about: { kind: "build" }, fresh: true });
              }}
            >
              {t("Create app")}
            </Button>
          </>
        ) : null
      }
    >
      {read.problem ? <p className="problem mb-4" role="alert">{read.problem}</p> : null}
      {found?.problem ? <p className="problem mb-4" role="alert">{found.problem}</p> : null}
      <div className="connect-filter">
        <label className="input-wrap">
          <IconSearch size={16} aria-hidden="true" />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("Search")} aria-label={t("Search apps")} autoComplete="off" />
        </label>
        <div className="connect-chips" role="group" aria-label={t("Which apps")}>
          {([["all", t("All")], ["packs", t("Packs")], ["installed", t("Installed")]] as const).map(([id, text]) => (
            <button key={id} type="button" className={`connect-chip${which === id ? " on" : ""}`} aria-pressed={which === id} onClick={() => setWhich(id)}>
              {text}
            </button>
          ))}
        </div>
      </div>
      {which === "packs" ? (
        <div className="bento" aria-label={t("Packs")}>
          {!found ? null : packs.length ? (
            packs.map((pack) => {
              const inPack = packApps(pack, apps);
              const done = inPack.filter((a) => a.installed).length;
              return (
                <button key={pack.id} type="button" className="bento-tile app-tile pack-tile wide" data-pack={pack.id} aria-label={t(pack.name)} onClick={() => navigate(`/build/apps/pack:${pack.id}?view=packs`)}>
                  <span className="pack-glyphs" aria-hidden="true">
                    {inPack.map((a) => <Glyph key={a.app} app={a} />)}
                  </span>
                  {done === inPack.length && inPack.length ? (
                    <span className="bento-on">{t("Installed")}</span>
                  ) : done ? (
                    <span className="app-state">{t("{n} of {total} installed", { n: done, total: inPack.length })}</span>
                  ) : null}
                  <span className="app-text">
                    <span className="bento-name">{t(pack.name)}</span>
                    <span className="app-sub">{inPack.map(nameOf).join(" · ")}</span>
                  </span>
                </button>
              );
            })
          ) : (
            <div className="bento-empty">{t("No packs match.")}</div>
          )}
        </div>
      ) : (
      <div className="bento" aria-label={t("Apps")}>
        {!found ? null : shown.length ? (
          shown.map((app, i) => {
            // The first two take the board's big places, as Connect's best-known systems do, and the rest sit beside.
            const size = which === "all" && !words ? (i < 2 ? "big" : "wide") : "wide";
            const needs = (app.needs ?? []).filter((n) => !installed(n));
            return (
              <button
                key={app.app}
                type="button"
                className={`bento-tile app-tile ${size}`}
                data-app={app.app}
                data-installed={app.installed ? "" : undefined}
                aria-label={nameOf(app)}
                onClick={() => navigate(`/build/apps/${app.app}`)}
              >
                <Glyph app={app} big={size === "big"} />
                {app.installed && app.update && !app.in_review ? (
                  <span className="app-state"><span className="tag" data-update="">{t("New version")}</span></span>
                ) : app.installed ? (
                  <span className="bento-on">{t("Installed")}</span>
                ) : app.in_review ? (
                  <span className="app-state"><span className="tag decide">{t("In review")}</span></span>
                ) : needs.length ? (
                  <span className="app-state">{t("Needs {name}", { name: andList(needs.map((n) => nameOf(apps.find((a) => a.app === n) ?? { app: n }))) })}</span>
                ) : app.custom ? (
                  <span className="app-state" data-custom="">{t("Made here")}</span>
                ) : null}
                <span className="app-text">
                  <span className="bento-name">{nameOf(app)}</span>
                  {app.summary ? <span className="app-sub">{app.summary}</span> : null}
                </span>
              </button>
            );
          })
        ) : (
          <div className="bento-empty">{words ? t("No apps match.") : which === "installed" ? t("No apps installed.") : t("No apps.")}</div>
        )}
      </div>
      )}
      {openPack ? <PackSheet key={openPack.id} pack={openPack} all={apps} onClose={() => navigate("/build/apps?view=packs")} /> : null}
      {open ? (
        <AppSheet key={open.app} app={open} all={apps} onChanged={read.reload} onMeChanged={onMeChanged} onClose={() => navigate("/build/apps")} onEdit={open.custom ? () => setWriting(open) : undefined} />
      ) : null}
      {writing ? (
        <CustomAppDialog
          existing={writing === true ? undefined : writing}
          onClose={() => setWriting(undefined)}
          onSaved={(id) => {
            setWriting(undefined);
            clearLoadCache();
            read.reload();
            navigate(`/build/apps/${id}`);
          }}
        />
      ) : null}
    </BuildShell>
  );
}

/** Right-hand dossier-style drawer for inspecting, installing, or managing an app pack. */
/** A pack's sheet: what it's for, its apps in the order their needs allow, each with where it stands, and the next to
 * install. Each install is the app's own, reviewed like any other, so the pack is installed one app at a time. */
function PackSheet({ pack, all, onClose }: { pack: Pack; all: StoreApp[]; onClose: () => void }) {
  const inPack = packApps(pack, all);
  const next = nextInPack(inPack, all);
  const done = inPack.filter((a) => a.installed).length;
  const asApp: StoreApp = { app: `pack:${pack.id}`, name: t(pack.name), icon: pack.icon };
  const footer =
    done === inPack.length ? (
      <Button className="wide" onClick={onClose}>{t("Done")}</Button>
    ) : next ? (
      <Button variant="primary" className="wide" onClick={() => navigate(`/build/apps/${next.app}`)}>
        {done ? t("Install {name} next", { name: nameOf(next) }) : t("Start with {name}", { name: nameOf(next) })}
      </Button>
    ) : (
      <p className="soft small">{t("The rest wait on an install in review.")}</p>
    );
  return (
    <Frame app={asApp} heading={t(pack.name)} description={t(pack.summary)} footer={footer} onClose={onClose}>
      <p className="soft small">{t("{n} of {total} installed. Each app installs on its own, reviewed like any other.", { n: done, total: inPack.length })}</p>
      <div className="card rows pack-apps" aria-label={t("Apps in the pack")}>
        {inPack.map((a) => (
          <Link key={a.app} href={`/build/apps/${a.app}`} className="row" data-app={a.app}>
            <Glyph app={a} />
            <div className="grow">
              <div className="row-title">{nameOf(a)}</div>
              {a.summary ? <div className="row-sub">{a.summary}</div> : null}
            </div>
            {a.installed ? (
              <span className="kind ok"><IconCheck size={14} aria-hidden="true" />{t("Installed")}</span>
            ) : a.in_review ? (
              <span className="tag decide">{t("In review")}</span>
            ) : a === next ? (
              <span className="kind">{t("Up next")}</span>
            ) : null}
          </Link>
        ))}
      </div>
    </Frame>
  );
}

function Frame({
  app,
  heading,
  description,
  footer,
  onClose,
  onEdit,
  children,
}: {
  app: StoreApp;
  heading: string;
  description?: string | null;
  footer?: ReactNode;
  onClose: () => void;
  /** For an app the workspace wrote: opens its text to change it. */
  onEdit?: () => void;
  children: ReactNode;
}) {
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    panel.current?.querySelector<HTMLElement>("button.primary, button:not([aria-label])")?.focus({ preventScroll: true });
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !document.querySelector("[role=menu], [role=listbox], .ui-dialog")) onClose();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [onClose]);
  return (
    <DockedSheet ref={panel} className="sheet connect-sheet app-sheet side-panel" aria-label={nameOf(app)} data-sheet={app.app}>
      {/* As the copilot draws itself: the title in the head with its buttons, the body that scrolls, and the foot. */}
      <div className="panel-head">
        <Glyph app={app} />
        <h2 className="grow panel-title">{heading}</h2>
        {onEdit ? <Button variant="ghost" icon={<IconCode size={16} aria-hidden="true" />} label={t("Edit app")} onClick={onEdit} /> : null}
        <Button variant="ghost" icon={<IconSparkles size={16} aria-hidden="true" />} label={t("Ask")} onClick={() => openCopilot({ about: null, fresh: true })} />
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Close")} onClick={onClose} />
      </div>
      <div className="panel-body app-sheet-body">
        {description ? <p className="soft small app-lead">{description}</p> : null}
        {children}
      </div>
      {footer ? <div className="panel-foot app-foot">{footer}</div> : null}
    </DockedSheet>
  );
}

/** What a change to an app does to it. */
type Doing = "install" | "update" | "uninstall";

/** The change an install, update or uninstall started, waiting for review. */
function Waiting({ app, change, doing }: { app: StoreApp; change?: string | null; doing: Doing }) {
  const name = nameOf(app);
  const then = {
    install: t("Once it's published, {name} is on the rail.", { name }),
    update: t("Once it's published, {name} is up to date.", { name }),
    uninstall: t("Once it's published, {name} is gone from the rail.", { name }),
  };
  return (
    <div className="app-done" data-waiting={change ?? ""}>
      <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
      <p className="soft small app-done-line">{then[doing]}</p>
    </div>
  );
}

/** The app installed, updated or uninstalled immediately. */
function DoneNow({ app, doing }: { app: StoreApp; doing: Doing }) {
  const name = nameOf(app);
  const now = {
    install: t("{name} is ready on your rail.", { name }),
    update: t("What you changed stays."),
    uninstall: t("{name} has been removed from the rail. Its stored records stay safe in the database.", { name }),
  };
  return (
    <div className="app-done" data-installed-now={doing === "install" ? app.app : undefined} data-updated-now={doing === "update" ? app.app : undefined} data-uninstalled-now={doing === "uninstall" ? app.app : undefined}>
      <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
      <p className="soft small app-done-line">{now[doing]}</p>
    </div>
  );
}

function AppSheet({ app, all, onChanged, onMeChanged, onClose, onEdit }: { app: StoreApp; all: StoreApp[]; onChanged: () => void; onMeChanged?: () => void; onClose: () => void; onEdit?: () => void }) {
  const [started, setStarted] = useState<{ change?: string; doing: Doing; published?: boolean }>();
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const name = nameOf(app);
  const start = async (body: Record<string, unknown>, doing: Doing = "install") => {
    setBusy(true);
    setProblem(undefined);
    try {
      const made = await manager.appChange(body as Parameters<typeof manager.appChange>[0]);
      const published = Boolean(made.published && !made.published.error);
      setStarted({ change: made.name, doing, published });
      if (published) {
        clearLoadCache();
        window.dispatchEvent(new Event("sepia:model-changed"));
        onMeChanged?.();
      }
      onChanged();
      appsChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  if (started?.published) {
    return (
      <Frame
        app={app}
        heading={{ install: t("{name} is installed", { name }), update: t("{name} is updated", { name }), uninstall: t("{name} is uninstalled", { name }) }[started.doing]}
        onClose={onClose}
        footer={
          started.doing === "uninstall" ? (
            <>
              <Button variant="primary" className="wide" onClick={onClose}>{t("Done")}</Button>
              {started.change ? <Link className="btn wide" href={`/build/changes/${encodeURIComponent(started.change)}`}>{t("View in Changes")}</Link> : null}
            </>
          ) : (
            <>
              <Link className="btn primary wide" href={appHref(app.app)}>{t("Open {name}", { name })}</Link>
              <Button className="wide" onClick={onClose}>{t("Done")}</Button>
            </>
          )
        }
      >
        <DoneNow app={app} doing={started.doing} />
      </Frame>
    );
  }
  if (started) {
    return (
      <Frame
        app={app}
        heading={t("{name} is waiting for review", { name })}
        onClose={onClose}
        footer={
          <>
            {started.change ? <Link className="btn primary wide" href={`/build/changes/${encodeURIComponent(started.change)}`}>{t("Review the change")}</Link> : null}
            <Link className="btn wide" href="/build/apps">{t("Done")}</Link>
          </>
        }
      >
        <Waiting app={app} change={started.change} doing={started.doing} />
      </Frame>
    );
  }
  if (app.in_review) {
    return (
      <Frame
        app={app}
        heading={t("{name} is waiting for review", { name })}
        onClose={onClose}
        footer={
          <>
            <Link className="btn primary wide" href={`/build/changes/${encodeURIComponent(app.in_review)}`}>{t("Review the change")}</Link>
            <Link className="btn wide" href="/build/apps">{t("Done")}</Link>
          </>
        }
      >
        <Waiting app={app} change={app.in_review} doing={app.installed ? "update" : "install"} />
      </Frame>
    );
  }

  if (app.installed) {
    const links = app.installed.links ?? [];
    const taken = Object.entries(app.installed.taken_over ?? {});
    return (
      <Frame
        app={app}
        heading={name}
        description={app.summary}
        onClose={onClose}
        onEdit={onEdit}
        footer={
          confirmUninstall ? (
            <>
              <Button variant="danger" className="wide" disabled={busy} onClick={() => start({ uninstall_app: app.app, publish: true }, "uninstall")}>
                {busy ? t("Uninstalling…") : t("Confirm uninstall")}
              </Button>
              <Button className="wide" disabled={busy} onClick={() => setConfirmUninstall(false)}>{t("Cancel")}</Button>
            </>
          ) : (
            <>
              {app.update ? (
                <Button variant="primary" className="wide" disabled={busy} onClick={() => start({ update_app: app.app, joins: defaultJoins(app), publish: true }, "update")}>
                  {busy ? t("Updating…") : app.update.to > app.update.from ? t("Update to version {n}", { n: app.update.to }) : t("Update")}
                </Button>
              ) : null}
              <Link className={`btn wide${app.update ? "" : " primary"}`} href={appHref(app.app)}>{t("Open {name}", { name })}</Link>
              <Button variant="ghost" className="wide" disabled={busy} onClick={() => setConfirmUninstall(true)}>{t("Uninstall")}</Button>
            </>
          )
        }
      >
        <dl className="pairs mt-2">
          {links.length ? <><dt>{t("Links")}</dt><dd>{andList(links.map((l) => t("{from} to {to}", { from: typeLabel(l.type), to: typeLabel(l.to) })))}</dd></> : null}
          {taken.length ? <><dt>{t("Took over")}</dt><dd>{andList(taken.map(([, ty]) => typeLabel(ty)))}</dd></> : null}
          <dt>{t("Types")}</dt><dd>{andList(Object.values(app.installed.types ?? {}).map(typeLabel))}</dd>
          <dt>{t("Version")}</dt><dd>{app.installed.by ? t("{version} · installed by {who}", { version: String(app.installed.version ?? 1), who: app.installed.by }) : String(app.installed.version ?? 1)}</dd>
        </dl>
        {problem ? <p className="problem mt-3" role="alert">{problem}</p> : null}
      </Frame>
    );
  }

  const needs = (app.needs ?? []).filter((n) => !all.some((a) => a.app === n && a.installed));
  if (needs.length) {
    const first = all.find((a) => a.app === needs[0]) ?? { app: needs[0] };
    return (
      <Frame
        app={app}
        heading={t("Install {name}", { name })}
        onClose={onClose}
        footer={
          <Button variant="primary" className="wide" onClick={() => navigate(`/build/apps/${first.app}`)}>{t("Install {name} first", { name: nameOf(first) })}</Button>
        }
      >
        <p className="signal info">{t("{name} needs {needs}.", { name, needs: andList(needs.map((n) => nameOf(all.find((a) => a.app === n) ?? { app: n }))) })}</p>
      </Frame>
    );
  }

  if (app.problems?.length) {
    return (
      <Frame app={app} heading={t("Install {name}", { name })} onClose={onClose} onEdit={onEdit}>
        {app.problems.map((p, i) => <p key={i} className="problem" role="alert">{p}</p>)}
      </Frame>
    );
  }

  return <InstallForm app={app} busy={busy} problem={problem} onInstall={(joins, publish) => start({ install_app: app.app, joins, publish })} onClose={onClose} onEdit={onEdit} />;
}

type PackType = NonNullable<StoreApp["types"]>[number];

/** A name for a pack's type the model doesn't have yet: its first other name that's free, written as a type is. */
function freeName(ty: PackType, aliases: string[], taken: Set<string>): string {
  const typeName = (words: string) => words.split(/[^A-Za-z0-9]+/).filter(Boolean).map((w) => w[0].toUpperCase() + w.slice(1)).join("");
  for (const a of aliases) {
    const n = typeName(a);
    if (/^[A-Z][A-Za-z0-9]*$/.test(n) && !taken.has(n)) return n;
  }
  for (let i = 2; ; i++) if (!taken.has(`${ty.type}${i}`)) return `${ty.type}${i}`;
}

/** What Build's one-click install sends when nobody changes the sheet: each type that could join one already in the
 * model joins the first, and a type whose name is taken gets a free name, linked to the model's when the app says it
 * joins. First-run setup installs with these too. */
export function defaultJoins(app: StoreApp): Record<string, Record<string, string>> {
  const types = app.types ?? [];
  const taken = new Set(types.flatMap((ty) => (ty.could_join ?? []).map((c) => c.type)).concat(types.map((ty) => ty.type)));
  const out: Record<string, Record<string, string>> = {};
  for (const ty of types) {
    if (ty.in_the_model) out[ty.type] = ty.joins ? { as: freeName(ty, ty.aliases ?? [], taken), link: ty.type } : { as: freeName(ty, ty.aliases ?? [], taken) };
    else if ((ty.could_join ?? []).length) out[ty.type] = { link: ty.could_join![0].type };
  }
  return out;
}

export function sourceKindLabel(capability: string): string {
  const kind = connectKind(capability);
  if (kind === "files") return t("a file store");
  if (kind === "mail") return t("a mailbox");
  if (kind === "crm") return t("a CRM");
  if (kind === "billing") return t("a billing system");
  return kind;
}

function connectSourceLabel(capability: string): string {
  const kind = connectKind(capability);
  if (kind === "files") return t("Connect a file store");
  if (kind === "mail") return t("Connect a mailbox");
  if (kind === "crm") return t("Connect a CRM");
  if (kind === "billing") return t("Connect a billing system");
  return t("Connect source");
}

/** One clean install sheet: shows what the app adds, and only asks questions when there is an actual choice to make
 * (linking to existing types, naming clashes, or taking over a source-backed type). Clean installs publish in one click. */
function InstallForm({ app, busy, problem, onInstall, onClose, onEdit }: { app: StoreApp; busy: boolean; problem?: string; onInstall: (joins: Record<string, Record<string, string>>, publish: boolean) => void; onClose: () => void; onEdit?: () => void }) {
  const name = nameOf(app);
  const types = app.types ?? [];
  const clashing = types.filter((ty) => ty.in_the_model);
  const linkable = types.filter((ty) => !ty.in_the_model && (ty.could_join ?? []).length > 0);
  const takeable = linkable.flatMap((ty) => (ty.could_join ?? []).filter((c) => !c.owned_by_sepia).map((c) => ({ from: ty.type, into: c.type })));
  const taken = new Set(types.flatMap((ty) => (ty.could_join ?? []).map((c) => c.type)).concat(types.map((ty) => ty.type)));

  const [links, setLinks] = useState<Record<string, string>>(() => Object.fromEntries(linkable.map((ty) => [ty.type, ty.could_join![0].type])));
  const [startTake, setStartTake] = useState(false);
  const [take, setTake] = useState(takeable[0] ? `${takeable[0].from}>${takeable[0].into}` : "");
  const [clash, setClash] = useState<Record<string, { take: boolean; as: string; link: boolean }>>(() =>
    Object.fromEntries(clashing.map((ty) => [ty.type, { take: false, as: freeName(ty, ty.aliases ?? [], taken), link: Boolean(ty.joins) }])),
  );

  const agents = app.agents ?? [];
  const tookOver = startTake && take ? take.split(">") : undefined;
  const hasTakeOver = Boolean(tookOver) || clashing.some((ty) => clash[ty.type]?.take);
  const asValid = clashing.every((ty) => clash[ty.type]?.take || /^[A-Z][A-Za-z0-9]*$/.test(clash[ty.type]?.as ?? ""));

  const joins = () => {
    const out: Record<string, Record<string, string>> = {};
    for (const ty of linkable) if (links[ty.type]) out[ty.type] = { link: links[ty.type] };
    if (tookOver) out[tookOver[0]] = { take_over: tookOver[1] };
    for (const ty of clashing) out[ty.type] = clash[ty.type]?.take ? { take_over: ty.type } : clash[ty.type].link ? { as: clash[ty.type].as, link: ty.type } : { as: clash[ty.type].as };
    return out;
  };

  const summaryBits = [
    count(types.length, t("type"), t("types")),
    ...(app.actions ? [count(app.actions, t("action"), t("actions"))] : []),
    ...(app.flags ? [count(app.flags, t("rule"), t("rules"))] : []),
    ...(agents.length ? [count(agents.length, t("agent"), t("agents"))] : []),
  ];

  const footer = hasTakeOver ? (
    <Button variant="primary" className="wide" disabled={!asValid || busy} onClick={() => onInstall(joins(), false)}>
      {busy ? t("Installing…") : t("Review & install")}
    </Button>
  ) : (
    <>
      <Button variant="primary" className="wide" disabled={!asValid || busy} onClick={() => onInstall(joins(), true)}>
        {busy ? t("Installing…") : t("Install")}
      </Button>
      <Button className="wide" disabled={!asValid || busy} onClick={() => onInstall(joins(), false)}>
        {t("Review in Changes")}
      </Button>
    </>
  );

  return (
    <Frame app={app} heading={t("Install {name}", { name })} description={app.summary} footer={footer} onClose={onClose} onEdit={onEdit}>
      <div className="app-install-body">
        {app.needs_source && !app.source_ready ? (
          <div className="app-source-banner" data-needs-source={app.needs_source}>
            <p className="small">{t("{name} reads from {kind}. Connect one in Sources so its records can sync.", { name, kind: sourceKindLabel(app.needs_source) })}</p>
            <Link className="btn small-btn" href={`/build/data?kind=${encodeURIComponent(connectKind(app.needs_source))}`}>{connectSourceLabel(app.needs_source)}</Link>
            {connectKind(app.needs_source) === "mail" ? (
              // No mail server of the firm's own: Sepia runs one on this server, for the firm's domain.
              <Link className="btn small-btn" href="/build/systems/mail" data-sepia-hosts-mail="">{t("Sepia hosts your mail")}</Link>
            ) : null}
          </div>
        ) : (app.needs_source || app.optional_source) && (app.connected_sources?.length ?? 0) > 0 ? (
          <p className="connect-signed" data-source-ready="">
            <IconCheck size={16} aria-hidden="true" />
            <span className="grow">{t("Connected source: {list}", { list: app.connected_sources!.join(", ") })}</span>
          </p>
        ) : app.optional_source ? (
          <div className="app-source-banner" data-optional-source={app.optional_source}>
            <p className="small">{t("Starts with Sepia-owned records. You can also connect {kind} in Sources anytime.", { kind: sourceKindLabel(app.optional_source) })}</p>
            <Link className="btn small-btn" href={`/build/data?kind=${encodeURIComponent(connectKind(app.optional_source))}`}>{connectSourceLabel(app.optional_source)}</Link>
          </div>
        ) : null}

        <details className="app-details">
          <summary className="app-details-head">
            <span>{t("What {name} adds", { name })}</span>
            <span className="meta">{andList(summaryBits)}</span>
          </summary>
          <div className="app-adds app-details-body">
            <div>
              <p className="connect-part-title">{t("Types")}</p>
              <ul>
                {types.map((ty) => (
                  <li key={ty.type}>
                    <span className="app-type-line">
                      <span className="type">{typeLabel(ty.type)}</span>
                      <span className="meta">{label(ty.level ?? "internal")}</span>
                    </span>
                    {ty.meaning ? <span className="meta" data-said>{ty.meaning}</span> : null}
                  </li>
                ))}
              </ul>
            </div>
            {agents.length ? (
              <div>
                <p className="connect-part-title">{t("Suggested agents")}</p>
                <ul>
                  {agents.map((a) => (
                    <li key={a.id}>
                      <span>{label(a.id)}</span>
                      {a.task ? <span className="meta flush">{a.task}</span> : null}
                    </li>
                  ))}
                </ul>
                <p className="setup-line">{t("Off until someone turns it on.")}</p>
              </div>
            ) : null}
          </div>
        </details>

        {linkable.length ? (
          <div className="app-section" data-section="links">
            <p className="connect-part-title">{t("What it links to")}</p>
            <div className="app-map">
              {linkable.map((ty) => (
                <div key={ty.type} className="app-map-row">
                  <span className="type">{typeLabel(ty.type)}</span>
                  <IconArrowRight size={14} className="quiet" aria-hidden="true" />
                  <Select
                    value={links[ty.type] ?? ""}
                    onChange={(v) => setLinks({ ...links, [ty.type]: v })}
                    options={[...(ty.could_join ?? []).map((c) => ({ value: c.type, label: typeLabel(c.type) })), { value: "", label: t("Nothing") }]}
                    aria-label={t("{name} links to", { name: typeLabel(ty.type) })}
                  />
                </div>
              ))}
            </div>
            {linkable.map((ty) => (ty.could_join ?? [])[0]).filter(Boolean).map((c) => (
              <p key={c!.type} className="setup-line">{c!.meaning ? t("Sepia suggests {type}: {meaning}", { type: typeLabel(c!.type), meaning: c!.meaning }) : t("Sepia suggests {type}.", { type: typeLabel(c!.type) })}</p>
            ))}
          </div>
        ) : null}

        {clashing.length ? (
          <div className="app-section" data-section="clash">
            {clashing.map((ty) => (
              <div key={ty.type} className="app-map" role="radiogroup" aria-label={t("The model has {type} already", { type: typeLabel(ty.type) })}>
                <p className="app-map-head">{t("The model has {type} already", { type: typeLabel(ty.type) })}</p>
                <label className="choice">
                  <input type="radio" name={`clash-${ty.type}`} checked={!clash[ty.type]?.take} onChange={() => setClash({ ...clash, [ty.type]: { ...clash[ty.type], take: false } })} />
                  <span className="grow">
                    <span>{t("Add it under another name")}</span>
                    {!clash[ty.type]?.take ? (
                      <TextInput value={clash[ty.type]?.as ?? ""} onChange={(e) => setClash({ ...clash, [ty.type]: { ...clash[ty.type], as: e.target.value.trim() } })} aria-label={t("New name for {type}", { type: typeLabel(ty.type) })} spellCheck={false} autoComplete="off" />
                    ) : null}
                  </span>
                </label>
                {!clash[ty.type]?.take ? (
                  <div className="choice-more">
                    <Checkbox checked={Boolean(clash[ty.type]?.link)} onChange={(link) => setClash({ ...clash, [ty.type]: { ...clash[ty.type], link } })} label={t("Link it to the model's {type}, so each shows the other", { type: typeLabel(ty.type) })} />
                  </div>
                ) : null}
                <label className="choice">
                  <input type="radio" name={`clash-${ty.type}`} checked={Boolean(clash[ty.type]?.take)} onChange={() => setClash({ ...clash, [ty.type]: { ...clash[ty.type], take: true } })} />
                  <span className="grow">{t("Take over the model's {type}", { type: typeLabel(ty.type) })}</span>
                </label>
              </div>
            ))}
          </div>
        ) : null}

        {takeable.length ? (
          <div className="app-section" data-section="takeover">
            <Checkbox checked={startTake} onChange={setStartTake} label={t("Take over a type from a source")} />
            {startTake ? (
              <div className="app-takeover-box">
                <Select
                  value={take}
                  onChange={setTake}
                  options={takeable.map((c) => ({ value: `${c.from}>${c.into}`, label: t("{to} as {from}", { to: typeLabel(c.into), from: typeLabel(c.from) }) }))}
                  aria-label={t("The type to take over")}
                />
                <p className="setup-line">{t("Sepia reads its records once, then keeps them. The source stops being read for it.")}</p>
              </div>
            ) : null}
          </div>
        ) : null}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
      </div>
    </Frame>
  );
}
