// Build's Sources (B5 and B9; the board again): every data source Sepia can read, as its logo on one board,
// filtered by kind or searched, with Import at the top right, which takes files, as dropping them here does, to Uploads. The board is the engine's connector
// registry (`crates/engine/src/connectors.rs`), in the `sources` tool's answer: each system's name, logo, kind,
// connector, preset and login fields come from there, so a new kind of system needs no change here. A tile opens one
// docked sheet at `/build/connect/<tile>`: sign in, tick what to read, how often, Connect. Connect reads the system on
// this machine and drafts its types as a change, which opens like any other. A login typed here is checked, then sealed
// in Sepia and never shown again. Salesforce, Google and Microsoft sign people in themselves, once Sepia's app there is
// set where Sepia runs. SEPIA_SOURCE_<NAME>_DSN still works, and wins.
//
// A connected tile says so, or says its problem in a few words, and its sheet holds its sources instead: how each is
// doing, Update login (the same sheet, signing in again), how often it checks, Sync now and Disconnect, which is prompted
// as a change. Everything here is read through the engine's tools: `sources`, which never says what a source holds or
// what its login is, and the manager's pipeline, for whether a sync is running.
//
// Live today: PostgreSQL, MySQL, SQL Server, Stripe, Salesforce, HubSpot, files, Google Sheets, Excel in OneDrive, JSON
// APIs, OpenSanctions, S3, WebDAV, SFTP, Google Drive, OneDrive, and IMAP/JMAP Mailbox. A database's login goes only to its own host, never a cloud's
// metadata service, over TLS verified for that host; HubSpot's token only ever goes to api.hubapi.com. App sources
// (file stores for Drive, mailboxes for Email, Stripe for Subscriptions) only sign in here, and installing the app adds
// the source. A webhook isn't read: it's an outside service Web delivery's actions call, pinned to its one address, and
// its token is sealed here the same way. Every other tile is coming soon, and offers to ask for it, which reports a gap
// for whoever looks after the model. Chat channels and SSO sign-in are set up in Settings, not here. Only someone who may
// manage and has Build sees the board.

