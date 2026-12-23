// Build -> External tools: tools outside Sepia read the same governed data at a
// clearance someone gives them. BI & SQL over Postgres's protocol, with a service account made here; AI clients over
// MCP, with the person's own token; and the typed SDK. Only for whoever looks after the data.

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { IconCode, IconCopy, IconDatabase, IconDownload, IconEyeOff, IconRobot, IconSearch, IconX } from "@tabler/icons-react";
import { aiTokens, external, type AiClient, type AiToken, type BiAccount, type GovernedPreview, type Me, type SqlAddress } from "../api";
import { describe, useLoad } from "../load";
import { Link, navigate } from "../router";
import { ago, clearanceName, formatDate, levelName, typePlural } from "../format";
import { BuildShell, isRestricted, Restricted } from "../components/BuildTabs";
import { useNames } from "../people";
import { Button, Field, Segmented, Select, TextInput, useToast } from "../ui";
import { k, t } from "../i18n";
import { DockedSheet, DockFull } from "../components/Dock";

type Read = Awaited<ReturnType<typeof external.read>>;
type Made = Awaited<ReturnType<typeof external.make>>;
type Tokens = { tokens: AiToken[]; address?: string | null; path: string };

const HOME = "/build/tools";

/** The BI tools a connection may be for, as `crates/http/src/external.rs` knows them. */
const BI_TOOLS: [string, string][] = [
  ["power_bi", "Power BI"],
  ["metabase", "Metabase"],
  ["tableau", "Tableau"],
  ["excel", "Excel"],
  ["looker", "Looker"],
];

/** The AI clients known by name, by what a program calls itself over MCP, or what its token was named for. The longer
 * names come first, so Claude Code isn't read as Claude. */
const AI_TOOLS: [RegExp, string][] = [
  [/claude.?code/i, "Claude Code"],
  [/claude/i, "Claude"],
  [/cursor/i, "Cursor"],
  [/codex/i, "Codex"],
  [/chatgpt|openai/i, "ChatGPT"],
  [/windsurf/i, "Windsurf"],
  [/antigravity/i, "Antigravity"],
  [/gemini/i, "Gemini CLI"],
  [/visual studio code|vs.?code|copilot/i, "VS Code"],
  [/opencode/i, "OpenCode"],
  [/\bzed\b/i, "Zed"],
];

function biTool(tool?: string | null): string {
  return BI_TOOLS.find(([id]) => id === tool)?.[1] ?? t("BI & SQL");
}

function aiTool(client: AiClient): string {
  const known = (text?: string | null) => (text ? AI_TOOLS.find(([is]) => is.test(text))?.[1] : undefined);
  return known(client.client) ?? client.client ?? known(client.name) ?? t("AI client");
}

/** One connection in the list, whichever way it reads. */
type Row = { key: string; kind: "sql" | "mcp"; href: string; name: string; tool: string; person?: string | null; clearance: string; used?: string | null };

/** Where a sheet goes: `sql` for a new BI connection, `sql/<id>` for one that's made, `mcp`, `mcp/<id>` for an AI client
 * someone connected, and `sdk`. */
