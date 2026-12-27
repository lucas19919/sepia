// Settings' Access: people, roles and teams. A row says who or what it is, and its sheet holds everything about it, so
// the lists stay names. What a person may read comes from their clearance alone; a role only decides the spaces on
// their rail.

import { useState, type FormEvent, type ReactNode } from "react";
import { IconShieldLock, IconUser, IconUsers } from "@tabler/icons-react";
import type { Me } from "../api";
import { levelName, plural } from "../format";
import { t } from "../i18n";
import { Link, navigate, useSearch } from "../router";
import { SPACES } from "../spaces";
import { Button, Checkbox, Field, Select, TextInput } from "../ui";
import { OpenRow, SideSheet } from "./SideSheet";
import { toggled } from "../values";

export type Account = { id: string; name?: string | null; kind: string; level: string; compartments: string[]; disabled: boolean; has_password: boolean; works_for?: string | null; teams: string[]; role?: string | null };
export type Role = { id: string; name: string; spaces: string[]; people: string[] };
export type Team = { id: string; name: string; members: string[] };
export type AccessRead = { levels: string[]; compartments: string[]; accounts: Account[]; teams: Team[]; roles?: Role[]; sign_in?: { name: string } | null; external_ids?: Record<string, string> };
/** A change, said in a toast once it's done. It resolves to why it failed, or to nothing once it's done. */
export type Attempt = (body: Record<string, unknown>, said?: string) => Promise<string | undefined>;

export const accessHref = (sheet?: string) => `/settings?tab=access${sheet ? `&sheet=${encodeURIComponent(sheet)}` : ""}`;
const close = () => navigate(accessHref());
const mark = (icon: ReactNode) => <span className="glyph brand">{icon}</span>;

/** A sheet's form: what it changes, why it failed, and its one button. */
function SheetForm({ title, icon, submit, ready, onSubmit, children, after }: { title: string; icon: ReactNode; submit: string; ready: boolean; onSubmit: () => Promise<string | undefined>; children: ReactNode; after?: ReactNode }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const send = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    const why = await onSubmit();
    setBusy(false);
    setProblem(why);
    if (!why) close();
  };
  return (
    <SideSheet mark={mark(icon)} label={title} onClose={close}>
      <h2 className="h2 connect-title">{title}</h2>
      <form className="sheet-form" onSubmit={send}>
        {children}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
        <div className="connect-foot">
          <Button type="submit" className="wide" variant="primary" disabled={!ready || busy}>{submit}</Button>
          {after}
        </div>
      </form>
    </SideSheet>
  );
}

function Picks({ label, all, picked, disabled, onPick }: { label: string; all: { id: string; name: string; fixed?: boolean }[]; picked: string[]; disabled?: boolean; onPick: (id: string) => void }) {
  return (
    <div className="ui-field">
      <span className="ui-label">{label}</span>
      <div className="card connect-checks" role="group" aria-label={label}>
        {all.map((one) => (
          <div key={one.id} className="connect-check">
            <Checkbox label={one.name} disabled={disabled || one.fixed} checked={picked.includes(one.id)} onChange={() => onPick(one.id)} />
          </div>
        ))}
      </div>
    </div>
  );
}