import { Fragment, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { IconCheck, IconCloud, IconFile, IconMail, IconPlus, IconSearch, IconServer, IconShield, IconWebhook, IconX } from "@tabler/icons-react";
import { manager, SignedOut, tool, type Me, type SourceSettings } from "../api";
import { describe } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { lower } from "../format";
import { Button, Checkbox, Field, Segmented, Select, TextArea, TextInput } from "../ui";
import { BuildShell, Restricted } from "../components/BuildTabs";
import { DescribeDialog } from "../components/DescribeChange";
import { SyncNow, useData } from "../components/DataNow";
import { useSheetDrop } from "../components/SheetDrop";
import { ImportMenu, toUploads } from "./Uploads";
import { every as everyLabel, PRESET_TABLES, SCHEDULES, type SignsIn, type Sources, type System } from "../components/Sources";
import { k, t } from "../i18n";
import { DockedSheet, DockFull } from "../components/Dock";

type Kind = "crm" | "billing" | "finance" | "erp" | "lake" | "db" | "files" | "mail" | "services" | "backups";
/** How a live system signs in: its fields, each `[name, label]`, the ones that may be left empty, a choice between a
 * few ways, `[name, label, options]` with the first chosen at first, and its secret's, which is typed hidden. */
type Login = { fields: [string, string][]; optional?: string[]; choice?: [string, string, [string, string][]]; secret?: [string, string] };
type Glyph = "file" | "shield" | "cloud" | "server" | "mail" | "webhook";
type Tile = {
  id: string;
  name: string;
  kind: Kind;
  logo?: string;
  glyph?: Glyph;
  size?: "big" | "wide";
  /** Live: the connector it reads with, the source's name to start from, and how it signs in. */
  connector?: string;
  preset?: string;
  source?: string;
  login?: Login;
  /** How it signs people in itself, if it does. */
  signsIn?: SignsIn;
  /** The app whose own source reads this login, such as Drive's file store or Email's mailbox: the sheet signs in to
   * it, and installing the app adds the source. */
  app?: string;
  appName?: string;
};
type Line = Sources["sources"][number];

const KINDS: [Kind | "all", string][] = [
  ["all", k("All")],
  ["crm", k("CRM")],
  ["billing", k("Billing")],
  ["finance", k("Finance")],
  ["erp", k("ERP")],
  ["lake", k("Warehouses")],
  ["db", k("Databases")],
  ["files", k("Files")],
  ["mail", k("Mail")],
  ["services", k("Services")],
  ["backups", k("Backups")],
];

/** A system on the registry's board, as a tile. Labels are the registry's English, shown with `t()`. */
function tileOf(system: System): Tile {
  const login = system.login;
  return {
    id: system.id,
    name: system.name,
    kind: (KINDS.some(([id]) => id === system.kind) ? system.kind : "services") as Kind,
    ...(system.logo ? { logo: system.logo } : {}),
    ...(system.glyph ? { glyph: (system.glyph in GLYPHS ? system.glyph : "file") as Glyph } : {}),
    ...(system.size ? { size: system.size } : {}),
    ...(system.live && system.connector ? { connector: system.connector } : {}),
    ...(system.preset ? { preset: system.preset } : {}),
    ...(system.source ? { source: system.source } : {}),
    ...(system.app ? { app: system.app, appName: system.app_name ?? system.app } : {}),
    ...(system.sign_in ? { signsIn: system.sign_in } : {}),
    ...(system.live && login
      ? { login: { fields: login.fields, optional: login.optional, ...(login.choice ? { choice: login.choice } : {}), ...(login.secret ? { secret: login.secret } : {}) } }
      : {}),
  };
}

/** What a REST API's entities look like, as a start to edit. */
const ENDPOINTS = `entities:
  customers:
    path: /customers
    key: id
    fields:
      id: string
      name: string
`;

const EVERY: { value: string; label: string }[] = [
  { value: "15", label: k("15 min") },
  { value: "60", label: k("Hourly") },
  { value: "1440", label: k("Daily") },
  { value: "manual", label: k("Manual") },
];

const GLYPHS: Record<Glyph, typeof IconFile> = { file: IconFile, shield: IconShield, cloud: IconCloud, server: IconServer, mail: IconMail, webhook: IconWebhook };

/** Words in the reader's language with a piece of the page in each blank, such as a variable's name set as code. */
function fill(text: string, nodes: Record<string, ReactNode>): ReactNode {
  return text.split(/\{(\w+)\}/).map((piece, i) => (i % 2 ? <Fragment key={i}>{nodes[piece]}</Fragment> : piece));
}

/** A tile's name as shown: a system's own name as it is, and the board's own words, such as "Files", translated. */
function nameOf(tile: Tile): string {
  return tile.id === "files" || tile.id === "other" ? t(tile.name) : tile.name;
}

function Mark({ tile }: { tile: Tile }) {
  if (tile.logo) return <img className="logo" src={`/logos/${tile.logo}.svg`} alt="" />;
  const Glyph = GLYPHS[tile.glyph ?? "file"];
  return <span className="glyph"><Glyph size={16} aria-hidden="true" /></span>;
}

/** A name for a new source from this tile that no source has or is being added with. */
function freeName(base: string, sources?: Sources): string {
  const taken = new Set([...(sources?.sources ?? []).map((s) => s.name), ...(sources?.adding ?? []).map((s) => s.name)]);
  if (!taken.has(base)) return base;
  for (let n = 2; ; n++) if (!taken.has(`${base}_${n}`)) return `${base}_${n}`;
}

/** A table as a person reads it: without its schema, when they all share one. */
function tableLabels(names: string[]): Record<string, string> {
  const schemas = new Set(names.map((n) => n.slice(0, n.indexOf("."))));
  return Object.fromEntries(names.map((n) => [n, schemas.size === 1 ? n.slice(n.indexOf(".") + 1) : n]));
}

/** The tile a source was connected from: the preset its sealed login was given as, or the one its tables say, or else
 * its connector's own. */
function tileFor(line: Line, tiles: Tile[]): Tile | undefined {
  const own = tiles.filter((tile) => tile.connector === line.connector);
  const given = own.find((tile) => tile.preset && tile.preset === line.login.how);
  if (given) return given;
  const preset = Object.entries(PRESET_TABLES).find(([, table]) => line.tables.some((tb) => tb.table === table))?.[0];
  return (preset ? own.find((tile) => tile.preset === preset) : undefined) ?? own.find((tile) => !tile.preset) ?? own[0];
}

/** Whether an app's login for a tile is sealed, before the app's install has added its source. */
function sealedFor(tile: Tile, found?: Sources): boolean {
  if (!tile.app || !tile.connector) return false;
  const expected = tile.preset ?? "typed";
  return (found?.sealed_logins ?? []).some((l) => l.set && l.source === tile.source && l.connector === tile.connector && (l.how === expected || (l.how === "env" && !tile.preset)));
}

/** A source's problem in a few words, for its tile. The engine says what went wrong in a sentence. */
const SHORT: Record<string, string> = {
  "It couldn't be reached with its login": k("Login stopped working"),
  "Its tables couldn't be listed": k("Tables can't be listed"),
  "A table the model reads is gone": k("A table is gone"),
  "A table couldn't be read": k("A table can't be read"),
  "A column the model reads is gone": k("A column is gone"),
  "Its rows didn't fit the model": k("Rows don't fit"),
  "Its time zone can't be read": k("Time zone unknown"),
};

/** What a connected tile says: its sources' first problem in a few words, or that it's connected. */
function badgeOf(lines: Line[]): { text: string; bad: boolean } {
  const failed = lines.find((l) => l.state === "failed");
  if (failed) return { text: t(SHORT[failed.problem?.what ?? ""] ?? k("Can't be read")), bad: true };
  if (lines.some((l) => l.state === "no_login")) return { text: t("No login"), bad: true };
  return { text: t("Connected"), bad: false };
}

/** Build's Sources: the board, with Import at the top right. `tile` opens a system's sheet beside it. */
export function SourcesPage({ me, onSignedOut, tile: picked }: { me: Me; onSignedOut: () => void; tile?: string }) {
  const search = useSearch();
  // Older links: `?connect=<tile>` opened a system's sheet.
  const oldTile = search.get("connect");
  useEffect(() => {
    if (oldTile) replace(`/build/connect/${encodeURIComponent(oldTile)}`);
  }, [oldTile]);

  const data = useData(onSignedOut);
  const { found, syncing } = data;
  // Files aren't a source: they're brought in, and kept in view, on Uploads.
  const drop = useSheetDrop(toUploads);

  if (data.restricted) return <Restricted needs="data" />;

  return (
    <BuildShell at="data" title={t("Sources")} actions={<>{found?.sources.length ? <SyncNow syncing={syncing} onSync={() => void data.sync()} /> : null}<ImportMenu onFiles={toUploads} /></>} loaded={Boolean(found || data.problem)}>
      {data.problem ? <p className="problem mt-4" role="alert">{data.problem}</p> : null}
      <div className={drop.over ? "sd-over" : undefined} {...drop.props}>
      <Board
        me={me}
        found={found}
        tile={picked}
        syncing={syncing}
        onSignedOut={onSignedOut}
        onChanged={data.reload}
      />
      </div>
    </BuildShell>
  );
}

function Board({ me, found, tile: picked, syncing, onSignedOut, onChanged }: {
  me: Me;
  found?: Sources;
  tile?: string;
  syncing: boolean;
  onSignedOut: () => void;
  onChanged: () => void;
}) {
  const search = useSearch();
  const asked = search.get("kind");
  const [kind, setKind] = useState<Kind | "all">(asked && KINDS.some(([id]) => id === asked) ? (asked as Kind) : "all");
  const [query, setQuery] = useState("");
  useEffect(() => {
    if (asked && KINDS.some(([id]) => id === asked)) setKind(asked as Kind);
  }, [asked]);

  const tiles = (found?.systems ?? []).map(tileOf);
  const linesOf = (tile: Tile) => (found?.sources ?? []).filter((line) => tileFor(line, tiles)?.id === tile.id);
  const q = query.trim().toLowerCase();
  const shown = tiles.filter((tile) => (kind === "all" || tile.kind === kind) && (!q || nameOf(tile).toLowerCase().includes(q)));
  // Filtered, every tile is the same size, so a short list leaves no holes.
  const sized = kind === "all" && !q;
  const open = tiles.find((tile) => tile.id === picked) ?? (picked === "other" ? OTHER : undefined);
  const close = () => navigate("/build/data");
  // A connected tile's sheet holds its sources, unless it's signing one in again or connecting another.
  const openLines = open ? linesOf(open) : [];
  const toSources = openLines.length > 0 && !["source", "new", "signed_in", "sign_in_problem"].some((p) => search.has(p));

  return (
    <div data-loaded={found ? true : undefined} data-sources={found ? found.sources.length : undefined}>
      <div className="connect-filter">
        <label className="input-wrap">
          <IconSearch size={16} aria-hidden="true" />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("Search")} aria-label={t("Search systems")} autoComplete="off" />
        </label>
        <div className="connect-chips" role="group" aria-label={t("Kinds of system")}>
          {KINDS.map(([id, label]) => (
            <button key={id} type="button" className={`connect-chip${id === kind ? " on" : ""}`} aria-pressed={id === kind} onClick={() => setKind(id)}>{t(label)}</button>
          ))}
        </div>
      </div>
      <div className="bento" aria-label={t("Systems")}>
        {!found ? null : shown.length ? (
          <>
            {shown.map((tile) => {
              const lines = linesOf(tile);
              const on = lines.length > 0 || sealedFor(tile, found);
              const badge = lines.length ? badgeOf(lines) : { text: t("Connected"), bad: false };
              return (
                <button
                  key={tile.id}
                  type="button"
                  className={`bento-tile${sized && tile.size ? ` ${tile.size}` : ""}`}
                  data-tile={tile.id}
                  data-state={tile.connector ? "live" : "soon"}
                  data-connected={on ? "" : undefined}
                  data-problem={on && badge.bad ? "" : undefined}
                  aria-label={on ? nameOf(tile) : t("Connect {name}", { name: nameOf(tile) })}
                  onClick={() => navigate(`/build/connect/${tile.id}`)}
                >
                  <Mark tile={tile} />
                  {on ? <span className={badge.bad ? "bento-on alert" : "bento-on"}>{badge.text}</span> : null}
                  <span className="bento-name">{nameOf(tile)}</span>
                </button>
              );
            })}
            {sized ? (
              <button type="button" className="bento-tile add" data-tile="other" aria-label={t("Something else")} onClick={() => navigate("/build/connect/other")}>
                <span className="glyph"><IconPlus size={16} aria-hidden="true" /></span>
                <span className="bento-name">{t("Something else")}</span>
              </button>
            ) : null}
          </>
        ) : (
          <div className="bento-empty">{t("Nothing called \"{query}\".", { query })}</div>
        )}
      </div>
      {open && toSources ? (
        <SourceSheet key={`${open.id}-sources`} me={me} tile={open} lines={openLines} syncing={syncing} onChanged={onChanged} onClose={close} />
      ) : open ? (
        <ConnectSheet key={open.id} tile={open} found={found} onConnected={onChanged} onSignedOut={onSignedOut} onClose={close} />
      ) : null}
    </div>
  );
}

