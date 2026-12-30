// Settings' Access: people, roles and teams, each a table whose rows lead to a page of their own. What a person may read comes
// from their own clearance alone. A role decides the spaces on their rail, and what someone added in it starts with.

import { useState, type FormEvent, type ReactNode } from "react";
import type { Me } from "../api";
import { formatNumber, label, levelName, plural } from "../format";
import { t } from "../i18n";
import { Link, navigate } from "../router";
import { SPACES } from "../spaces";
import { Badge, Button, Checkbox, Field, Problem, Select, TextInput } from "../ui";
import { CopyButton } from "./Copy";
import { Blank, Block, EditBlock, FactLine, RecordFrame } from "./RecordParts";
import { RowsTable, type Col } from "./RowsTable";
import { toggled } from "../values";

export type Account = { id: string; name?: string | null; kind: string; level: string; compartments: string[]; disabled: boolean; has_password: boolean; works_for?: string | null; teams: string[]; role?: string | null };
type Role = { id: string; name: string; spaces: string[]; people: string[]; /** What someone added in it may read. */ level?: string | null; compartments?: string[] };
export type Team = { id: string; name: string; members: string[] };
export type AccessRead = { levels: string[]; compartments: string[]; accounts: Account[]; teams: Team[]; roles?: Role[]; sign_in?: { name: string } | null; external_ids?: Record<string, string> };
/** A change, said in a toast once it's done, with its answer handed on. It resolves to why it failed, or to nothing once
 * it's done. */
export type Attempt = (body: Record<string, unknown>, said?: string, onDone?: (answer: Record<string, unknown>) => void) => Promise<string | undefined>;
/** A link someone chooses their password on, which only the answer to making it has. */
type Invited = { id: string; link: string; days: number };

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

/** What someone added in a role may read: what the role gives, or the model's least. */
const readsIn = (role: Role | undefined, all: AccessRead) => ({ level: role?.level && all.levels.includes(role.level) ? role.level : all.levels[0] ?? "", compartments: (role?.compartments ?? []).filter((c) => all.compartments.includes(c)) });
const readsSaid = (reads: { level: string; compartments: string[] }) => [levelName(reads.level), ...reads.compartments].join(" · ");
const roleOptions = (all: AccessRead) => [{ value: "", label: t("No role") }, ...(all.roles ?? []).map((r) => ({ value: r.id, label: r.name }))];

const NO_ROLE = "none";

/** Adding someone: their name and their role, which says what they may read, or without one that itself. They choose
 * their password on a link. */
function NewPerson({ all, attempt, onAdded }: { all: AccessRead; attempt: Attempt; onAdded: (made: Invited) => void }) {
  const [name, setName] = useState("");
  const roles = all.roles ?? [];
  // Nothing is picked for them, since the first role there is may be one that reads everything.
  const [role, setRole] = useState(roles.length ? "" : NO_ROLE);
  const [level, setLevel] = useState(all.levels[0] ?? "");
  const [compartments, setCompartments] = useState<string[]>([]);
  const reads = readsIn(roles.find((r) => r.id === role), all);
  const save = () => attempt({ do: "add_person", name: name.trim(), ...(role === NO_ROLE ? { level, compartments } : { role }), invite: true }, undefined, (made) => onAdded({ id: String(made.added), link: String(made.link), days: Number(made.days) }));
  return (
    <EntryForm submit={t("Add person")} ready={Boolean(name.trim() && role)} onSubmit={save} onDone={() => undefined}>
      <Field label={t("Name")}>
        <TextInput value={name} onChange={(e) => setName(e.target.value)} maxLength={80} autoComplete="off" placeholder="Jane Doe" />
      </Field>
      {roles.length ? (
        <Field label={t("Role")} hint={role && role !== NO_ROLE ? t("Can read {what}", { what: readsSaid(reads) }) : undefined}>
          <Select value={role} onChange={setRole} options={[...roles.map((r) => ({ value: r.id, label: r.name })), { value: NO_ROLE, label: t("No role") }]} />
        </Field>
      ) : null}
      {role === NO_ROLE ? <Reads all={all} level={level} compartments={compartments} onLevel={setLevel} onCompartments={setCompartments} /> : null}
    </EntryForm>
  );
}

/** Someone's link, shown this once, to send them. */
function InviteLink({ made, onDone }: { made: Invited; onDone: () => void }) {
  const link = `${window.location.origin}${made.link}`;
  return (
    <div className="sheet-form" data-invite={made.id}>
      <Field label={t("Send them this link")} hint={t("Works once, for {n} days. It isn't shown again.", { n: made.days })}>
        <div className="token-copy">
          <p className="token-code">{link}</p>
          <CopyButton value={link} label={t("Copy link")} />
        </div>
      </Field>
      <div className="sheet-foot"><Button className="wide" variant="primary" onClick={onDone}>{t("Done")}</Button></div>
    </div>
  );
}