export function ExternalToolsPage({ me, onSignedOut, sheet, id }: { me: Me; onSignedOut: () => void; sheet?: string; id?: string }) {
  const read = useLoad<Read | { restricted: true }>(
    () =>
      external.read().catch((error) => {
        if (isRestricted(error)) return { restricted: true as const };
        throw error;
      }),
    [],
    onSignedOut,
  );
  const tokens = useLoad<Tokens>(() => aiTokens.list(), [], onSignedOut);
  const data = read.data;
  if (data && "restricted" in data) return <Restricted needs="data" />;
  const accounts = data?.accounts ?? [];
  const clients = data?.tokens ?? [];
  const client = sheet === "mcp" && id ? clients.find((c) => String(c.id) === id) : undefined;
  const all: Row[] = [
    ...accounts.map((a): Row => ({ key: a.id, kind: "sql", href: `${HOME}/sql/${encodeURIComponent(a.id)}`, name: a.name, tool: biTool(a.tool), person: a.person, clearance: clearanceName(a.level, a.compartments), used: a.used_at })),
    ...clients.map((c): Row => ({ key: `token-${c.id}`, kind: "mcp", href: `${HOME}/mcp/${c.id}`, name: c.name, tool: aiTool(c), person: c.person, clearance: clearanceName(c.level, c.compartments), used: c.used_at })),
  ];
  const account = sheet === "sql" && id ? accounts.find((a) => a.id === id) : undefined;
  return (
    <BuildShell at="tools" loaded={Boolean(data || read.problem)}>
      {read.problem ? <p className="problem mb-4" role="alert">{read.problem}</p> : null}
      <div className="x-tiles" aria-label={t("External tools")}>
        <ToolTile go="sql" icon={<IconDatabase size={18} aria-hidden="true" />} name={t("BI & SQL")} what={t("Power BI, Metabase, Tableau, Excel, Looker and psql, over PostgreSQL")} state={accounts.length ? t("{n} connected", { n: accounts.length }) : undefined} />
        <ToolTile go="mcp" icon={<IconRobot size={18} aria-hidden="true" />} name={t("AI clients")} what={t("Claude Desktop, Cursor, ChatGPT or your own agents, over MCP")} state={clients.length ? t("{n} connected", { n: clients.length }) : undefined} />
        <ToolTile go="sdk" icon={<IconCode size={18} aria-hidden="true" />} name={t("Code")} what={t("Typed clients for TypeScript and Python, made from your ontology")} quiet={t("Download")} />
      </div>
      {all.length ? <Connected all={all} open={sheet === "mcp" ? `token-${id}` : id} /> : null}
      {data && sheet === "sql" && !id ? <NewConnection read={data} me={me} onMade={read.reload} /> : null}
      {data && account ? <Connection key={account.id} account={account} people={data.people} onChanged={read.reload} /> : null}
      {data && sheet === "sql" && id && !account && !read.loading ? (
        <Sheet title={t("BI & SQL")} what={t("There's no such connection, or it's revoked already.")} icon={<IconDatabase size={16} aria-hidden="true" />}>
          {null}
        </Sheet>
      ) : null}
      {client ? <Client key={client.id} client={client} onRevoked={read.reload} /> : null}
      {sheet === "mcp" && !client && (!id || (data && !read.loading)) ? <AiClients tokens={tokens.data} /> : null}
      {sheet === "sdk" ? <Code /> : null}
    </BuildShell>
  );
}