/** A connected tile's sheet: each of its sources, how it's doing, Update login and how often it checks, then Sync now,
 * and Disconnect, last and quiet. Disconnecting changes the model, so it's prompted as a change and reviewed like any
 * other. */
function SourceSheet({ me, tile, lines, syncing, onChanged, onClose }: { me: Me; tile: Tile; lines: Line[]; syncing: boolean; onChanged: () => void; onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [disconnecting, setDisconnecting] = useState<string>();
  const attempt = async (call: () => Promise<unknown>) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await call();
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Frame tile={tile} onClose={onClose} label={nameOf(tile)}>
      <h2 className="h2 connect-title">{nameOf(tile)}</h2>
      {lines.map((line) => (
        <SourcePart key={line.name} tile={tile} line={line} busy={busy} onSchedule={(m) => attempt(() => manager.schedule(m, { source: line.name }))} onDisconnect={() => setDisconnecting(line.name)} />
      ))}
      {problem ? <p className="problem connect-problem" role="alert">{problem}</p> : null}
      <div className="connect-foot">
        <Button variant="primary" className="wide" disabled={busy || syncing} onClick={() => attempt(() => manager.sync())}>{syncing ? t("Syncing…") : t("Sync now")}</Button>
        {tile.app ? null : <Button variant="ghost" className="wide" onClick={() => navigate(`/build/connect/${tile.id}?new`)}>{t("Connect another")}</Button>}
      </div>
      {disconnecting ? <DescribeDialog me={me} initial={t("Disconnect {name}, and stop reading what comes from it.", { name: disconnecting })} onClose={() => setDisconnecting(undefined)} /> : null}
    </Frame>
  );
}