function PersonSheet({ account, all, me, attempt }: { account?: Account; all: AccessRead; me: Me; attempt: Attempt }) {
  const savedExternal = account ? (all.external_ids?.[account.id] ?? "") : "";
  const [id, setId] = useState("");
  const [name, setName] = useState(account?.name ?? "");
  const [level, setLevel] = useState(account?.level ?? all.levels[0] ?? "");
  const [compartments, setCompartments] = useState(account?.compartments ?? []);
  const [role, setRole] = useState(account?.role ?? "");
  const [external, setExternal] = useState(savedExternal);
  const [password, setPassword] = useState("");
  const [problem, setProblem] = useState<string>();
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
  const flip = async () => {
    if (!account) return;
    setProblem(await attempt({ do: "change_account", id: account.id, disabled: !account.disabled }, account.disabled ? t("Enabled {name}.", { name: account.id }) : t("Disabled {name}.", { name: account.id })));
  };
  return (
    <SheetForm
      title={account ? (account.name ?? account.id) : t("Add person")}
      icon={<IconUser size={16} aria-hidden="true" />}
      submit={account ? t("Save") : t("Add person")}
      ready={account ? Object.keys(changes).length > 0 : Boolean(id.trim())}
      onSubmit={save}
      after={account && !self ? (
        <Button type="button" className="wide mt-2" variant="ghost" onClick={() => void flip()}>{account.disabled ? t("Enable") : t("Disable")}</Button>
      ) : null}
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
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
    </SheetForm>
  );
}

function RoleSheet({ role, attempt }: { role?: Role; attempt: Attempt }) {
  const [id, setId] = useState("");
  const [name, setName] = useState(role?.name ?? "");
  const [spaces, setSpaces] = useState(role ? role.spaces.filter((s) => SPACES.some((known) => known.id === s)) : ["home", "decisions", "explore"]);
  const save = () =>
    role
      ? attempt({ do: "change_role", id: role.id, spaces }, t("Updated {name}.", { name: role.name }))
      : attempt({ do: "add_role", id: id.trim(), name: name.trim(), spaces }, t("Added {name}.", { name: name.trim() || id.trim() }));
  return (
    <SheetForm
      title={role?.name ?? t("Add role")}
      icon={<IconShieldLock size={16} aria-hidden="true" />}
      submit={role ? t("Save") : t("Add role")}
      ready={role ? spaces.slice().sort().join() !== role.spaces.slice().sort().join() : Boolean(id.trim())}
      onSubmit={save}
      after={role ? <Button type="button" className="wide mt-2" variant="ghost" onClick={() => void attempt({ do: "remove_role", id: role.id }, t("Removed {name}.", { name: role.name })).then((why) => (why ? undefined : close()))}>{t("Remove")}</Button> : null}
    >
      {!role ? (
        <>
          <Field label={t("Name")}><TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Receivables clerk")} autoComplete="off" /></Field>
          <Field label={t("Role ID")}><TextInput value={id} onChange={(e) => setId(e.target.value)} placeholder="clerk" autoComplete="off" /></Field>
        </>
      ) : null}
      <Picks label={t("Visible spaces")} all={SPACES.map((s) => ({ id: s.id, name: t(s.label), fixed: s.id === "home" }))} picked={spaces} onPick={(s) => setSpaces((x) => toggled(x, s))} />
    </SheetForm>
  );
}

function TeamSheet({ team, all, attempt }: { team?: Team; all: AccessRead; attempt: Attempt }) {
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
    <SheetForm
      title={team?.name ?? t("Add team")}
      icon={<IconUsers size={16} aria-hidden="true" />}
      submit={team ? t("Save") : t("Add team")}
      ready={team ? members.slice().sort().join() !== was.slice().sort().join() : Boolean(id.trim())}
      onSubmit={save}
      after={team ? <Button type="button" className="wide mt-2" variant="ghost" onClick={() => void attempt({ do: "remove_team", id: team.id }, t("Removed {name}.", { name: team.name })).then((why) => (why ? undefined : close()))}>{t("Remove")}</Button> : null}
    >
      {!team ? (
        <>
          <Field label={t("Name")}><TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Buyers")} autoComplete="off" /></Field>
          <Field label={t("Team ID")}><TextInput value={id} onChange={(e) => setId(e.target.value)} placeholder="buyers" autoComplete="off" /></Field>
        </>
      ) : null}
      <Picks label={t("Members")} all={people.map((p) => ({ id: p.id, name: p.name ?? p.id }))} picked={members} onPick={(p) => setMembers((x) => toggled(x, p))} />
    </SheetForm>
  );
}

