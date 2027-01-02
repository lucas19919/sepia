// Build's Sources: every system Sepia can read, as a tile. The board is the engine's connector registry
// (crates/engine/src/connectors.rs), so a new kind of system needs no change here. A login is checked, then sealed, and
// never shown again.

import { useEffect, useMemo, useState, type FormEvent, type ReactNode } from "react";
import { IconCheck, IconChevronRight, IconCloud, IconFile, IconMail, IconPlus, IconServer, IconShield, IconWebhook } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import { manager, SignedOut, tool, type Me, type SourceSettings } from "../api";
import { describe, useTry } from "../load";
import { connectedNow, connectSourceLabel } from "../apps";
import { besideHref, closeBeside, Link, navigate, openBeside, replace, useSearch } from "../router";
import { lower } from "../format";
import { Button, Checkbox, EmptyState, Field, Problem, SearchField, Segmented, Select, TextArea, TextInput } from "../ui";
import { BuildShell, Restricted } from "../components/BuildTabs";
import { DescribeDialog } from "../components/DescribeChange";
import { SyncNow, useData } from "../components/DataNow";
import { useSheetDrop } from "../components/SheetDrop";
import { Found, Reading } from "./Found";
import { ImportButton, toUploads } from "./Uploads";
import { every as everyLabel, PRESET_TABLES, SCHEDULES, type SignsIn, type Sources, type System } from "../components/Sources";
import { k, t, fill } from "../i18n";
import { Tile as BoardTile } from "../components/Tile";
import { SideSheet } from "../components/SideSheet";
import { Loading } from "../components/Loading";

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

// What an address looks like, in the field it goes in.
const EXAMPLES: Record<string, Record<string, string>> = {
  salesforce: { address: "acme.my.salesforce.com" },
  shopify: { address: "acme.myshopify.com", client: k("Not needed with an access token") },
  jira: { address: "acme.atlassian.net" },
  snowflake: { account: "acme-eu12345" },
};
const hint = (tile: Tile, field: string) => {
  const example = EXAMPLES[tile.id]?.[field];
  return example ? t(example) : tile.login?.optional?.includes(field) ? t("Optional") : undefined;
};
type Line = Sources["sources"][number];