/** Everything connected, by tool and by person. A filter shows only where there's more than one thing to pick. */
function Connected({ all, open }: { all: Row[]; open?: string }) {
  const nameOf = useNames();
  const [tool, setTool] = useState("");
  const [person, setPerson] = useState("");
  const [query, setQuery] = useState("");
  const people = useMemo(() => [...new Set(all.map((r) => r.person ?? ""))].filter(Boolean), [all]);
  const q = query.trim().toLowerCase();
  const fits = (r: Row, by: "tool" | "person" | "both") =>
    (by === "person" || !tool || r.tool === tool) &&
    (by === "tool" || !person || r.person === person) &&
    (!q || [r.name, r.tool, nameOf(r.person)].some((text) => text.toLowerCase().includes(q)));
  // Each tool's count is of what the other filters leave, so it says what picking it will show.
  const tools = [...new Set(all.map((r) => r.tool))].map((name) => ({ name, n: all.filter((r) => r.tool === name && fits(r, "person")).length, of: all.filter((r) => r.tool === name).length }));
  tools.sort((a, b) => b.of - a.of || a.name.localeCompare(b.name));
  const shown = all.filter((r) => fits(r, "both")).sort((a, b) => (b.used ?? "").localeCompare(a.used ?? "") || a.name.localeCompare(b.name));
  const chips = tools.length > 1;
  const pick = people.length > 1;
  const find = all.length > 8;
  // What was picked may have been revoked since.
  useEffect(() => {
    if (tool && !all.some((r) => r.tool === tool)) setTool("");
    if (person && !all.some((r) => r.person === person)) setPerson("");
  }, [all, tool, person]);
  return (
    <section className="x-accounts" aria-label={t("Connected")}>
      <h2 className="h2">{t("Connected")}</h2>
      {chips || pick || find ? (
        <div className="connect-filter x-filter">
          {chips ? (
            <div className="connect-chips" role="group" aria-label={t("Tool")}>
              <button type="button" className={`connect-chip${tool ? "" : " on"}`} aria-pressed={!tool} onClick={() => setTool("")}>{t("All")}</button>
              {tools.map((x) => (
                <button key={x.name} type="button" className={`connect-chip${x.name === tool ? " on" : ""}`} aria-pressed={x.name === tool} data-tool-chip={x.name} onClick={() => setTool(x.name === tool ? "" : x.name)}>
                  {x.name} <span className="num muted">{x.n}</span>
                </button>
              ))}
            </div>
          ) : null}
          {pick || find ? (
            <div className="x-filter-end">
              {pick ? <Select aria-label={t("Person")} size="s" value={person} onChange={setPerson} options={[{ value: "", label: t("Anyone") }, ...people.map((id) => ({ value: id, label: nameOf(id) })).sort((a, b) => a.label.localeCompare(b.label))]} /> : null}
              {find ? (
                <label className="input-wrap">
                  <IconSearch size={16} aria-hidden="true" />
                  <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("Search")} aria-label={t("Search connections")} autoComplete="off" />
                </label>
              ) : null}
            </div>
          ) : null}
        </div>
      ) : null}
      {shown.length ? (
        <div className="table-wrap">
          <table className="table data">
            <thead>
              <tr>
                <th>{t("Name")}</th>
                <th>{t("Tool")}</th>
                <th>{t("Person")}</th>
                <th>{t("Reads at")}</th>
                <th className="num">{t("Last used")}</th>
              </tr>
            </thead>
            <tbody>
              {shown.map((r) => (
                <tr key={r.key} className={`clickable${r.key === open ? " on" : ""}`} aria-current={r.key === open ? "true" : undefined} data-connection={r.key} onClick={() => navigate(r.href)}>
                  <td className="title"><Link href={r.href}>{r.name}</Link></td>
                  <td>
                    <span className="x-tool">
                      {r.kind === "sql" ? <IconDatabase size={16} aria-hidden="true" /> : <IconRobot size={16} aria-hidden="true" />}
                      {r.tool}
                    </span>
                  </td>
                  <td>{r.person ? nameOf(r.person) : "—"}</td>
                  <td>{r.clearance}</td>
                  <td className="num">{r.used ? ago(r.used) : t("Not yet")}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <p className="quiet">{t("No matches.")}</p>
      )}
    </section>
  );
}

function ToolTile({ go, icon, name, what, state, quiet }: { go: string; icon: ReactNode; name: string; what: string; state?: string; quiet?: string }) {
  return (
    <button type="button" className="bento-tile x-tile" data-tool={go} onClick={() => navigate(`${HOME}/${go}`)}>
      <span className="glyph">{icon}</span>
      <span className="x-tile-text">
        <span className="bento-name">{name}</span>
        <span className="small muted">{what}</span>
      </span>
      {state ? <span className="bento-on">{state}</span> : quiet ? <span className="x-tile-quiet">{quiet}</span> : null}
    </button>
  );
}

/** The sheet's frame: its title, what it is, and close. Escape closes it. */
function Sheet({ title, what, icon, children, foot }: { title: string; what: ReactNode; icon: ReactNode; children: ReactNode; foot?: ReactNode }) {
  const panel = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    panel.current?.querySelector<HTMLElement>("input:not([readonly]), button.primary")?.focus({ preventScroll: true });
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !document.querySelector("[role=menu], .ui-dialog")) navigate(HOME);
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, []);
  return (
    <DockedSheet ref={panel} className="sheet connect-sheet x-sheet" aria-label={title} data-x-sheet>
      <div className="sheet-head">
        <span className="glyph">{icon}</span>
        <h2>{title}</h2>
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Close")} onClick={() => navigate(HOME)} />
      </div>
      <p className="sheet-what">{what}</p>
      <div className="x-body stack-4">{children}</div>
      {foot ? <div className="x-foot">{foot}</div> : null}
    </DockedSheet>
  );
}

