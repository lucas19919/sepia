// Settings' Access: people, roles and teams, each a table whose rows lead to a page of their own. What a person may read comes from their clearance alone; a role only decides the spaces on their rail.

import { useState, type FormEvent, type ReactNode } from "react";
import type { Me } from "../api";
import { formatNumber, label, levelName, plural } from "../format";
import { t } from "../i18n";
import { Link, navigate } from "../router";
import { SPACES } from "../spaces";
import { Badge, Button, Checkbox, Field, Problem, Select, TextInput } from "../ui";
import { Blank, Block, EditBlock, FactLine, RecordFrame } from "./RecordParts";
import { RowsTable, type Col } from "./RowsTable";
import { toggled } from "../values";

export type Account = { id: string; name?: string | null; kind: string; level: string; compartments: string[]; disabled: boolean; has_password: boolean; works_for?: string | null; teams: string[]; role?: string | null };
type Role = { id: string; name: string; spaces: string[]; people: string[] };
export type Team = { id: string; name: string; members: string[] };
export type AccessRead = { levels: string[]; compartments: string[]; accounts: Account[]; teams: Team[]; roles?: Role[]; sign_in?: { name: string } | null; external_ids?: Record<string, string> };
/** A change, said in a toast once it's done. It resolves to why it failed, or to nothing once it's done. */
export type Attempt = (body: Record<string, unknown>, said?: string) => Promise<string | undefined>;

export const accessHref = (sheet?: string) => `/settings?tab=access${sheet ? `&sheet=${encodeURIComponent(sheet)}` : ""}`;

/** What a form changes, why it failed, and its one button. */
function EntryForm({ submit, ready, onSubmit, onDone, children }: { submit: string; ready: boolean; onSubmit: () => Promise<string | undefined>; onDone: () => void; children: ReactNode }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const send = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    const why = await onSubmit();
    setBusy(false);
    setProblem(why);
    if (!why) onDone();
  };
  return (
    <form className="sheet-form" onSubmit={send}>
      {children}
      <Problem>{problem}</Problem>
      <div className="sheet-foot">
        <Button type="submit" className="wide" variant="primary" disabled={!ready || busy}>{submit}</Button>
      </div>
    </form>
  );
}

function Picks({ label: said, all, picked, disabled, onPick }: { label: string; all: { id: string; name: string; fixed?: boolean }[]; picked: string[]; disabled?: boolean; onPick: (id: string) => void }) {
  return (
    <div className="ui-field">
      <span className="ui-label">{said}</span>
      <div className="card connect-checks" role="group" aria-label={said}>
        {all.map((one) => (
          <div key={one.id} className="connect-check">
            <Checkbox label={one.name} disabled={disabled || one.fixed} checked={picked.includes(one.id)} onChange={() => onPick(one.id)} />
          </div>
        ))}
      </div>
    </div>
  );
}