function SourcePart({ tile, line, busy, onSchedule, onDisconnect }: { tile: Tile; line: Line; busy: boolean; onSchedule: (minutes: number | null) => void; onDisconnect: () => void }) {
  const state =
    line.state === "healthy"
      ? t("Up to date")
      : line.state === "failed"
        ? `${line.problem?.what ?? t("It couldn't be read")}. ${line.problem?.check ?? ""}`.trim()
        : line.state === "no_login"
          ? t("Its login isn't set.")
          : t("Not read yet");
  // A login given in Sepia can be given again here; one from its variable is changed where Sepia runs.
  const relogin = line.login.from === "sealed" || line.state === "no_login";
  // What it checks on now, its own or the model's, and choosing one gives it its own.
  const schedule = String(line.schedule.every_minutes ?? "never");
  const checks = (m: number | null, label: string) => (m === null ? t("Only when asked") : t("Checks {every}", { every: lower(t(label)) }));
  return (
    <div className="connect-part" data-part="source" data-source={line.name} data-state={line.state}>
      <p className="connect-part-title">{line.name}</p>
      <p className={line.state === "failed" || line.state === "no_login" ? "small alert" : "small soft"}>{state}</p>
      <div className="source-acts">
        <Select
          size="s"
          aria-label={t("How often it checks")}
          value={schedule}
          disabled={busy}
          onChange={(v) => onSchedule(v === "never" ? null : Number(v))}
          options={[
            ...SCHEDULES.map(([m, label]) => ({ value: m === null ? "never" : String(m), label: checks(m, label) })),
            // A schedule the menus don't offer, such as one set from the command line, stays as it is.
            ...(SCHEDULES.some(([m]) => String(m ?? "never") === schedule) ? [] : [{ value: schedule, label: t("Checks {every}", { every: lower(everyLabel(line.schedule.every_minutes)) }) }]),
          ]}
        />
        {relogin ? <Link className="btn" href={`/build/connect/${tile.id}?source=${encodeURIComponent(line.name)}`}>{t("Update login")}</Link> : null}
        <span className="grow" />
        <Button variant="ghost" className="source-off" disabled={busy} onClick={onDisconnect}>{t("Disconnect")}</Button>
      </div>
    </div>
  );
}