function PersonForm({ account, all, me, attempt, onDone }: { account: Account; all: AccessRead; me: Me; attempt: Attempt; onDone: () => void }) {
  const savedExternal = all.external_ids?.[account.id] ?? "";
  const [name, setName] = useState(account.name ?? "");
  const [level, setLevel] = useState(account.level);
  const [compartments, setCompartments] = useState(account.compartments);
  const [role, setRole] = useState(account.role ?? "");
  const [external, setExternal] = useState(savedExternal);
  const self = account.id === me.id;
  const person = account.kind === "person";
  const changes = {
    ...(level !== account.level ? { level } : {}),
    ...(compartments.slice().sort().join() !== account.compartments.slice().sort().join() ? { compartments } : {}),
    ...(person && role !== (account.role ?? "") ? { role } : {}),
    ...(person && name.trim() !== (account.name ?? "") ? { name: name.trim() } : {}),
    ...(external !== savedExternal ? { external_id: external } : {}),
  };
  const save = () => attempt({ do: "change_account", id: account.id, ...changes }, t("Saved {name}.", { name: account.name ?? account.id }));
  // Another role shows what it gives, before anything is saved. Nobody changes what they may read themselves.
  const change = (id: string) => {
    setRole(id);
    const next = all.roles?.find((r) => r.id === id);
    if (self || !next?.level) return;
    const reads = readsIn(next, all);
    setLevel(reads.level);
    setCompartments(reads.compartments);
  };
  return (
    <EntryForm submit={t("Save")} ready={Object.keys(changes).length > 0} onSubmit={save} onDone={onDone}>
      {person ? (
        <Field label={t("Name")}>
          <TextInput value={name} onChange={(e) => setName(e.target.value)} maxLength={80} autoComplete="off" placeholder={account.id} />
        </Field>
      ) : null}
      {person && all.roles?.length ? (
        <Field label={t("Role")}>
          <Select value={role} onChange={change} options={roleOptions(all)} />
        </Field>
      ) : null}
      <Reads all={all} level={level} compartments={compartments} disabled={self} onLevel={setLevel} onCompartments={setCompartments} />
      {person && all.sign_in ? (
        <Field label={t("{provider} ID", { provider: all.sign_in.name })}>
          <TextInput value={external} onChange={(e) => setExternal(e.target.value)} placeholder={t("Not linked")} />
        </Field>
      ) : null}
    </EntryForm>
  );
}

/** What someone may read, or what a role gives: a level, and the model's compartments where it has any. */
function Reads({ all, level, compartments, disabled, onLevel, onCompartments }: { all: AccessRead; level: string; compartments: string[]; disabled?: boolean; onLevel: (level: string) => void; onCompartments: (compartments: string[]) => void }) {
  return (
    <>
      <Field label={t("Can read")}>
        <Select value={level} onChange={onLevel} options={all.levels.map((l) => ({ value: l, label: levelName(l) }))} disabled={disabled} />
      </Field>
      {all.compartments.length ? (
        <Picks label={t("Compartments")} all={all.compartments.map((c) => ({ id: c, name: c }))} picked={compartments} disabled={disabled} onPick={(c) => onCompartments(toggled(compartments, c))} />
      ) : null}
    </>
  );
}

function RoleForm({ role, all, attempt, onDone }: { role?: Role; all: AccessRead; attempt: Attempt; onDone: () => void }) {
  const was = readsIn(role, all);
  const [name, setName] = useState(role?.name ?? "");
  const [level, setLevel] = useState(was.level);
  const [compartments, setCompartments] = useState(was.compartments);
  const [spaces, setSpaces] = useState(role ? role.spaces.filter((s) => SPACES.some((known) => known.id === s)) : ["home", "decisions", "explore"]);
  const sorted = (list: string[]) => list.slice().sort().join();
  const changed = !role || name.trim() !== role.name || level !== was.level || sorted(compartments) !== sorted(was.compartments) || sorted(spaces) !== sorted(role.spaces);
  const save = () => {
    const body = { name: name.trim(), level, compartments, spaces };
    return attempt(role ? { do: "change_role", id: role.id, ...body } : { do: "add_role", ...body }, t(role ? "Updated {name}." : "Added {name}.", { name: name.trim() }));
  };
  return (
    <EntryForm submit={role ? t("Save") : t("Add role")} ready={changed && Boolean(name.trim())} onSubmit={save} onDone={onDone}>
      <Field label={t("Name")}><TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Receivables clerk")} autoComplete="off" /></Field>
      <Reads all={all} level={level} compartments={compartments} onLevel={setLevel} onCompartments={setCompartments} />
      <Picks label={t("Visible spaces")} all={SPACES.map((s) => ({ id: s.id, name: t(s.label), fixed: s.id === "home" }))} picked={spaces} onPick={(s) => setSpaces((x) => toggled(x, s))} />
      {role?.people.length ? <p className="meta">{t("What it can read is for people added from now on.")}</p> : null}
    </EntryForm>
  );
}