/** People, and the other accounts that aren't agents behind a toggle. Agents are looked after in Build. */
function PeopleList({ all }: { all: AccessRead }) {
  const [showOthers, setShowOthers] = useState(false);
  const people = all.accounts.filter((a) => a.kind === "person");
  const agentCount = all.accounts.filter((a) => a.kind === "agent").length;
  const others = all.accounts.filter((a) => a.kind !== "person" && a.kind !== "agent");
  return (
    <>
      <div className="card rows" aria-label={t("People and accounts")}>
        {[...people, ...(showOthers ? others : [])].map((a) => (
          <OpenRow
            key={a.id}
            data-account={a.id}
            quiet={a.disabled}
            title={a.name ?? a.id}
            sub={[levelName(a.level), (all.roles ?? []).find((r) => r.id === a.role)?.name, ...a.teams, a.kind !== "person" ? a.kind : null].filter(Boolean).join(" · ")}
            end={a.disabled ? <span className="tag">{t("Disabled")}</span> : undefined}
            onOpen={() => navigate(accessHref(`person:${a.id}`))}
          />
        ))}
      </div>
      {agentCount || others.length ? (
        <div className="settings-accounts-more quiet t-s">
          {agentCount ? <Link href="/build/agents">{plural(agentCount, t("agent"), t("agents"))}</Link> : null}
          {others.length ? (
            <Button variant="ghost" size="s" onClick={() => setShowOthers(!showOthers)}>
              {showOthers ? t("Hide other accounts") : t("Other accounts · {n}", { n: others.length })}
            </Button>
          ) : null}
        </div>
      ) : null}
    </>
  );
}

const empty = (said: string) => <div className="card rows"><div className="row soft small">{said}</div></div>;

export function AccessLists({ view, all }: { view: "people" | "roles" | "teams"; all: AccessRead }) {
  if (view === "people") return <PeopleList all={all} />;
  const roles = all.roles ?? [];
  if (view === "roles") {
    if (!roles.length) return empty(t("No roles yet."));
    return (
      <div className="card rows" aria-label={t("Roles")}>
        {roles.map((r) => (
          <OpenRow key={r.id} data-role-row={r.id} title={r.name} sub={SPACES.filter((s) => r.spaces.includes(s.id)).map((s) => t(s.label)).join(" · ")} end={<span className="meta">{plural(r.people.length, t("person"), t("people"))}</span>} onOpen={() => navigate(accessHref(`role:${r.id}`))} />
        ))}
      </div>
    );
  }
  if (!all.teams.length) return empty(t("No teams yet."));
  return (
    <div className="card rows" aria-label={t("Teams")}>
      {all.teams.map((team) => (
        <OpenRow key={team.id} data-team-row={team.id} title={team.name} sub={team.members.join(", ")} end={<span className="meta">{plural(team.members.length, t("person"), t("people"))}</span>} onOpen={() => navigate(accessHref(`team:${team.id}`))} />
      ))}
    </div>
  );
}

/** The sheet the address names: a person, a role or a team, or a new one. */
export function AccessSheet({ all, me, attempt }: { all: AccessRead; me: Me; attempt: Attempt }) {
  const at = useSearch().get("sheet") ?? "";
  const [kind, ...rest] = at.split(":");
  const id = rest.join(":");
  if (kind === "person") {
    const account = all.accounts.find((a) => a.id === id);
    return account || !id ? <PersonSheet key={at} account={account} all={all} me={me} attempt={attempt} /> : null;
  }
  if (kind === "role") {
    const role = all.roles?.find((r) => r.id === id);
    return role || !id ? <RoleSheet key={at} role={role} attempt={attempt} /> : null;
  }
  if (kind === "team") {
    const team = all.teams.find((x) => x.id === id);
    return team || !id ? <TeamSheet key={at} team={team} all={all} attempt={attempt} /> : null;
  }
  return null;
}