function CopyButton({ value, label }: { value: string; label: string }) {
  const toast = useToast();
  return (
    <Button
      variant="ghost"
      className="x-copy"
      icon={<IconCopy size={14} aria-hidden="true" />}
      label={label}
      onClick={() => void navigator.clipboard?.writeText(value).then(() => toast({ text: t("Copied.") }), () => undefined)}
    />
  );
}

/** A new BI connection: its name and clearance, what it will see at that clearance, and Create. */
function NewConnection({ read, me, onMade }: { read: Read; me: Me; onMade: () => void }) {
  const nameOf = useNames();
  const [tool, setTool] = useState("power_bi");
  const [person, setPerson] = useState(me.id);
  const [name, setName] = useState("");
  const [level, setLevel] = useState(() => read.levels[Math.min(1, read.levels.length - 1)] ?? "");
  const [compartments, setCompartments] = useState<string[]>([]);
  const [preview, setPreview] = useState<GovernedPreview>();
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [made, setMade] = useState<Made>();
  const asked = compartments.join(",");
  useEffect(() => {
    let current = true;
    const wait = window.setTimeout(() => {
      external.preview(level, compartments).then(
        (seen) => current && setPreview(seen),
        (error) => current && setProblem(describe(error)),
      );
    }, 150);
    return () => {
      current = false;
      window.clearTimeout(wait);
    };
    // The compartments are compared as text, so a new array with the same ones doesn't ask again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [level, asked]);
  if (made)
    return (
      <Sheet
        title={made.name}
        what={t("BI & SQL, reads at {clearance}", { clearance: clearanceName(made.level, made.compartments) })}
        icon={<IconDatabase size={16} aria-hidden="true" />}
        foot={<Button variant="primary" onClick={() => navigate(HOME)}>{t("Done")}</Button>}
      >
        <Made made={made} tool={tool} />
      </Sheet>
    );
  const create = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      const answer = await external.make({ name: name.trim(), tool, person, level, compartments });
      setMade(answer);
      onMade();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Sheet
      title={t("New BI connection")}
      what={t("A service account that reads over PostgreSQL")}
      icon={<IconDatabase size={16} aria-hidden="true" />}
      foot={
        <>
          <Button onClick={() => navigate(HOME)}>{t("Cancel")}</Button>
          <Button variant="primary" disabled={!name.trim() || busy} onClick={() => void create()}>{t("Create connection")}</Button>
        </>
      }
    >
      <div className="x-pair">
        <Field label={t("Tool")}>
          <Select value={tool} onChange={setTool} options={toolOptions()} />
        </Field>
        <Field label={t("Person")}>
          <Select value={person} onChange={setPerson} options={peopleOptions(read.people, nameOf)} />
        </Field>
      </div>
      <Field label={t("Name")}>
        <TextInput value={name} onChange={(e) => setName(e.target.value)} maxLength={80} placeholder={t("Power BI, finance")} autoComplete="off" />
      </Field>
      <Field label={t("Clearance")}>
        <Segmented value={level} onChange={setLevel} options={read.levels.map((l) => ({ value: l, label: levelName(l) }))} aria-label={t("Clearance")} />
      </Field>
      {read.compartments.length ? (
        <Field label={t("Compartments")}>
          <div className="btn-row">
            {read.compartments.map((c) => (
              <label key={c} className="setup-pick">
                <input type="checkbox" checked={compartments.includes(c)} onChange={() => setCompartments(compartments.includes(c) ? compartments.filter((x) => x !== c) : [...compartments, c])} />
                {c}
              </label>
            ))}
          </div>
        </Field>
      ) : null}
      <h3 className="x-h3">{t("What it will see")}</h3>
      {preview ? (
        <ul className="x-see" data-preview>
          {preview.types.map((seen) => (
            <li key={seen.type} data-type={seen.type}>
              <b>{typePlural(seen.type)}</b>
              <span>{seen.columns === seen.of ? t("all {n} columns", { n: seen.of }) : t("{n} of {of} columns", { n: seen.columns, of: seen.of })}</span>
              {seen.withheld.length ? <em>{t("{names} withheld", { names: seen.withheld.join(", ") })}</em> : null}
            </li>
          ))}
          {preview.hidden ? (
            <li className="x-none" data-hidden={preview.hidden}>
              <IconEyeOff size={16} aria-hidden="true" />
              <b>{preview.hidden === 1 ? t("1 type") : t("{n} types", { n: preview.hidden })}</b>
              <span>{t("not shown at {level}", { level: clearanceName(level, compartments) })}</span>
            </li>
          ) : null}
        </ul>
      ) : (
        <p className="quiet">{t("Loading…")}</p>
      )}
      <p className="meta">{t("The same guard as in the app: what's withheld here is withheld in every query it runs.")}</p>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
    </Sheet>
  );
}

function toolOptions() {
  return [...BI_TOOLS.map(([value, label]) => ({ value, label })), { value: "other", label: t("Something else") }];
}

function peopleOptions(people: string[], nameOf: (id?: string | null) => string) {
  return people.map((id) => ({ value: id, label: nameOf(id) })).sort((a, b) => a.label.localeCompare(b.label));
}

/** The address a BI tool takes in one piece, with the password, and TLS asked for when the server speaks it. */
function uri(made: Made): string {
  const { sql } = made;
  const ssl = sql.tls ? "require" : "disable";
  return `postgresql://${encodeURIComponent(made.username)}:${encodeURIComponent(made.password)}@${sql.host}:${sql.port ?? 5433}/${sql.database}?sslmode=${ssl}`;
}

const HINTS = [
  ["pbi", k("Power BI")],
  ["mb", k("Metabase")],
  ["xl", k("Excel")],
  ["psql", k("psql")],
] as const;
type Hint = (typeof HINTS)[number][0];

/** A connection just made, in the sheet it was made in: its details, the password this once, and how each tool takes
 * them. */
function Made({ made, tool }: { made: Made; tool: string }) {
  const [hint, setHint] = useState<Hint>(tool === "metabase" ? "mb" : tool === "excel" ? "xl" : tool === "power_bi" ? "pbi" : "psql");
  const sql: SqlAddress = made.sql;
  const port = String(sql.port ?? 5433);
  const rows: [string, string, boolean?][] = [
    [t("Host"), sql.host],
    [t("Port"), port],
    [t("Database"), sql.database],
    [t("Username"), made.username],
    [t("Password"), made.password, true],
  ];
  const ssl = sql.tls ? "require" : "disable";
  const toast = useToast();
  return (
    <>
      <p className="x-warn" role="status">{t("Copy the password now. It isn't shown again.")}</p>
      <dl className="x-conn" data-made={made.username}>
        {rows.map(([label, value, secret]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd className={secret ? "mono x-secret" : "mono"}>
              <span data-value={secret ? undefined : value}>{secret ? "•".repeat(20) : value}</span>
              <CopyButton value={value} label={t("Copy {what}", { what: label })} />
            </dd>
          </div>
        ))}
      </dl>
      <Button className="x-uri" icon={<IconCopy size={14} aria-hidden="true" />} onClick={() => void navigator.clipboard?.writeText(uri(made)).then(() => toast({ text: t("Copied.") }), () => undefined)}>
        {t("Copy as postgresql:// address")}
      </Button>
      {!sql.listening ? <p className="problem" role="alert">{t("Sepia's SQL server isn't running where Sepia runs, so this can't connect yet. Start Sepia without --no-sql, on a free port.")}</p> : null}
      <h3 className="x-h3">{t("In your tool")}</h3>
      <Segmented value={hint} onChange={setHint} options={HINTS.map(([value, label]) => ({ value, label: t(label) }))} aria-label={t("In your tool")} size="s" />
      <p className="x-hint soft small">
        {hint === "pbi"
          ? t("Get data, PostgreSQL database. Server is {host}:{port}, database {database}, DirectQuery or Import. Sign in with the database username and password.", { host: sql.host, port, database: sql.database })
          : hint === "mb"
            ? t("Admin, Databases, Add database, PostgreSQL. Paste the fields above, with SSL on.")
            : hint === "xl"
              ? t("Data, Get Data, From Database, From PostgreSQL Database. Excel asks for the username and password after.")
              : <code>{`psql "postgresql://${made.username}@${sql.host}:${port}/${sql.database}?sslmode=${ssl}"`}</code>}
      </p>
      <p className="meta">{sql.tls ? t("From another machine it connects only over TLS.") : t("Without TLS set up where Sepia runs, it connects only from that machine.")}</p>
    </>
  );
}

/** A BI connection that's made: its tool and whose it is, which may change, what it reads at, when it last read, its
 * reads in the audit log, and Revoke. */
function Connection({ account, people, onChanged }: { account: BiAccount; people: string[]; onChanged: () => void }) {
  const nameOf = useNames();
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const revoke = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await external.revoke(account.id);
      onChanged();
      navigate(HOME);
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
    }
  };
  const change = async (what: { tool?: string; person?: string }) => {
    setProblem(undefined);
    try {
      await external.change(account.id, what);
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  // Whoever it belongs to may have left since, and is still named.
  const owners = account.person && !people.includes(account.person) ? [...people, account.person] : people;
  const made = account.made_by
    ? t("BI & SQL, made by {who} on {date}", { who: nameOf(account.made_by), date: formatDate(account.made_at) })
    : t("BI & SQL, made on {date}", { date: formatDate(account.made_at) });
  return (
    <Sheet title={account.name} what={made} icon={<IconDatabase size={16} aria-hidden="true" />} foot={<Button variant="danger" disabled={busy} onClick={() => void revoke()}>{t("Revoke")}</Button>}>
      <div className="x-pair">
        <Field label={t("Tool")}>
          <Select value={account.tool ?? "other"} onChange={(tool) => void change({ tool })} options={toolOptions()} />
        </Field>
        <Field label={t("Person")}>
          <Select value={account.person ?? ""} placeholder={t("Pick a person")} onChange={(person) => void change({ person })} options={peopleOptions(owners, nameOf)} />
        </Field>
      </div>
      <dl className="pairs x-pairs" data-account-sheet={account.id}>
        <dt>{t("Reads at")}</dt>
        <dd>{clearanceName(account.level, account.compartments)}</dd>
        <dt>{t("Username")}</dt>
        <dd className="mono">{account.id}</dd>
        <dt>{t("Last used")}</dt>
        <dd>{account.used_at ? ago(account.used_at) : t("Not yet")}</dd>
        <dt>{t("Reads today")}</dt>
        <dd>{account.reads_today === 1 ? t("1 query") : t("{n} queries", { n: account.reads_today })}</dd>
      </dl>
      <a className="x-link" href={`/api/audit/export?actor=${encodeURIComponent(account.id)}`} download={`sepia-audit-${account.id}.ndjson`} data-audit={account.id}>
        <IconDownload size={14} aria-hidden="true" />
        {t("Its reads in the audit log")}
      </a>
      <p className="meta">{t("Revoking stops new queries at once. Reports built on it stop refreshing.")}</p>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
    </Sheet>
  );
}

/** An AI client someone connected with their own token: which program, whose, when it was last used, and Revoke. */
function Client({ client, onRevoked }: { client: AiClient; onRevoked: () => void }) {
  const nameOf = useNames();
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const revoke = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await external.revokeToken(client.id);
      onRevoked();
      navigate(HOME);
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
    }
  };
  return (
    <Sheet title={client.name} what={aiTool(client)} icon={<IconRobot size={16} aria-hidden="true" />} foot={<Button variant="danger" disabled={busy} onClick={() => void revoke()}>{t("Revoke")}</Button>}>
      <dl className="pairs x-pairs" data-client-sheet={client.id}>
        <dt>{t("Acts as")}</dt>
        <dd>{nameOf(client.person)}</dd>
        <dt>{t("Reads at")}</dt>
        <dd>{clearanceName(client.level, client.compartments)}</dd>
        <dt>{t("Token")}</dt>
        <dd className="mono">…{client.last_four}</dd>
        <dt>{t("Made")}</dt>
        <dd>{formatDate(client.made_at)}</dd>
        <dt>{t("Last used")}</dt>
        <dd>{client.used_at ? ago(client.used_at) : t("Not yet")}</dd>
      </dl>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
    </Sheet>
  );
}