const OTHER: Tile = { id: "other", name: k("Something else"), kind: "files" };

/** The sheet's frame: the system's mark, a close button, and what's in it. Escape closes it. */
function Frame({ tile, onClose, label, children }: { tile: Tile; onClose: () => void; label?: string; children: ReactNode }) {
  const panel = useRef<HTMLElement>(null);
  // Focus goes in once, as the sheet opens. The board passes a new onClose each time it draws, such as when its list of
  // sources reloads, and that mustn't take focus from the field someone is typing in.
  useEffect(() => {
    panel.current?.querySelector<HTMLElement>(`input, button.primary, button:not([aria-label="${t("Close")}"])`)?.focus({ preventScroll: true });
  }, []);
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !document.querySelector("[role=menu], .ui-dialog")) onClose();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [onClose]);
  return (
    <DockedSheet ref={panel} className="sheet connect-sheet" aria-label={label ?? t("Connect {name}", { name: nameOf(tile) })} data-sheet={tile.id}>
      <div className="sheet-head">
        {tile.id === "other" ? <span className="glyph"><IconPlus size={16} aria-hidden="true" /></span> : <Mark tile={tile} />}
        <span className="grow" />
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Close")} onClick={onClose} />
      </div>
      {children}
    </DockedSheet>
  );
}

function ConnectSheet(props: { tile: Tile; found?: Sources; onConnected: (change?: string) => void; onSignedOut: () => void; onClose: () => void }) {
  if (props.tile.id === "other") return <AskSheet tile={props.tile} onClose={props.onClose} />;
  if (!props.tile.connector) return <AskSheet tile={props.tile} onClose={props.onClose} soon />;
  return <LiveSheet {...props} />;
}

/** A system that's coming soon, or one that isn't on the board: asking for it reports a gap for whoever looks after the
 * model, counted with everyone else's ask for the same system. */