function PersonForm({ account, all, me, attempt, onDone }: { account?: Account; all: AccessRead; me: Me; attempt: Attempt; onDone: () => void }) {
  const savedExternal = account ? (all.external_ids?.[account.id] ?? "") : "";
  const [id, setId] = useState("");
  const [name, setName] = useState(account?.name ?? "");
  const [level, setLevel] = useState(account?.level ?? all.levels[0] ?? "");
  const [compartments, setCompartments] = useState(account?.compartments ?? []);
  const [role, setRole] = useState(account?.role ?? "");
  const [external, setExternal] = useState(savedExternal);
  const [password, setPassword] = useState("");
  const self = account?.id === me.id;
  const person = !account || account.kind === "person";
  const changes = account
    ? {
        ...(level !== account.level ? { level } : {}),
        ...(compartments.join() !== account.compartments.join() ? { compartments } : {}),
        ...(person && role !== (account.role ?? "") ? { role } : {}),
        ...(person && name.trim() !== (account.name ?? "") ? { name: name.trim() } : {}),
        ...(external !== savedExternal ? { external_id: external } : {}),
        ...(password ? { password } : {}),
      }
    : {};
  const save = async () => {
    if (account) return attempt({ do: "change_account", id: account.id, ...changes }, t("Saved {name}.", { name: account.name ?? account.id }));
    const fresh = id.trim();
    const why = await attempt({ do: "add_person", id: fresh, name: name.trim(), level, compartments, password }, t("Added {name}.", { name: name.trim() || fresh }));
    return why ?? (role ? attempt({ do: "change_account", id: fresh, role }) : undefined);
  };
  return (
    <EntryForm
      submit={account ? t("Save") : t("Add person")}
      ready={account ? Object.keys(changes).length > 0 : Boolean(id.trim())}
      onSubmit={save}
      onDone={onDone}
    >
      {person ? (
        <Field label={t("Name")} hint={account ? t("Signs in as {name}", { name: account.id }) : undefined}>
          <TextInput value={name} onChange={(e) => setName(e.target.value)} maxLength={80} autoComplete="off" placeholder={account?.id ?? "Jane Doe"} />
        </Field>
      ) : null}
      {!account ? (
        <Field label={t("Username")}>
          <TextInput value={id} onChange={(e) => setId(e.target.value)} placeholder="jane.doe" autoComplete="off" />
        </Field>
      ) : null}
      <Field label={t("Clearance")}>
        <Select value={level} onChange={setLevel} options={all.levels.map((l) => ({ value: l, label: levelName(l) }))} disabled={self} />
      </Field>
      {all.compartments.length ? (
        <Picks label={t("Compartments")} all={all.compartments.map((c) => ({ id: c, name: c }))} picked={compartments} disabled={self} onPick={(c) => setCompartments((x) => toggled(x, c))} />
      ) : null}
      {person && all.roles?.length ? (
        <Field label={t("Role")}>
          <Select value={role} onChange={setRole} options={[{ value: "", label: t("No role") }, ...all.roles.map((r) => ({ value: r.id, label: r.name }))]} />
        </Field>
      ) : null}
      {account && person && all.sign_in ? (
        <Field label={t("{provider} ID", { provider: all.sign_in.name })}>
          <TextInput value={external} onChange={(e) => setExternal(e.target.value)} placeholder={t("Not linked")} />
        </Field>
      ) : null}
      {person ? (
        <Field label={account?.has_password ? t("New password") : t("Password")}>
          <TextInput type="password" value={password} onChange={(e) => setPassword(e.target.value)} placeholder={t("Min 12 characters")} autoComplete="new-password" />
        </Field>
      ) : null}
    </EntryForm>
  );
}

function RoleForm({ role, attempt, onDone }: { role?: Role; attempt: Attempt; onDone: () => void }) {
  const [id, setId] = useState("");
  const [name, setName] = useState(role?.name ?? "");
  const [spaces, setSpaces] = useState(role ? role.spaces.filter((s) => SPACES.some((known) => known.id === s)) : ["home", "decisions", "explore"]);
  const save = () =>
    role
      ? attempt({ do: "change_role", id: role.id, spaces }, t("Updated {name}.", { name: role.name }))
      : attempt({ do: "add_role", id: id.trim(), name: name.trim(), spaces }, t("Added {name}.", { name: name.trim() || id.trim() }));
  return (
    <EntryForm
      submit={role ? t("Save") : t("Add role")}
      ready={role ? spaces.slice().sort().join() !== role.spaces.slice().sort().join() : Boolean(id.trim())}
      onSubmit={save}
      onDone={onDone}
    >
      {!role ? (
        <>
          <Field label={t("Name")}><TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Receivables clerk")} autoComplete="off" /></Field>
          <Field label={t("Role ID")}><TextInput value={id} onChange={(e) => setId(e.target.value)} placeholder="clerk" autoComplete="off" /></Field>
        </>
      ) : null}
      <Picks label={t("Visible spaces")} all={SPACES.map((s) => ({ id: s.id, name: t(s.label), fixed: s.id === "home" }))} picked={spaces} onPick={(s) => setSpaces((x) => toggled(x, s))} />
    </EntryForm>
  );
}