function TeamForm({ team, all, attempt, onDone }: { team?: Team; all: AccessRead; attempt: Attempt; onDone: () => void }) {
  const [name, setName] = useState("");
  const [members, setMembers] = useState(team?.members ?? []);
  const was = team?.members ?? [];
  const people = all.accounts.filter((a) => a.kind === "person");
  const save = async () => {
    let which = team?.id ?? "";
    if (!team) {
      const why = await attempt({ do: "add_team", name: name.trim() }, t("Added {name}.", { name: name.trim() }), (made) => { which = String(made.added); });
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
    <EntryForm submit={team ? t("Save") : t("Add team")} ready={team ? members.slice().sort().join() !== was.slice().sort().join() : Boolean(name.trim())} onSubmit={save} onDone={onDone}>
      {!team ? <Field label={t("Name")}><TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Buyers")} autoComplete="off" /></Field> : null}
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
  const [made, setMade] = useState<Invited>();
  const name = account.name ?? account.id;
  const self = account.id === me.id;
  const teams = all.teams.filter((team) => team.members.includes(account.id));
  const external = all.external_ids?.[account.id];
  const invite = async () => setProblem(await attempt({ do: "invite", id: account.id }, undefined, (answer) => setMade({ id: account.id, link: String(answer.link), days: Number(answer.days) })));
  const flip = async () => setProblem(await attempt({ do: "change_account", id: account.id, disabled: !account.disabled }, account.disabled ? t("Enabled {name}.", { name }) : t("Disabled {name}.", { name })));
  return (
    <RecordFrame
      data-loaded
      inside={accessHref()}
      title={name}
      tags={account.disabled ? <Badge>{t("Disabled")}</Badge> : null}
      sub={`${account.kind === "person" ? t("Person") : label(account.kind)} · ${account.id}`}
      moves={self ? null : (
        <>
          {account.kind === "person" && !account.disabled ? <Button onClick={() => void invite()}>{account.has_password ? t("Reset password") : t("New link")}</Button> : null}
          <Button onClick={() => void flip()}>{account.disabled ? t("Enable") : t("Disable")}</Button>
        </>
      )}
      above={problem ? <Problem>{problem}</Problem> : null}
      main={made ? (
        <Block title={t("Access")}><div className="block-form"><InviteLink made={made} onDone={() => setMade(undefined)} /></div></Block>
      ) : (
        <EditBlock title={t("Access")} open={editing} onOpen={setEditing} form={<PersonForm account={account} all={all} me={me} attempt={attempt} onDone={() => setEditing(false)} />}>
          {account.kind === "person" ? <FactLine name={t("Role")}>{all.roles?.find((r) => r.id === account.role)?.name ?? t("No role")}</FactLine> : null}
          <FactLine name={t("Can read")}>{readsSaid(account)}</FactLine>
          {account.kind === "person" ? <FactLine name={t("Password")}>{account.has_password ? t("Chosen") : t("Not chosen yet")}</FactLine> : null}
          {account.kind === "person" && all.sign_in ? <FactLine name={t("{provider} ID", { provider: all.sign_in.name })}>{external ?? t("Not linked")}</FactLine> : null}
        </EditBlock>
      )}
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
        <EditBlock title={t("Access")} open={editing} onOpen={setEditing} form={<RoleForm role={role} all={all} attempt={attempt} onDone={() => setEditing(false)} />}>
          <FactLine name={t("Can read")}>{readsSaid(readsIn(role, all))}</FactLine>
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
  const { all, attempt } = given;
  const [made, setMade] = useState<Invited>();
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
            {made ? <InviteLink made={made} onDone={() => navigate(accessHref(`person:${made.id}`))} /> : entry.kind === "person" ? <NewPerson all={all} attempt={attempt} onAdded={setMade} /> : null}
            {entry.kind === "role" ? <RoleForm all={all} attempt={attempt} onDone={back} /> : null}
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
      { key: "name", label: t("Name"), by: (a) => a.name ?? a.id, cell: (a) => <>{named("person", a.id, a.name ?? a.id)}{a.disabled ? <> <Badge>{t("Disabled")}</Badge></> : null}{!a.disabled && a.kind === "person" && !a.has_password && !all.sign_in ? <> <Badge>{t("Invited")}</Badge></> : null}</> },
      { key: "id", label: t("Username"), by: (a) => a.id, cell: (a) => <span className="same">{a.id}</span> },
      { key: "role", label: t("Role"), by: roleOf, cell: (a) => (a.kind === "person" ? roleOf(a) : label(a.kind)) },
      { key: "clearance", label: t("Can read"), by: (a) => all.levels.indexOf(a.level), cell: readsSaid },
      { key: "teams", label: t("Teams"), by: (a) => a.teams.join(", ") || undefined, cell: (a) => a.teams.join(", ") },
    ];
    return <RowsTable label={t("People and accounts")} fill rows={rows} cols={cols} rowKey={(a) => a.id} rowName={(a) => a.name ?? a.id} attr="data-account" onOpen={(a) => navigate(accessHref(`person:${a.id}`))} empty={t("Nobody")} />;
  }
  if (view === "roles") {
    const cols: Col<Role>[] = [
      { key: "name", label: t("Name"), by: (r) => r.name, cell: (r) => named("role", r.id, r.name) },
      { key: "reads", label: t("Can read"), cell: (r) => readsSaid(readsIn(r, all)) },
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