function AskSheet({ tile, onClose, soon }: { tile: Tile; onClose: () => void; soon?: boolean }) {
  const [which, setWhich] = useState("");
  const [asked, setAsked] = useState(false);
  const [problem, setProblem] = useState<string>();
  const ask = async (event: FormEvent) => {
    event.preventDefault();
    const system = soon ? tile.name : which.trim();
    if (!system) return;
    setProblem(undefined);
    try {
      const name = `connector_${(soon ? tile.id : system.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "")).slice(0, 50) || "other"}`;
      await tool("report_gap", { kind: "other", name: /^[a-z]/.test(name) ? name : "connector_other", what: `Connect ${system}.`.slice(0, 500), why: "Asked for in Build's Connect." });
      setAsked(true);
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <Frame tile={tile} onClose={onClose}>
      <h2 className="h2 connect-title">{nameOf(tile)}</h2>
      <form className="connect-part" onSubmit={ask}>
        {soon ? <p className="soft small">{t("Coming soon.")}</p> : (
          <Field label={t("Which system?")}>
            <TextInput value={which} onChange={(e) => setWhich(e.target.value)} maxLength={120} autoComplete="off" />
          </Field>
        )}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
        <div className="connect-foot">
          {asked ? <p className="connect-signed"><IconCheck size={16} aria-hidden="true" /><span className="grow">{t("Asked")}</span></p> : (
            <Button variant={soon ? "secondary" : "primary"} type="submit" className="wide" disabled={!soon && !which.trim()}>{t("Ask for it")}</Button>
          )}
        </div>
      </form>
    </Frame>
  );
}

type Checked = { ok: boolean; code?: string; message?: string; fix?: string; read_only?: boolean | null; names?: string[]; sealed?: boolean };

/** A live system: sign in, tick what to read, how often, Connect. Opened for a source that's connected already, from its
 * line on Data, it only signs in again: the new login is checked and sealed in place of the old, which isn't shown. */
function LiveSheet({ tile, found, onConnected, onSignedOut, onClose }: { tile: Tile; found?: Sources; onConnected: (change?: string) => void; onSignedOut: () => void; onClose: () => void }) {
  const search = useSearch();
  const returned = search.get("signed_in");
  const problemBack = search.get("sign_in_problem");
  const [name] = useState(() => {
    // An app's source has the name its pack gives it.
    if (tile.app) return tile.source!;
    const given = returned ?? search.get("source");
    return given && /^[a-z][a-z0-9_]*$/.test(given) ? given : freeName(tile.source ?? tile.id, found);
  });
  const updating = Boolean(found?.sources.some((s) => s.name === name));
  // Back from signing in with the system, whose login was checked and sealed on the way.
  const [cameBack] = useState(Boolean(returned));
  const [login, setLogin] = useState<Record<string, string>>({});
  const [entities, setEntities] = useState(ENDPOINTS);
  const [checked, setChecked] = useState<Checked | undefined>(returned && tile.app ? { ok: true, sealed: true } : undefined);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | undefined>(problemBack ?? undefined);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [every, setEvery] = useState("60");
  const [done, setDone] = useState<string>();
  const [sealed, setSealed] = useState(Boolean(returned && tile.app));
  const offered = found?.connect;
  const env = `SEPIA_SOURCE_${name.toUpperCase()}_DSN`;
  const base: SourceSettings = { name, connector: tile.connector!, ...(tile.preset ? { preset: tile.preset } : {}), ...(tile.connector === "rest" ? { entities } : {}) };
  // Where a login can't be typed here, it comes from its variable, which is checked as it is.
  const fromVariable = offered && (!offered.sealing || (tile.connector === "files" && !tile.login?.secret && !offered.files));
  // The system signs the person in itself, where Sepia's app there is set. Otherwise a token is pasted.
  const signsIn = offered?.sealing && tile.signsIn?.set ? tile.signsIn : undefined;

  const answered = (result: Checked) => {
    setChecked(result);
    if (result.ok) setPicked(new Set(result.names ?? []));
    else setProblem([result.message, result.fix].filter(Boolean).join(" "));
  };
  const run = async (call: () => Promise<Checked>) => {
    setBusy(true);
    setProblem(undefined);
    try {
      answered(await call());
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setChecked(undefined);
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const check = () => run(() => manager.checkSource(base));
  const give = (event: FormEvent) => {
    event.preventDefault();
    run(async () => {
      const result = (await manager.giveLogin({ ...base, login })) as Checked;
      // Typed values aren't kept on the page once they're sealed.
      if (result.ok) setLogin({});
      if (result.ok && (updating || tile.app)) onConnected();
      if (result.ok && result.sealed && tile.app) setSealed(true);
      return result;
    });
  };
  const signIn = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      const started = await manager.signIn({ ...base, login, origin: window.location.origin });
      window.location.assign(started.location);
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
    }
  };
  // Back from signing in with the system: read what there is to tick, or for an app's source just show it's signed in,
  // and tidy the address.
  useEffect(() => {
    if (returned || problemBack) replace(`/build/connect/${tile.id}${returned || search.get("source") ? `?source=${encodeURIComponent(name)}` : ""}`);
    if (returned && tile.app) onConnected();
    else if (returned) check();
    // Once, when the sheet opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const names = checked?.ok ? checked.names ?? [] : [];
  const labels = useMemo(() => tableLabels(names), [names]);
  const connect = async () => {
    setBusy(true);
    setProblem(undefined);
    const tables = names.filter((n) => picked.has(n));
    const shownTables = tables.map((n) => labels[n]);
    const settings: SourceSettings = {
      ...base,
      ...(tables.length < names.length ? { tables } : {}),
      ...(every === "manual" ? { manual: true } : { every_minutes: Number(every) }),
    };
    try {
      const started = (await manager.fromLive({ grow: `Model what ${tile.name} holds${shownTables.length && shownTables.length <= 8 ? `: ${shownTables.join(", ")}` : ""}.`, sources: [settings] })) as { name: string };
      setDone(started.name);
      onConnected(started.name);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  if (updating && checked?.ok && (checked.sealed || cameBack)) {
    return (
      <Frame tile={tile} onClose={onClose}>
        <div className="connect-done" data-updated={name}>
          <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
          <h2 className="h2">{t("Login updated")}</h2>
          <p className="meta">{name}</p>
          <div className="btn-row">
            <Link className="btn primary" href="/build/data">{t("Done")}</Link>
          </div>
        </div>
      </Frame>
    );
  }

  // An app's login, sealed before the app is installed: the app's install reads it.
  if (sealed && !updating) {
    return (
      <Frame tile={tile} onClose={onClose}>
        <div className="connect-done" data-sealed={name}>
          <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
          <h2 className="h2">{t("Login sealed")}</h2>
          <div className="btn-row">
            <Link className="btn primary" href={`/build/apps/${encodeURIComponent(tile.app!)}`}>{t("Install {name}", { name: tile.appName ?? tile.app! })}</Link>
            <Button onClick={onClose}>{t("Done")}</Button>
          </div>
        </div>
      </Frame>
    );
  }

  if (done) {
    return (
      <Frame tile={tile} onClose={onClose}>
        <div className="connect-done" data-connected={name}>
          <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
          <h2 className="h2">{t("{name} is connected", { name: nameOf(tile) })}</h2>
          <div className="btn-row">
            <Link className="btn primary" href={`/build/changes/${encodeURIComponent(done)}`}>{t("Review the change")}</Link>
            <Button onClick={onClose}>{t("Done")}</Button>
          </div>
        </div>
      </Frame>
    );
  }

  const signedLine = (
    <p className="connect-signed" data-signed={checked?.sealed ? "sealed" : "checked"}>
      <IconCheck size={16} aria-hidden="true" />
      <span className="grow">{checked?.read_only === true ? t("Signed in, read only") : t("Signed in")}</span>
      {!fromVariable && !signsIn ? <Button variant="ghost" onClick={() => { setChecked(undefined); setPicked(new Set()); }}>{t("Change")}</Button> : null}
    </p>
  );

  let signInPart: ReactNode;
  if (!found) {
    signInPart = <p className="meta">{t("Loading…")}</p>;
  } else if (checked?.ok) {
    signInPart = signedLine;
  } else if (fromVariable) {
    const needs = !offered!.sealing ? "SEPIA_SECRETS_KEY" : "SEPIA_FILES_ROOT";
    signInPart = (
      <>
        <p className="small connect-env">{fill(t("Set {needs} where Sepia runs to sign in here, or {env}."), { needs: <span className="source">{needs}</span>, env: <span className="source">{env}</span> })}</p>
        <Button className="wide" disabled={busy} onClick={check}>{busy ? t("Checking…") : t("Check")}</Button>
      </>
    );
  } else if (signsIn) {
    const filled = signsIn.fields.every(([f]) => tile.login?.optional?.includes(f) || login[f]?.trim());
    signInPart = (
      <form className="connect-fields" onSubmit={signIn} autoComplete="off">
        {signsIn.fields.map(([f, label]) => (
          <Field key={f} label={t(label)}>
            <TextInput value={login[f] ?? ""} onChange={(e) => setLogin({ ...login, [f]: e.target.value })} spellCheck={false} autoComplete="off" />
          </Field>
        ))}
        <Button variant="primary" type="submit" className="wide" disabled={busy || !filled}>{t("Sign in with {provider}", { provider: signsIn.with })}</Button>
      </form>
    );
  } else {
    const filled = tile.login!.fields.every(([f]) => tile.login!.optional?.includes(f) || login[f]?.trim()) && (!tile.login!.secret || login[tile.login!.secret[0]]);
    signInPart = (
      <form className="connect-fields" onSubmit={give} autoComplete="off">
        {tile.login!.fields.map(([f, label]) => (
          <Field key={f} label={t(label)}>
            <TextInput value={login[f] ?? ""} onChange={(e) => setLogin({ ...login, [f]: e.target.value })} spellCheck={false} autoComplete="off" />
          </Field>
        ))}
        {tile.login!.choice ? (
          <Field label={t(tile.login!.choice[1])}>
            <Segmented
              aria-label={t(tile.login!.choice[1])}
              value={login[tile.login!.choice[0]] ?? tile.login!.choice[2][0][0]}
              onChange={(value) => setLogin({ ...login, [tile.login!.choice![0]]: value })}
              options={tile.login!.choice[2].map(([value, label]) => ({ value, label: t(label) }))}
            />
          </Field>
        ) : null}
        {tile.login!.secret ? (
          <Field label={t(tile.login!.secret[1])}>
            <TextInput type="password" value={login[tile.login!.secret[0]] ?? ""} onChange={(e) => setLogin({ ...login, [tile.login!.secret![0]]: e.target.value })} placeholder={t("Sealed, never shown again")} autoComplete="new-password" />
          </Field>
        ) : null}
        {tile.signsIn ? <p className="small connect-env">{fill(t("A pasted token soon runs out. Set {needs} where Sepia runs to sign in with {provider}."), { needs: <span className="source">{tile.signsIn.needs.join(", ")}</span>, provider: tile.signsIn.with })}</p> : null}
        {tile.connector === "rest" ? (
          <Field label={t("Endpoints")}>
            <TextArea className="mono" rows={7} value={entities} onChange={(e) => setEntities(e.target.value)} spellCheck={false} />
          </Field>
        ) : null}
        <Button type="submit" className="wide" disabled={busy || !filled}>{busy ? t("Checking…") : t("Check")}</Button>
      </form>
    );
  }

  if (updating) {
    // An app's source, added by its install, may have no login yet.
    const first = Boolean(tile.app) && !found?.sources.find((s) => s.name === name)?.login.set;
    return (
      <Frame tile={tile} onClose={onClose}>
        <h2 className="h2 connect-title">{first ? t("Connect {name}", { name: nameOf(tile) }) : t("Update login")}</h2>
        <div className="connect-part" data-part="sign-in">
          <p className="connect-part-title">{name}</p>
          {signInPart}
        </div>
        {problem ? <p className="problem connect-problem" role="alert">{problem}</p> : null}
      </Frame>
    );
  }

  // An app's login only signs in here: what it reads, and how often, come with the app.
  if (tile.app) {
    return (
      <Frame tile={tile} onClose={onClose}>
        <h2 className="h2 connect-title">{t("Connect {name}", { name: nameOf(tile) })}</h2>
        <div className="connect-part" data-part="sign-in">
          <p className="connect-part-title">{t("Sign in")}</p>
          {signInPart}
        </div>
        {problem ? <p className="problem connect-problem" role="alert">{problem}</p> : null}
        {checked?.ok ? (
          <div className="connect-foot">
            <Link className="btn primary wide" href={`/build/apps/${encodeURIComponent(tile.app)}`}>{t("Install {name}", { name: tile.appName ?? tile.app })}</Link>
          </div>
        ) : null}
      </Frame>
    );
  }

  return (
    <Frame tile={tile} onClose={onClose}>
      <h2 className="h2 connect-title">{t("Connect {name}", { name: nameOf(tile) })}</h2>
      <div className="connect-part" data-part="sign-in">
        <p className="connect-part-title">{t("Sign in")}</p>
        {signInPart}
      </div>
      {checked?.ok ? (
        <>
          <div className="connect-part" data-part="read">
            <p className="connect-part-title">{t("Read")}</p>
            {names.length ? (
              <div className="connect-checks">
                {names.map((n) => (
                  <div key={n} className="connect-check">
                    <Checkbox checked={picked.has(n)} label={labels[n]} onChange={(on) => setPicked((was) => { const next = new Set(was); if (on) next.add(n); else next.delete(n); return next; })} />
                  </div>
                ))}
              </div>
            ) : <p className="meta">{t("Nothing to tick.")}</p>}
          </div>
          <div className="connect-part" data-part="every">
            <p className="connect-part-title">{t("How often")}</p>
            <Segmented aria-label={t("How often")} value={every} onChange={setEvery} options={EVERY.map((o) => ({ ...o, label: t(o.label) }))} />
          </div>
        </>
      ) : null}
      {problem ? <p className="problem connect-problem" role="alert">{problem}</p> : null}
      <div className="connect-foot">
        <Button variant="primary" className="wide" disabled={busy || !checked?.ok || (names.length > 0 && picked.size === 0)} onClick={connect}>{busy && checked?.ok ? t("Connecting…") : t("Connect")}</Button>
      </div>
    </Frame>
  );
}