function TeamForm({ team, all, attempt, onDone }: { team?: Team; all: AccessRead; attempt: Attempt; onDone: () => void }) {
  const [id, setId] = useState("");
  const [name, setName] = useState("");
  const [members, setMembers] = useState(team?.members ?? []);
  const was = team?.members ?? [];
  const people = all.accounts.filter((a) => a.kind === "person");
  const save = async () => {
    const which = team?.id ?? id.trim();
    if (!team) {
      const why = await attempt({ do: "add_team", id: which, name: name.trim() }, t("Added {name}.", { name: name.trim() || which }));
      if (why) return why;
    }
    for (const person of members.filter((m) => !was.includes(m))) {
      const why = await attempt({ do: "add_member", id: which, person });
      if (why) return why;
    }
    for (const person of was.filter((m) => !members.includes(m))) {
      const why = await attempt({ do: "remove_member", id: which, person });
      if (why) return why;
    }
    return undefined;
  };
  return (
    <EntryForm
      submit={team ? t("Save") : t("Add team")}
      ready={team ? members.slice().sort().join() !== was.slice().sort().join() : Boolean(id.trim())}
      onSubmit={save}
      onDone={onDone}
    >
      {!team ? (
        <>
          <Field label={t("Name")}><TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Buyers")} autoComplete="off" /></Field>
          <Field label={t("Team ID")}><TextInput value={id} onChange={(e) => setId(e.target.value)} placeholder="buyers" autoComplete="off" /></Field>
        </>
      ) : null}
      <Picks label={t("Members")} all={people.map((p) => ({ id: p.id, name: p.name ?? p.id }))} picked={members} onPick={(p) => setMembers((x) => toggled(x, p))} />
    </EntryForm>
  );
}

type Entry = { kind: "person" | "role" | "team"; id?: string };

/** Which person, role or team an address opens on its own page, or that a new one is being added. */
export function entryOf(sheet: string | null, all: AccessRead): Entry | undefined {
  const [kind, ...rest] = (sheet ?? "").split(":");
  const id = rest.join(":") || undefined;
  if (kind === "person") return !id || all.accounts.some((a) => a.id === id) ? { kind, id } : undefined;
  if (kind === "role") return !id || all.roles?.some((r) => r.id === id) ? { kind, id } : undefined;
  if (kind === "team") return !id || all.teams.some((x) => x.id === id) ? { kind, id } : undefined;
  return undefined;
}

type EntryProps = { all: AccessRead; me: Me; attempt: Attempt };

/** People as lines, each leading to their page, with what they're cleared for. */
const peopleLines = (accounts: Account[]) => accounts.map((a) => <FactLine key={a.id} name={a.name ?? a.id} href={accessHref(`person:${a.id}`)}>{levelName(a.level)}</FactLine>);

function PersonPage({ account, all, me, attempt }: EntryProps & { account: Account }) {
  const [editing, setEditing] = useState(false);
  const [problem, setProblem] = useState<string>();
  const name = account.name ?? account.id;
  const teams = all.teams.filter((team) => team.members.includes(account.id));
  const external = all.external_ids?.[account.id];
  const flip = async () => setProblem(await attempt({ do: "change_account", id: account.id, disabled: !account.disabled }, account.disabled ? t("Enabled {name}.", { name }) : t("Disabled {name}.", { name })));
  return (
    <RecordFrame
      data-loaded
      inside={accessHref()}
      title={name}
      tags={account.disabled ? <Badge>{t("Disabled")}</Badge> : null}
      sub={`${account.kind === "person" ? t("Person") : label(account.kind)} · ${account.id}`}
      moves={account.id === me.id ? null : <Button onClick={() => void flip()}>{account.disabled ? t("Enable") : t("Disable")}</Button>}
      above={problem ? <Problem>{problem}</Problem> : null}
      main={
        <EditBlock title={t("Access")} open={editing} onOpen={setEditing} form={<PersonForm account={account} all={all} me={me} attempt={attempt} onDone={() => setEditing(false)} />}>
          <FactLine name={t("Clearance")}>{levelName(account.level)}</FactLine>
          {all.compartments.length ? <FactLine name={t("Compartments")}>{account.compartments.join(", ") || t("None")}</FactLine> : null}
          {account.kind === "person" ? <FactLine name={t("Role")}>{all.roles?.find((r) => r.id === account.role)?.name ?? t("No role")}</FactLine> : null}
          {account.kind === "person" ? <FactLine name={t("Password")}>{account.has_password ? t("Set") : t("Not set")}</FactLine> : null}
          {account.kind === "person" && all.sign_in ? <FactLine name={t("{provider} ID", { provider: all.sign_in.name })}>{external ?? t("Not linked")}</FactLine> : null}
        </EditBlock>
      }
      side={account.kind === "person" ? (
        <Block title={t("Teams")} count={teams.length}>
          {teams.length ? teams.map((team) => <FactLine key={team.id} name={team.name} href={accessHref(`team:${team.id}`)}>{plural(team.members.length, t("person"), t("people"))}</FactLine>) : <Blank>{t("In no team")}</Blank>}
        </Block>
      ) : null}
    />
  );
}