/** AI clients: Sepia's MCP address, a config to paste, and where the person makes their own token. */
function AiClients({ tokens }: { tokens?: Tokens }) {
  const toast = useToast();
  const address = tokens?.address ?? `${window.location.origin}${tokens?.path ?? "/api/mcp"}`;
  const config = JSON.stringify({ mcpServers: { sepia: { url: address, headers: { Authorization: "Bearer <your token>" } } } }, null, 2);
  return (
    <Sheet
      title={t("AI clients")}
      what={t("Over MCP, acting as the person whose token it has")}
      icon={<IconRobot size={16} aria-hidden="true" />}
      foot={<Link className="btn primary" href="/settings">{t("Make a token")}</Link>}
    >
      <Field label={t("Address")}>
        <div className="x-line mono" data-mcp-address>
          <span className="grow">{address}</span>
          <CopyButton value={address} label={t("Copy the address")} />
        </div>
      </Field>
      <h3 className="x-h3">{t("For Claude Desktop or Cursor")}</h3>
      <pre className="x-code">{config}</pre>
      <Button className="x-uri" icon={<IconCopy size={14} aria-hidden="true" />} onClick={() => void navigator.clipboard?.writeText(config).then(() => toast({ text: t("Copied.") }), () => undefined)}>
        {t("Copy")}
      </Button>
      <p className="meta">{t("The token is yours, made in Settings, Me. The AI then reads and acts only as you may.")}</p>
    </Sheet>
  );
}

/** Code: the typed SDK, made for the reader, so it names only what they may read and run. */
function Code() {
  const about = t("A typed client that calls Sepia with an account's token. It names only what you may read and do.");
  return (
    <Sheet title={t("Code")} what={t("A typed client for your ontology, with no dependencies")} icon={<IconCode size={16} aria-hidden="true" />}>
      <div className="x-two">
        <a className="btn" href="/api/sdk?lang=ts" download="sepia_client.ts" title={about} data-sdk="ts">
          <IconDownload size={16} aria-hidden="true" />
          {t("TypeScript")}
        </a>
        <a className="btn" href="/api/sdk?lang=py" download="sepia_client.py" title={about} data-sdk="py">
          <IconDownload size={16} aria-hidden="true" />
          {t("Python")}
        </a>
      </div>
      <pre className="x-code">{`const sepia = new Sepia(url, token);\nconst late = await sepia.invoices.query({ status: "overdue" });`}</pre>
      <p className="meta">{t("Made from the ontology as it is now. Download it again after a change is published.")}</p>
    </Sheet>
  );
}