const KINDS: [Kind | "all", string][] = [
  ["all", k("All kinds")],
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

/** How often a system just connected is read, in minutes, until somebody chooses otherwise in its sheet. */
const AT_FIRST = 60;
/** The most tables that are read without asking which. */
const MOST_UNASKED = 30;

const GLYPHS: Record<Glyph, typeof IconFile> = { file: IconFile, shield: IconShield, cloud: IconCloud, server: IconServer, mail: IconMail, webhook: IconWebhook };

/** A tile's name as shown: a system's own name as it is, and the board's own words, such as "Files", translated. */
function nameOf(tile: Tile): string {
  return tile.id === "files" || tile.id === "other" ? t(tile.name) : tile.name;
}

function Mark({ tile }: { tile: Tile }) {
  if (tile.logo) return <Logo name={tile.logo} />;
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
function tileFor(line: Pick<Line, "connector" | "login" | "tables">, tiles: Tile[]): Tile | undefined {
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
function badgeOf(lines: Line[]): { text: string; bad: boolean; decide?: boolean } {
  const failed = lines.find((l) => l.state === "failed");
  if (failed) return { text: t(SHORT[failed.problem?.what ?? ""] ?? k("Can't be read")), bad: true };
  if (lines.some((l) => l.state === "no_login")) return { text: t("No login"), bad: true };
  if (lines.some((l) => l.changed?.length)) return { text: t("Columns changed"), bad: false, decide: true };
  return { text: t("Connected"), bad: false };
}

const CHANGED = { added: k("{column} is new"), removed: k("{column} is gone"), type_changed: k("{column} has a new type") };

/** Where a system's sheet is: on Sources, or beside another page, which then needs no way on from it. */
type Place = { beside?: boolean; at: (tile: string, more?: string) => string };
const ON_SOURCES: Place = { at: (tile, more) => `/build/connect/${tile}${more ? `?${more}` : ""}` };
const BESIDE: Place = { beside: true, at: (tile, more) => besideHref(`connect/${tile}`, more) };

/** The page a sign-in with the system itself was started beside, to go back to. */
const RETURN = "sepia.connect.return";
/** The source a sign-in with the system itself was started for. Back from it, only that one goes on to be connected,
 * so a link that only looks like the way back connects nothing. */
const SIGNING_IN = "sepia.connect.signing-in";

/** What Sources opens, beside a page that needs it: `connect/imap` for one system, or `sources/mail` for those of a
 * kind to choose from. */
export function ConnectBeside({ me, at, onSignedOut }: { me: Me; at: string; onSignedOut: () => void }) {
  const { found, syncing, reload } = useData(onSignedOut);
  const [way, id = ""] = at.split("/");
  const tiles = (found?.systems ?? []).map(tileOf);
  const linesOf = (tile: Tile) => (found?.sources ?? []).filter((line) => tileFor(line, tiles)?.id === tile.id);
  const changed = () => {
    reload();
    connectedNow();
  };
  // Of a kind that apps read, such as file stores, only those an app reads.
  const kind = way === "sources" ? tiles.filter((tile) => tile.kind === id && tile.connector) : [];
  const live = kind.some((tile) => tile.app) ? kind.filter((tile) => tile.app) : kind;
  // The only one of its kind is opened at once.
  const tile = live.length === 1 && id !== "mail" ? live[0] : way === "connect" ? (id === OTHER.id ? OTHER : tiles.find((x) => x.id === id)) : undefined;
  if (tile) return <TileSheet key={tile.id} me={me} tile={tile} lines={linesOf(tile)} found={found} syncing={syncing} place={BESIDE} onChanged={changed} onSignedOut={onSignedOut} onClose={closeBeside} />;
  return (
    <SideSheet title={connectSourceLabel(way === "sources" ? id : "")} onClose={closeBeside} data-sheet={at}>
      {!found ? <Loading as="rows" /> : (
        <div className="card rows">
          {live.map((one) => {
            const on = linesOf(one).length > 0 || sealedFor(one, found);
            return (
              <button key={one.id} type="button" className="row" data-tile={one.id} onClick={() => openBeside(`connect/${one.id}`)}>
                <Mark tile={one} />
                <span className="grow row-title truncate">{nameOf(one)}</span>
                {on ? <span className="meta">{t("Connected")}</span> : null}
                <IconChevronRight size={16} className="chevron" aria-hidden="true" />
              </button>
            );
          })}
          {id === "mail" ? (
            // No mail server of the firm's own: Sepia runs one on this server, for the firm's domain.
            <button type="button" className="row" data-sepia-hosts-mail="" onClick={() => openBeside("mail-server")}>
              <span className="glyph"><IconServer size={16} aria-hidden="true" /></span>
              <span className="grow row-title truncate">{t("Sepia hosts your mail")}</span>
              <IconChevronRight size={16} className="chevron" aria-hidden="true" />
            </button>
          ) : null}
          <button type="button" className="row" data-tile="other" onClick={() => openBeside("connect/other")}>
            <span className="glyph"><IconPlus size={16} aria-hidden="true" /></span>
            <span className="grow row-title truncate">{t("Something else")}</span>
            <IconChevronRight size={16} className="chevron" aria-hidden="true" />
          </button>
        </div>
      )}
    </SideSheet>
  );
}

/** A system's sheet: its sources once it's connected, unless one is being signed in again or another connected, and
 * otherwise connecting it. */
function TileSheet({ me, tile, lines, found, syncing, place, onChanged, onSignedOut, onClose }: { me: Me; tile: Tile; lines: Line[]; found?: Sources; syncing: boolean; place: Place; onChanged: () => void; onSignedOut: () => void; onClose: () => void }) {
  const search = useSearch();
  const plain = !["source", "new", "signed_in", "sign_in_problem"].some((p) => search.has(p));
  const toSources = lines.length > 0 && plain;
  // Connected already, and what was found in it isn't added yet.
  const tiles = (found?.systems ?? []).map(tileOf);
  const waiting = plain && !tile.app ? found?.adding.find((a) => tileFor({ ...a, tables: [] }, tiles)?.id === tile.id) : undefined;
  return toSources ? (
    <SourceSheet key={`${tile.id}-sources`} me={me} tile={tile} lines={lines} syncing={syncing} place={place} onChanged={onChanged} onClose={onClose} />
  ) : (
    <ConnectSheet key={tile.id} me={me} tile={tile} found={found} waiting={waiting?.change} place={place} onConnected={onChanged} onSignedOut={onSignedOut} onClose={onClose} />
  );
}

/** Build's Sources: the board, with Import at the top right. `tile` opens a system's sheet beside it. */
export function SourcesPage({ me, onSignedOut, tile: picked }: { me: Me; onSignedOut: () => void; tile?: string }) {
  const search = useSearch();
  // Older links: `?connect=<tile>` opened a system's sheet.
  const oldTile = search.get("connect");
  useEffect(() => {
    if (oldTile) replace(`/build/connect/${encodeURIComponent(oldTile)}`);
  }, [oldTile]);
  // Back from signing in with a system that was being connected beside another page: on to there.
  useEffect(() => {
    const left = sessionStorage.getItem(RETURN);
    if (!left || !(search.has("signed_in") || search.has("sign_in_problem"))) return;
    sessionStorage.removeItem(RETURN);
    replace(`${left}&${search.toString()}`);
  });

  const asked = search.get("kind");
  const [kind, setKind] = useState<Kind | "all">(asked && KINDS.some(([id]) => id === asked) ? (asked as Kind) : "all");
  const [query, setQuery] = useState("");
  useEffect(() => {
    if (asked && KINDS.some(([id]) => id === asked)) setKind(asked as Kind);
  }, [asked]);

  const data = useData(onSignedOut);
  const { found, syncing } = data;
  const kinds = KINDS.filter(([id]) => id === "all" || id === kind || !found || (found.systems ?? []).map(tileOf).some((tile) => tile.connector && tile.kind === id));
  // Files aren't a source: they're brought in, and kept in view, on Uploads.
  const drop = useSheetDrop(toUploads);

  if (data.restricted) return <Restricted needs="data" />;

  return (
    <BuildShell at="data" view="sources" mark={<SearchField className="list-find" value={query} onChange={setQuery} placeholder={t("Search systems")}><Select className="find-kind" aria-label={t("Kinds of system")} size="s" value={kind} onChange={(v) => setKind(v as Kind | "all")} options={kinds.map(([id, label]) => ({ value: id, label: t(label) }))} /></SearchField>} actions={<>{found?.sources.length ? <SyncNow syncing={syncing} onSync={() => void data.sync()} /> : null}<ImportButton onFiles={toUploads} /></>} loaded={Boolean(found || data.problem)}>
      <Problem className="mt-4">{drop.problem ?? data.problem}</Problem>
      <div className={drop.over ? "import-over" : undefined} {...drop.props}>
      <Board
        me={me}
        found={found}
        tile={picked}
        kind={kind}
        query={query}
        syncing={syncing}
        onSignedOut={onSignedOut}
        onChanged={data.reload}
      />
      </div>
    </BuildShell>
  );
}

function Board({ me, found, tile: picked, kind, query, syncing, onSignedOut, onChanged }: {
  me: Me;
  found?: Sources;
  tile?: string;
  kind: Kind | "all";
  query: string;
  syncing: boolean;
  onSignedOut: () => void;
  onChanged: () => void;
}) {
  const tiles = (found?.systems ?? []).map(tileOf);
  const linesOf = (tile: Tile) => (found?.sources ?? []).filter((line) => tileFor(line, tiles)?.id === tile.id);
  const q = query.trim().toLowerCase();
  const shown = tiles.filter((tile) => tile.connector && (kind === "all" || tile.kind === kind) && (!q || nameOf(tile).toLowerCase().includes(q)));
  // Filtered, every tile is the same size, so a short list leaves no holes.
  const sized = kind === "all" && !q;
  const open = tiles.find((tile) => tile.id === picked) ?? (picked === "other" ? OTHER : undefined);
  const close = () => navigate("/build/data");

  return (
    <div data-loaded={found ? true : undefined} data-sources={found ? found.sources.length : undefined}>
      {!found ? <Loading as="tiles" n={12} /> : null}
      <div className="bento" aria-label={t("Systems")}>
        {!found ? null : shown.length ? (
          <>
            {shown.map((tile) => {
              const lines = linesOf(tile);
              const on = lines.length > 0 || sealedFor(tile, found);
              const badge = lines.length ? badgeOf(lines) : { text: t("Connected"), bad: false, decide: false };
              return (
                <BoardTile
                  key={tile.id}
                  mark={<Mark tile={tile} />}
                  name={nameOf(tile)}
                  label={on ? nameOf(tile) : t("Connect {name}", { name: nameOf(tile) })}
                  state={on ? { text: badge.text, as: badge.bad ? "alert" : badge.decide ? "decide" : undefined } : undefined}
                  size={sized && (tile.size === "wide" || tile.size === "big") ? tile.size : undefined}
                  data-tile={tile.id}
                  data-state="live"
                  data-connected={on ? "" : undefined}
                  data-problem={on && badge.bad ? "" : undefined}
                  onOpen={() => navigate(`/build/connect/${tile.id}`)}
                />
              );
            })}
            {sized ? (
              <BoardTile mark={<span className="glyph"><IconPlus size={16} aria-hidden="true" /></span>} name={t("Something else")} add data-tile="other" onOpen={() => navigate("/build/connect/other")} />
            ) : null}
          </>
        ) : (
          <EmptyState action={<Button onClick={() => navigate("/build/connect/other")}>{t("Ask for it")}</Button>}>{t("Nothing called \"{query}\".", { query })}</EmptyState>
        )}
      </div>
      {open ? <TileSheet me={me} tile={open} lines={linesOf(open)} found={found} syncing={syncing} place={ON_SOURCES} onChanged={onChanged} onSignedOut={onSignedOut} onClose={close} /> : null}
    </div>
  );
}

/** A connected tile's sheet: each of its sources, how it's doing, Update login and how often it checks, then Sync now,
 * and Disconnect, last and quiet. Disconnecting changes the model, so it's prompted as a change and reviewed like any
 * other. */
function SourceSheet({ me, tile, lines, syncing, place, onChanged, onClose }: { me: Me; tile: Tile; lines: Line[]; syncing: boolean; place: Place; onChanged: () => void; onClose: () => void }) {
  const { busy, problem, attempt } = useTry();
  const [disconnecting, setDisconnecting] = useState<string>();
  const act = (call: () => Promise<unknown>) =>
    attempt(async () => {
      await call();
      onChanged();
    });
  return (
    <Frame tile={tile} onClose={onClose} label={nameOf(tile)} title={nameOf(tile)}>
      {lines.map((line) => (
        <SourcePart key={line.name} line={line} relogin={place.at(tile.id, `source=${encodeURIComponent(line.name)}`)} busy={busy} onSchedule={(m) => void act(() => manager.schedule(m, { source: line.name }))} onSeen={() => void act(() => manager.columnsSeen(line.name))} onDisconnect={() => setDisconnecting(line.name)} />
      ))}
      <Problem className="mt-4">{problem}</Problem>
      <div className="sheet-foot">
        <Button variant="primary" disabled={busy || syncing} onClick={() => void act(() => manager.sync())}>{syncing ? t("Syncing…") : t("Sync now")}</Button>
        {tile.app ? null : <Button variant="ghost" onClick={() => navigate(place.at(tile.id, "new"))}>{t("Connect another")}</Button>}
      </div>
      {disconnecting ? <DescribeDialog me={me} initial={t("Disconnect {name}, and stop reading what comes from it.", { name: disconnecting })} onClose={() => setDisconnecting(undefined)} /> : null}
    </Frame>
  );
}

function SourcePart({ line, relogin, busy, onSchedule, onSeen, onDisconnect }: { line: Line; /** Where its login is given again. */ relogin: string; busy: boolean; onSchedule: (minutes: number | null) => void; onSeen: () => void; onDisconnect: () => void }) {
  const state =
    line.state === "healthy"
      ? t("Up to date")
      : line.state === "failed"
        ? `${line.problem?.what ?? t("It couldn't be read")}. ${line.problem?.check ?? ""}`.trim()
        : line.state === "no_login"
          ? t("Its login isn't set.")
          : t("Not read yet");
  // A login given in Sepia can be given again here; one from its variable is changed where Sepia runs.
  const given = line.login.from === "sealed" || line.state === "no_login";
  // What it checks on now, its own or the model's, and choosing one gives it its own.
  const schedule = String(line.schedule.every_minutes ?? "never");
  const checks = (m: number | null, label: string) => (m === null ? t("Only when asked") : t("Checks {every}", { every: lower(t(label)) }));
  return (
    <div className="connect-part" data-part="source" data-source={line.name} data-state={line.state}>
      <p className="connect-part-title">{line.name}</p>
      <p className={line.state === "failed" || line.state === "no_login" ? "small alert" : "small soft"}>{state}</p>
      {line.changed?.length ? (
        <div className="signal decide" data-columns-changed>
          <div className="grow">
            {line.changed.map((c) => (
              <p key={c.table}>{c.table}: {c.changes.map((x) => t(CHANGED[x.change], { column: x.column })).join(", ")}</p>
            ))}
          </div>
          <Button size="s" disabled={busy} onClick={onSeen}>{t("Mark as seen")}</Button>
        </div>
      ) : null}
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
        {given ? <Link className="btn" href={relogin}>{t("Update login")}</Link> : null}
        <span className="grow" />
        <Button variant="ghost" className="source-off" disabled={busy} onClick={onDisconnect}>{t("Disconnect")}</Button>
      </div>
    </div>
  );
}

const OTHER: Tile = { id: "other", name: k("Something else"), kind: "files" };

/** The sheet's frame: the system's mark, a close button, and what's in it. Escape closes it. */
function Frame({ tile, title, onClose, label, children }: { tile: Tile; title: ReactNode; onClose: () => void; label?: string; children: ReactNode }) {
  return (
    <SideSheet
      mark={tile.id === "other" ? <span className="glyph"><IconPlus size={16} aria-hidden="true" /></span> : <Mark tile={tile} />}
      title={title}
      label={label ?? t("Connect {name}", { name: nameOf(tile) })}
      first={`input, button.primary, button:not([aria-label="${t("Close")}"])`}
      onClose={onClose}
      data-sheet={tile.id}
    >
      {children}
    </SideSheet>
  );
}

function ConnectSheet(props: { me: Me; tile: Tile; found?: Sources; waiting?: string; place: Place; onConnected: () => void; onSignedOut: () => void; onClose: () => void }) {
  if (!props.tile.connector) return <AskSheet tile={props.tile} onClose={props.onClose} />;
  return <LiveSheet {...props} />;
}

/** A system Sepia doesn't read yet: asking for it reports a gap for whoever looks after the model, counted with everyone
 * else's ask for the same system. */
function AskSheet({ tile, onClose }: { tile: Tile; onClose: () => void }) {
  const [which, setWhich] = useState(tile.id === OTHER.id ? "" : tile.name);
  const [asked, setAsked] = useState(false);
  const [problem, setProblem] = useState<string>();
  const ask = async (event: FormEvent) => {
    event.preventDefault();
    const system = which.trim();
    if (!system) return;
    setProblem(undefined);
    try {
      const name = `connector_${(system.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "")).slice(0, 50) || "other"}`;
      await tool("report_gap", { kind: "other", name: /^[a-z]/.test(name) ? name : "connector_other", what: `Connect ${system}.`.slice(0, 500), why: "Asked for in Build's Connect." });
      setAsked(true);
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <Frame tile={tile} onClose={onClose} title={nameOf(tile)}>
      <form className="connect-part" onSubmit={(e) => void ask(e)}>
        <Field label={t("Which system?")}>
          <TextInput value={which} onChange={(e) => setWhich(e.target.value)} maxLength={120} autoComplete="off" />
        </Field>
        <Problem>{problem}</Problem>
        <div className="sheet-foot">
          {asked ? <p className="connect-signed"><IconCheck size={16} aria-hidden="true" /><span className="grow">{t("Asked")}</span></p> : (
            <Button variant="primary" type="submit" disabled={!which.trim()}>{t("Ask for it")}</Button>
          )}
        </div>
      </form>
    </Frame>
  );
}

type Checked = { ok: boolean; code?: string; message?: string; fix?: string; read_only?: boolean | null; names?: string[]; tables?: number; sealed?: boolean };

/** A live system: sign in, press Connect, and see what was found in it. Only one with a great many tables asks which to
 * read. Opened for a source that's connected already, from its line on Data, it only signs in again: the new login is
 * checked and sealed in place of the old, which isn't shown. */
function LiveSheet({ me, tile, found, waiting, place, onConnected, onSignedOut, onClose }: { me: Me; tile: Tile; found?: Sources; waiting?: string; place: Place; onConnected: () => void; onSignedOut: () => void; onClose: () => void }) {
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
  const [started, setStarted] = useState<string>();
  const change = started ?? waiting;
  const [sealed, setSealed] = useState(Boolean(returned && tile.app));
  const offered = found?.connect;
  const env = `SEPIA_SOURCE_${name.toUpperCase()}_DSN`;
  const base: SourceSettings = { name, connector: tile.connector!, ...(tile.preset ? { preset: tile.preset } : {}), ...(tile.connector === "rest" ? { entities } : {}) };
  // Where a login can't be typed here, it comes from its variable, which is checked as it is.
  const fromVariable = offered && (!offered.sealing || (tile.connector === "files" && !tile.login?.secret && !offered.files));
  // The system signs the person in itself, where Sepia's app there is set. Otherwise a token is pasted.
  const signsIn = offered?.sealing && tile.signsIn?.set ? tile.signsIn : undefined;

  /** Starts the change that reads what was picked, which is everything when nothing was left out. */
  const start = async (all: string[], tables: string[]) => {
    const short = tableLabels(all);
    const said = tables.length && tables.length <= 8 ? `: ${tables.map((n) => short[n]).join(", ")}` : "";
    const settings: SourceSettings = { ...base, ...(tables.length < all.length ? { tables } : {}), every_minutes: AT_FIRST };
    try {
      const began = (await manager.fromLive({ grow: `Model what ${tile.name} holds${said}.`, sources: [settings] })) as { name: string };
      setStarted(began.name);
      onConnected();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const answered = async (result: Checked, go: boolean) => {
    setChecked(result);
    if (!result.ok) return setProblem([result.message, result.fix].filter(Boolean).join(" "));
    if (updating || tile.app) return;
    const all = result.names ?? [];
    if (!all.length && !result.tables) return setProblem(t("There's nothing in it to read."));
    setPicked(new Set(all));
    if (go && all.length <= MOST_UNASKED) await start(all, all);
  };
  /** Checks a login and, unless `go` is false, goes straight on to connect it. */
  const run = async (call: () => Promise<Checked>, go = true) => {
    setBusy(true);
    setProblem(undefined);
    let result: Checked | undefined;
    try {
      result = await call();
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setChecked(undefined);
      setProblem(describe(error));
    }
    if (result) await answered(result, go);
    setBusy(false);
  };
  const check = (go = true) => run(() => manager.checkSource(base), go);
  const give = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => {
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
      const answer = await manager.signIn({ ...base, login, origin: window.location.origin });
      if (place.beside) sessionStorage.setItem(RETURN, place.at(tile.id));
      sessionStorage.setItem(SIGNING_IN, name);
      window.location.assign(answer.location);
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
    }
  };
  // Back from signing in with the system: connect it, or for an app's source just show it's signed in, and tidy the
  // address.
  useEffect(() => {
    if (returned || problemBack) replace(place.at(tile.id, returned || search.get("source") ? `source=${encodeURIComponent(name)}` : ""));
    if (returned && tile.app) onConnected();
    else if (returned) void check(sessionStorage.getItem(SIGNING_IN) === returned);
    sessionStorage.removeItem(SIGNING_IN);
    // Once, when the sheet opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const names = checked?.ok ? checked.names ?? [] : [];
  const labels = useMemo(() => tableLabels(names), [names]);
  const asks = names.length > MOST_UNASKED;
  const connect = async () => {
    setBusy(true);
    setProblem(undefined);
    await start(names, names.filter((n) => picked.has(n)));
    setBusy(false);
  };
  // An app's source, added by its install, may have no login yet.
  const first = Boolean(tile.app) && !found?.sources.find((s) => s.name === name)?.login.set;
  const goes = busy ? t("Connecting…") : t("Connect");
  const again = busy ? t("Checking…") : t("Check");

  if (updating && checked?.ok && (checked.sealed || cameBack)) {
    return (
      <Frame tile={tile} title={nameOf(tile)} onClose={onClose}>
        <div className="connect-done" data-updated={name}>
          <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
          <h2 className="h2">{t("Login updated")}</h2>
          <p className="meta">{name}</p>
          <div className="btn-row">
            <Button variant="primary" onClick={onClose}>{t("Done")}</Button>
          </div>
        </div>
      </Frame>
    );
  }

  // An app's login, sealed before the app is installed: the app's install reads it.
  if (sealed && !updating) {
    return (
      <Frame tile={tile} title={nameOf(tile)} onClose={onClose}>
        <div className="connect-done" data-sealed={name}>
          <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
          <h2 className="h2">{t("Login saved")}</h2>
          <div className="btn-row">
            {place.beside ? null : <Link className="btn primary" href={`/build/apps/${encodeURIComponent(tile.app!)}`}>{t("Install {name}", { name: tile.appName ?? tile.app! })}</Link>}
            <Button variant={place.beside ? "primary" : "secondary"} onClick={onClose}>{t("Done")}</Button>
          </div>
        </div>
      </Frame>
    );
  }

  if (change && !updating) {
    return (
      <Frame tile={tile} title={nameOf(tile)} onClose={onClose}>
        <Found key={change} me={me} change={change} system={nameOf(tile)} onAdded={() => { onConnected(); onClose(); }} onSignedOut={onSignedOut} />
      </Frame>
    );
  }
  // Signed in, and going straight on: what's found shows here as soon as it's read.
  if (busy && checked?.ok && !asks && !updating && !tile.app) return <Frame tile={tile} title={nameOf(tile)} onClose={onClose}><Reading system={nameOf(tile)} /></Frame>;

  const signedLine = (
    <p className="connect-signed" data-signed={checked?.sealed ? "sealed" : "checked"}>
      <IconCheck size={16} aria-hidden="true" />
      <span className="grow">{checked?.read_only === true ? t("Signed in, read only") : t("Signed in")}</span>
      {!fromVariable && !signsIn ? <Button variant="ghost" onClick={() => { setChecked(undefined); setPicked(new Set()); }}>{t("Change")}</Button> : null}
    </p>
  );

  let signInPart: ReactNode;
  if (!found) {
    signInPart = <Loading as="words" n={2} />;
  } else if (checked?.ok) {
    signInPart = signedLine;
  } else if (fromVariable) {
    const needs = !offered!.sealing ? "SEPIA_SECRETS_KEY" : "SEPIA_FILES_ROOT";
    signInPart = (
      <>
        <p className="small connect-env">{fill(t("Set {needs} where Sepia runs to sign in here, or {env}."), { needs: <span className="source">{needs}</span>, env: <span className="source">{env}</span> })}</p>
        <div className="sheet-foot"><Button variant="primary" disabled={busy} onClick={() => void check()}>{updating && !first ? again : goes}</Button></div>
      </>
    );
  } else if (signsIn) {
    const filled = signsIn.fields.every(([f]) => tile.login?.optional?.includes(f) || login[f]?.trim());
    signInPart = (
      <form className="stack-3" onSubmit={(e) => void signIn(e)} autoComplete="off">
        {signsIn.fields.map(([f, label]) => (
          <Field key={f} label={t(label)}>
            <TextInput value={login[f] ?? ""} onChange={(e) => setLogin({ ...login, [f]: e.target.value })} placeholder={hint(tile, f)} spellCheck={false} autoComplete="off" />
          </Field>
        ))}
        <div className="sheet-foot"><Button variant="primary" type="submit" disabled={busy || !filled}>{t("Sign in with {provider}", { provider: signsIn.with })}</Button></div>
      </form>
    );
  } else {
    const filled = tile.login!.fields.every(([f]) => tile.login!.optional?.includes(f) || login[f]?.trim()) && (!tile.login!.secret || login[tile.login!.secret[0]]);
    signInPart = (
      <form className="stack-3" onSubmit={give} autoComplete="off">
        {tile.login!.fields.map(([f, label]) => (
          <Field key={f} label={t(label)}>
            <TextInput value={login[f] ?? ""} onChange={(e) => setLogin({ ...login, [f]: e.target.value })} placeholder={hint(tile, f)} spellCheck={false} autoComplete="off" />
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
            <TextInput type="password" value={login[tile.login!.secret[0]] ?? ""} onChange={(e) => setLogin({ ...login, [tile.login!.secret![0]]: e.target.value })} placeholder={t("Saved, never shown again")} autoComplete="new-password" />
          </Field>
        ) : null}
        {tile.signsIn ? <p className="small connect-env">{fill(t("A pasted token soon runs out. Set {needs} where Sepia runs to sign in with {provider}."), { needs: <span className="source">{tile.signsIn.needs.join(", ")}</span>, provider: tile.signsIn.with })}</p> : null}
        {tile.connector === "rest" ? (
          <Field label={t("Endpoints")}>
            <TextArea className="mono" rows={7} value={entities} onChange={(e) => setEntities(e.target.value)} spellCheck={false} />
          </Field>
        ) : null}
        <div className="sheet-foot"><Button variant="primary" type="submit" disabled={busy || !filled}>{updating && !first ? again : goes}</Button></div>
      </form>
    );
  }

  if (updating) {
    return (
      <Frame tile={tile} onClose={onClose} title={first ? t("Connect {name}", { name: nameOf(tile) }) : t("Update login")}>
        <div className="connect-part" data-part="sign-in">
          <p className="connect-part-title">{name}</p>
          {signInPart}
        </div>
        <Problem className="mt-4">{problem}</Problem>
      </Frame>
    );
  }

  // An app's login only signs in here: what it reads, and how often, come with the app.
  if (tile.app) {
    return (
      <Frame tile={tile} onClose={onClose} title={t("Connect {name}", { name: nameOf(tile) })}>
        <div className="connect-part" data-part="sign-in">
          {signInPart}
        </div>
        <Problem className="mt-4">{problem}</Problem>
        {checked?.ok ? (
          <div className="sheet-foot">
            {place.beside ? <Button variant="primary" onClick={onClose}>{t("Done")}</Button> : <Link className="btn primary" href={`/build/apps/${encodeURIComponent(tile.app)}`}>{t("Install {name}", { name: tile.appName ?? tile.app })}</Link>}
          </div>
        ) : null}
      </Frame>
    );
  }

  return (
    <Frame tile={tile} onClose={onClose} title={t("Connect {name}", { name: nameOf(tile) })}>
      <div className="connect-part" data-part="sign-in">{signInPart}</div>
      {asks ? (
        <div className="connect-part" data-part="read">
          <p className="connect-part-title">{t("Read")}</p>
          <div className="card connect-checks">
            {names.map((n) => (
              <div key={n} className="connect-check">
                <Checkbox checked={picked.has(n)} label={labels[n]} onChange={(on) => setPicked((was) => { const next = new Set(was); if (on) next.add(n); else next.delete(n); return next; })} />
              </div>
            ))}
          </div>
        </div>
      ) : null}
      <Problem className="mt-4">{problem}</Problem>
      {checked?.ok && (names.length || checked.tables) ? (
        <div className="sheet-foot">
          <Button variant="primary" disabled={busy || (names.length > 0 && picked.size === 0)} onClick={() => void connect()}>{goes}</Button>
        </div>
      ) : null}
    </Frame>
  );
}