function RolePage({ role, all, attempt }: EntryProps & { role: Role }) {
  const [editing, setEditing] = useState(false);
  const [problem, setProblem] = useState<string>();
  const remove = async () => {
    const why = await attempt({ do: "remove_role", id: role.id }, t("Removed {name}.", { name: role.name }));
    setProblem(why);
    if (!why) navigate(accessHref("roles"));
  };
  return (
    <RecordFrame
      data-loaded
      inside={accessHref("roles")}
      title={role.name}
      sub={`${t("Role")} · ${role.id}`}
      moves={<Button onClick={() => void remove()}>{t("Remove")}</Button>}
      above={problem ? <Problem>{problem}</Problem> : null}
      main={
        <EditBlock title={t("Access")} open={editing} onOpen={setEditing} form={<RoleForm role={role} attempt={attempt} onDone={() => setEditing(false)} />}>
          <FactLine name={t("Visible spaces")}>{spacesSaid(role)}</FactLine>
        </EditBlock>
      }
      side={
        <Block title={t("People")} count={role.people.length}>
          {role.people.length ? peopleLines(all.accounts.filter((a) => role.people.includes(a.id))) : <Blank>{t("Nobody")}</Blank>}
        </Block>
      }
    />
  );
}

function TeamPage({ team, all, attempt }: EntryProps & { team: Team }) {
  const [editing, setEditing] = useState(false);
  const [problem, setProblem] = useState<string>();
  const remove = async () => {
    const why = await attempt({ do: "remove_team", id: team.id }, t("Removed {name}.", { name: team.name }));
    setProblem(why);
    if (!why) navigate(accessHref("teams"));
  };
  return (
    <RecordFrame
      data-loaded
      inside={accessHref("teams")}
      title={team.name}
      sub={`${t("Team")} · ${team.id}`}
      moves={<Button onClick={() => void remove()}>{t("Remove")}</Button>}
      above={problem ? <Problem>{problem}</Problem> : null}
      main={
        <EditBlock title={t("Members")} filled={team.members.length > 0} open={editing} onOpen={setEditing} form={<TeamForm team={team} all={all} attempt={attempt} onDone={() => setEditing(false)} />}>
          {peopleLines(all.accounts.filter((a) => team.members.includes(a.id)))}
        </EditBlock>
      }
    />
  );
}

/** A person, a role or a team on its own page: what's set, which Edit changes, and who or what goes with it. */
export function AccessEntry({ entry, ...given }: EntryProps & { entry: Entry }) {
  const { all, me, attempt } = given;
  const account = all.accounts.find((a) => a.id === entry.id);
  const role = all.roles?.find((r) => r.id === entry.id);
  const team = all.teams.find((x) => x.id === entry.id);
  if (entry.kind === "person" && account) return <PersonPage key={account.id} account={account} {...given} />;
  if (entry.kind === "role" && role) return <RolePage key={role.id} role={role} {...given} />;
  if (entry.kind === "team" && team) return <TeamPage key={team.id} team={team} {...given} />;
  const back = () => navigate(accessHref(entry.kind === "person" ? undefined : `${entry.kind}s`));
  const title = entry.kind === "person" ? t("Add person") : entry.kind === "role" ? t("Add role") : t("Add team");
  return (
    <RecordFrame
      data-loaded
      inside={accessHref(entry.kind === "person" ? undefined : `${entry.kind}s`)}
      title={title}
      main={
        <Block title={t("Access")}>
          <div className="block-form" data-editing="">
            {entry.kind === "person" ? <PersonForm all={all} me={me} attempt={attempt} onDone={back} /> : null}
            {entry.kind === "role" ? <RoleForm attempt={attempt} onDone={back} /> : null}
            {entry.kind === "team" ? <TeamForm all={all} attempt={attempt} onDone={back} /> : null}
          </div>
        </Block>
      }
    />
  );
}

const spacesSaid = (role: Role) => SPACES.filter((s) => role.spaces.includes(s.id)).map((s) => t(s.label)).join(", ");
/** A row's name, which leads to its page. */
const named = (kind: Entry["kind"], id: string, name: string) => <Link href={accessHref(`${kind}:${id}`)}>{name}</Link>;

/** People, roles or teams in a table, each row leading to its own page. */
export function AccessTable({ view, all, others }: { view: "people" | "roles" | "teams"; all: AccessRead; /** Shows the accounts that are neither people nor agents too. */ others: boolean }) {
  const roleOf = (a: Account) => all.roles?.find((r) => r.id === a.role)?.name;
  if (view === "people") {
    const rows = all.accounts.filter((a) => a.kind === "person" || (others && a.kind !== "agent"));
    const cols: Col<Account>[] = [
      { key: "name", label: t("Name"), by: (a) => a.name ?? a.id, cell: (a) => <>{named("person", a.id, a.name ?? a.id)}{a.disabled ? <Badge>{t("Disabled")}</Badge> : null}</> },
      { key: "id", label: t("Username"), by: (a) => a.id, cell: (a) => <span className="same">{a.id}</span> },
      { key: "clearance", label: t("Clearance"), by: (a) => all.levels.indexOf(a.level), cell: (a) => [levelName(a.level), ...a.compartments].join(" · ") },
      { key: "role", label: t("Role"), by: roleOf, cell: (a) => (a.kind === "person" ? roleOf(a) : label(a.kind)) },
      { key: "teams", label: t("Teams"), by: (a) => a.teams.join(", ") || undefined, cell: (a) => a.teams.join(", ") },
    ];
    return <RowsTable label={t("People and accounts")} fill rows={rows} cols={cols} rowKey={(a) => a.id} rowName={(a) => a.name ?? a.id} attr="data-account" onOpen={(a) => navigate(accessHref(`person:${a.id}`))} empty={t("Nobody")} />;
  }
  if (view === "roles") {
    const cols: Col<Role>[] = [
      { key: "name", label: t("Name"), by: (r) => r.name, cell: (r) => named("role", r.id, r.name) },
      { key: "spaces", label: t("Visible spaces"), cell: spacesSaid },
      { key: "people", label: t("People"), number: true, by: (r) => r.people.length, cell: (r) => formatNumber(r.people.length) },
    ];
    return <RowsTable label={t("Roles")} fill rows={all.roles ?? []} cols={cols} rowKey={(r) => r.id} rowName={(r) => r.name} attr="data-role-row" onOpen={(r) => navigate(accessHref(`role:${r.id}`))} empty={t("No roles yet.")} />;
  }
  const cols: Col<Team>[] = [
    { key: "name", label: t("Name"), by: (x) => x.name, cell: (x) => named("team", x.id, x.name) },
    { key: "members", label: t("Members"), cell: (x) => x.members.join(", ") },
    { key: "people", label: t("People"), number: true, by: (x) => x.members.length, cell: (x) => formatNumber(x.members.length) },
  ];
  return <RowsTable label={t("Teams")} fill rows={all.teams} cols={cols} rowKey={(x) => x.id} rowName={(x) => x.name} attr="data-team-row" onOpen={(x) => navigate(accessHref(`team:${x.id}`))} empty={t("No teams yet.")} />;
}
