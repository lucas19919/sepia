// Settings. Me is everyone's own: where their notices go, and their accounts on the channels the firm set up. Someone
// who may manage also has Firm (the firm's profile its documents show), Access (sign-in, the directory, people, roles and teams), Routing, AI & Spend, and Channels. Each chat,
// model and sign-in is set up from its tile's sheet (`components/Setups.tsx`), with its keys pasted once and sealed. Every change is on the record. A role decides which spaces a person's rail shows, and nothing
// they may read: the guard decides that from their clearance alone.

import { ColumnTop, useColumnFolded } from "../components/ColumnFold";
import { useEffect, useId, useState, type FormEvent, type ReactNode } from "react";
import { IconAdjustmentsHorizontal, IconBuilding, IconMessage, IconPlus, IconRoute, IconShieldLock, IconSparkles, IconTrash, IconUser } from "@tabler/icons-react";
import { agents, settings, setups, type Me } from "../api";
import { describe, useLoad } from "../load";
import { Link, replace, useSearch } from "../router";
import { label, levelName, plural, typePlural } from "../format";
import { k, t } from "../i18n";
import { Button, Checkbox, Chip, Combobox, Dialog, Field, PageHead, Popover, Select, TextInput, useToast } from "../ui";
import { NotificationSettings } from "../components/NotificationSettings";
import { MyAccounts } from "../components/MyAccounts";
import { YourAI } from "../components/YourAI";
import { YourMail } from "../components/YourMail";
import { LanguageSetting } from "../components/LanguageSetting";
import { NameSetting } from "../components/NameSetting";
import { ProvidersBoard } from "../components/Providers";
import { AuditBoard, ChannelsBoard, SignInBoard, setupFromAddress } from "../components/Setups";
import type { SetupsRead } from "../components/SetupSpecs";
import { DirectoryView } from "../components/Directory";
import { SpendSettings, type SpendRead } from "../components/SpendSettings";
import { FirmProfile, type Firm } from "../components/FirmProfile";
import { SPACES } from "../spaces";

type Account = { id: string; name?: string | null; kind: string; level: string; compartments: string[]; disabled: boolean; has_password: boolean; works_for?: string | null; teams: string[]; role?: string | null };
type Role = { id: string; name: string; spaces: string[]; people: string[] };
type Team = { id: string; name: string; members: string[] };
type Endpoint = { name: string; url: string; model: string; runs: string; highest_level: string; compartments?: string[]; key_env?: string | null; key_is_set?: boolean | null; jobs: string[] };
type SignInSetup = { name: string; issuer: string; client_id: string; claim: string; redirect: string; secret_env?: string | null; secret_is_set?: boolean | null };
type Route = { rule: string; meaning: string; severity?: string | null; owner_kind?: string | null; owner?: string | null; due_days?: number | null };
type Read = { levels: string[]; compartments: string[]; accounts: Account[]; teams: Team[]; endpoints: Endpoint[]; jobs: { job: string; endpoint: string }[]; sign_in?: SignInSetup | null; external_ids?: Record<string, string>; routing?: Route[]; spend?: SpendRead; roles?: Role[]; firm?: Firm };

type SettingsTab = "me" | "firm" | "channels" | "ai" | "access" | "routing";
type ListedAgent = {
  id: string;
  enabled: boolean;
  handles?: string[];
  trigger?: { flags?: string[] } | null;
  spend?: { this_month: { amount: number; currency: string }; most_per_month?: { amount: number; currency: string } | null; reached?: boolean };
};
/** A change, said in a toast once it's done. It resolves to why it failed, or to nothing once it's done. */
type Attempt = (body: Record<string, unknown>, said?: string) => Promise<string | undefined>;
type Change = (body: Record<string, unknown>, said?: string) => Promise<boolean>;

const levelOptions = (levels: string[]) => levels.map((l) => ({ value: l, label: levelName(l) }));

/** A form that opens in a dialog from a button, such as adding a person, and closes once what it sends is done. */
function FormDialog({ trigger, title, submit, ready, onSubmit, onClose, children, icon, wide }: {
  trigger: string;
  title: string;
  submit: string;
  ready: boolean;
  onSubmit: () => Promise<string | undefined>;
  onClose?: () => void;
  children: ReactNode;
  icon?: ReactNode;
  wide?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [problem, setProblem] = useState<string>();
  const formId = useId();
  const toggle = (next: boolean) => {
    setOpen(next);
    setProblem(undefined);
    if (!next) onClose?.();
  };
  const send = async (event: FormEvent) => {
    event.preventDefault();
    const why = await onSubmit();
    if (why) setProblem(why);
    else toggle(false);
  };
  return (
    <>
      <Button size="s" icon={icon} onClick={() => toggle(true)}>{trigger}</Button>
      <Dialog
        open={open}
        onOpenChange={toggle}
        title={title}
        wide={wide}
        footer={
          <>
            <Button variant="ghost" onClick={() => toggle(false)}>{t("Cancel")}</Button>
            <Button type="submit" form={formId} variant="primary" disabled={!ready}>{submit}</Button>
          </>
        }
      >
        <form id={formId} className="ui-form" onSubmit={send}>
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
          {children}
        </form>
      </Dialog>
    </>
  );
}

/** A new password for one person, typed into a small popover off their row. */
function PasswordButton({ account, onSet }: { account: Account; onSet: (password: string) => Promise<boolean> }) {
  const [open, setOpen] = useState(false);
  const [password, setPassword] = useState("");
  const name = account.has_password ? t("Reset password") : t("Set password");
  const nameFor = account.has_password ? t("Reset password for {name}", { name: account.id }) : t("Set password for {name}", { name: account.id });
  const toggle = (next: boolean) => {
    setOpen(next);
    if (!next) setPassword("");
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (await onSet(password)) toggle(false);
  };
  return (
    <Popover
      open={open}
      onOpenChange={toggle}
      align="end"
      width={300}
      trigger={<Button variant="ghost" size="s" aria-label={nameFor}>{name}</Button>}
    >
      <form className="ui-form" onSubmit={submit}>
        <Field label={t("New password for {name}", { name: account.id })} hint={t("Min 12 characters.")}>
          <TextInput type="password" autoFocus autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </Field>
        <div className="settings-end">
          <Button type="submit" variant="primary" size="s" disabled={!password}>{name}</Button>
        </div>
      </form>
    </Popover>
  );
}

/** A list with one item added, or taken out if it's there. */
function toggled(list: string[], item: string): string[] {
  return list.includes(item) ? list.filter((x) => x !== item) : [...list, item];
}

/** One account's row: crisp `.row` summary on the list, editing clearance/compartments/role cleanly in a dialog. */
function AccountRow({ account, all, me, onChange }: { account: Account; all: Read; me: Me; onChange: Change }) {
  const savedExternal = all.external_ids?.[account.id] ?? "";
  const [editing, setEditing] = useState(false);
  const [external, setExternal] = useState(savedExternal);
  const [level, setLevel] = useState(account.level);
  const [compartments, setCompartments] = useState(account.compartments);
  const [role, setRole] = useState(account.role ?? "");
  const [name, setName] = useState(account.name ?? "");
  const self = account.id === me.id;
  const person = account.kind === "person";
  const roleName = (all.roles ?? []).find((r) => r.id === account.role)?.name;
  const changes = {
    ...(level !== account.level ? { level } : {}),
    ...(compartments.join() !== account.compartments.join() ? { compartments } : {}),
    ...(person && role !== (account.role ?? "") ? { role } : {}),
    ...(person && name.trim() !== (account.name ?? "") ? { name: name.trim() } : {}),
    ...(external !== savedExternal ? { external_id: external } : {}),
  };
  const changed = Object.keys(changes).length > 0;
  const send = (body: Record<string, unknown>, said?: string) => onChange({ do: "change_account", id: account.id, ...body }, said);
  const openEdit = () => {
    setLevel(account.level);
    setCompartments(account.compartments);
    setRole(account.role ?? "");
    setName(account.name ?? "");
    setExternal(savedExternal);
    setEditing(true);
  };
  const saveEdit = async (e: FormEvent) => {
    e.preventDefault();
    if (!changed) {
      setEditing(false);
      return;
    }
    if (await send(changes, t("Saved {name}.", { name: account.name ?? account.id }))) setEditing(false);
  };
  const summary = [
    levelName(account.level),
    account.compartments.length ? account.compartments.join(", ") : null,
    roleName ?? null,
    account.teams.length ? account.teams.join(", ") : null,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <div className={`row${account.disabled ? " quiet" : ""}`} data-account={account.id}>
      <div className="grow">
        <div className="row-title">
          {account.name ?? account.id}
          {account.name ? <span className="quiet t-s"> · {account.id}</span> : null}
          {!person ? <span className="quiet t-s"> · {account.works_for ? t("{kind} for {owner}", { kind: account.kind, owner: account.works_for }) : account.kind}</span> : null}
          {account.disabled ? <span className="badge ml-2">{t("Disabled")}</span> : null}
        </div>
        <div className="row-sub">{summary}</div>
      </div>
      <div className="settings-row-actions">
        <Button variant="ghost" size="s" aria-label={t("Edit {name}", { name: account.id })} onClick={openEdit}>{t("Edit")}</Button>
        {person ? <PasswordButton account={account} onSet={(password) => send({ password }, t("Updated password for {name}.", { name: account.id }))} /> : null}
        {!self ? (
          <Button
            variant="ghost"
            size="s"
            aria-label={account.disabled ? t("Enable {name}", { name: account.id }) : t("Disable {name}", { name: account.id })}
            onClick={() => void send({ disabled: !account.disabled }, account.disabled ? t("Enabled {name}.", { name: account.id }) : t("Disabled {name}.", { name: account.id }))}
          >
            {account.disabled ? t("Enable") : t("Disable")}
          </Button>
        ) : null}
      </div>
      <Dialog open={editing} onOpenChange={setEditing} title={t("Edit {name}", { name: account.id })}>
        <form className="ui-form" onSubmit={saveEdit}>
          {person ? (
            <Field label={t("Name")}>
              <TextInput value={name} onChange={(e) => setName(e.target.value)} maxLength={80} autoComplete="off" placeholder={account.id} aria-label={t("{name}'s name", { name: account.id })} />
            </Field>
          ) : null}
          <Field label={t("Clearance")}>
            <Select value={level} onChange={setLevel} options={levelOptions(all.levels)} disabled={self} aria-label={t("{name}'s level", { name: account.id })} />
          </Field>
          {all.compartments.length ? (
            <div className="ui-field">
              <span className="ui-label">{t("Compartments")}</span>
              <div className="settings-compartments">
                {all.compartments.map((c) => (
                  <Checkbox key={c} label={c} disabled={self} checked={compartments.includes(c)} onChange={() => setCompartments((x) => toggled(x, c))} />
                ))}
              </div>
            </div>
          ) : null}
          {person ? (
            <Field label={t("Role")}>
              <Select
                value={role}
                onChange={setRole}
                options={[{ value: "", label: t("No role") }, ...(all.roles ?? []).map((r) => ({ value: r.id, label: r.name }))]}
                aria-label={t("{name}'s role", { name: account.id })}
              />
            </Field>
          ) : null}
          {all.sign_in && person ? (
            <Field label={t("{provider} ID", { provider: all.sign_in.name })}>
              <TextInput value={external} onChange={(e) => setExternal(e.target.value)} placeholder={t("Not linked")} aria-label={t("External ID for {name}", { name: account.id })} />
            </Field>
          ) : null}
          <div className="settings-end">
            <Button type="submit" variant="primary" disabled={!changed}>{t("Save")}</Button>
          </div>
        </form>
      </Dialog>
    </div>
  );
}

/** Who's signed in, and signing out. */
function SignOut({ me, onSignOut }: { me: Me; onSignOut: () => void }) {
  return (
    <span className="ui-actions">
      <span className="soft small">{t("Signed in as {name}", { name: me.name ?? me.id })}</span>
      <Button onClick={onSignOut}>{t("Sign out")}</Button>
    </span>
  );
}

/** People, and the other accounts that aren't agents behind a toggle. Agents are looked after in Build. */
function PeopleList({ r, me, onChange }: { r: Read; me: Me; onChange: Change }) {
  const [showOthers, setShowOthers] = useState(false);
  const people = r.accounts.filter((a) => a.kind === "person");
  const agentCount = r.accounts.filter((a) => a.kind === "agent").length;
  const others = r.accounts.filter((a) => a.kind !== "person" && a.kind !== "agent");
  const shown = showOthers ? [...people, ...others] : people;
  return (
    <>
      <div className="card rows" aria-label={t("People and accounts")}>
        {shown.map((a) => <AccountRow key={a.id} account={a} all={r} me={me} onChange={onChange} />)}
      </div>
      {agentCount || others.length ? (
        <div className="settings-accounts-more quiet t-s">
          {agentCount ? (
            <span>
              {plural(agentCount, t("agent"), t("agents"))} · <Link href="/build/agents">{t("Open in Build")}</Link>
            </span>
          ) : null}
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

/** Roles, and the spaces each one's rail shows. Home is always one of them. */
function RolesList({ roles, onChange }: { roles: Role[]; onChange: Change }) {
  const toggle = (spaces: string[], space: string) => (spaces.includes(space) ? spaces.filter((s) => s !== space) : [...spaces, space]);
  if (!roles.length) {
    return <div className="card rows"><div className="row soft small">{t("No roles yet.")}</div></div>;
  }
  return (
    <div className="card rows">
      {roles.map((r) => (
        <div key={r.id} className="row settings-role">
          <span className="settings-team-name">
            <span className="strong">{r.name}</span> <span className="quiet t-s">{plural(r.people.length, t("person"), t("people"))}</span>
          </span>
          <span className="grow settings-compartments">
            {SPACES.map((s) => (
              <Checkbox
                key={s.id}
                label={t(s.label)}
                disabled={s.id === "home"}
                checked={r.spaces.includes(s.id)}
                onChange={() => void onChange({ do: "change_role", id: r.id, spaces: toggle(r.spaces.filter((id) => SPACES.some((known) => known.id === id)), s.id) }, t("Updated {name}.", { name: r.name }))}
              />
            ))}
          </span>
          <Button variant="ghost" icon={<IconTrash size={14} />} label={t("Remove {name}", { name: r.name })} onClick={() => void onChange({ do: "remove_role", id: r.id }, t("Removed {name}.", { name: r.name }))} />
        </div>
      ))}
    </div>
  );
}

/** Teams and who's in each. */
function TeamsList({ r, onChange }: { r: Read; onChange: Change }) {
  const people = r.accounts.filter((a) => a.kind === "person");
  if (r.teams.length === 0) {
    return <div className="card rows"><div className="row soft small">{t("No teams yet.")}</div></div>;
  }
  return (
    <div className="card rows">
      {r.teams.map((team) => {
        const outside = people.filter((p) => !team.members.includes(p.id));
        return (
          <div key={team.id} className="row settings-team">
            <span className="settings-team-name">
              <span className="strong">{team.name}</span> <span className="quiet t-s">{team.id}</span>
            </span>
            <span className="grow settings-members">
              {team.members.map((m) => (
                <Chip key={m} onRemove={() => void onChange({ do: "remove_member", id: team.id, person: m }, t("Removed {person} from {team}.", { person: m, team: team.name }))} removeLabel={t("Remove {person} from {team}", { person: m, team: team.name })}>{m}</Chip>
              ))}
            </span>
            <Combobox
              value=""
              onChange={(p) => p && void onChange({ do: "add_member", id: team.id, person: p }, t("Added {person} to {team}.", { person: p, team: team.name }))}
              options={outside.map((p) => ({ value: p.id, label: p.id }))}
              searchPlaceholder={t("Find person")}
              empty={outside.length ? t("No match") : t("All added")}
              trigger={<Button variant="ghost" size="s" icon={<IconPlus size={14} aria-hidden="true" />} aria-label={t("Add member to {team}", { team: team.name })}>{t("Add member")}</Button>}
            />
            <Button variant="ghost" size="s" icon={<IconTrash size={14} />} label={t("Remove {name}", { name: team.name })} onClick={() => void onChange({ do: "remove_team", id: team.id }, t("Removed {name}.", { name: team.name }))} />
          </div>
        );
      })}
    </div>
  );
}

const SETTINGS_TITLE: Record<SettingsTab, string> = {
  me: k("Me"),
  firm: k("Firm"),
  channels: k("Channels"),
  ai: k("AI & Spend"),
  access: k("Access"),
  routing: k("Routing"),
};

function SettingsNav({ at }: { at: SettingsTab }) {
  const item = (href: string, name: SettingsTab, text: string, icon: ReactNode) => (
    <Link href={href} className={`subnav-item${at === name ? " active" : ""}`} aria-current={at === name ? "page" : undefined} data-tip={text}>
      {icon}
      <span>{text}</span>
    </Link>
  );
  return (
    <nav className="subnav-rail" aria-label={t("Settings")}>
      <ColumnTop title={t("Settings")} />
      {item("/settings", "me", t("Me"), <IconUser size={16} aria-hidden="true" />)}
      {item("/settings?tab=firm", "firm", t("Firm"), <IconBuilding size={16} aria-hidden="true" />)}
      {item("/settings?tab=channels", "channels", t("Channels"), <IconMessage size={16} aria-hidden="true" />)}
      {item("/settings?tab=ai", "ai", t("AI & Spend"), <IconSparkles size={16} aria-hidden="true" />)}
      {item("/settings?tab=access", "access", t("Access"), <IconShieldLock size={16} aria-hidden="true" />)}
      {item("/settings?tab=routing", "routing", t("Routing"), <IconRoute size={16} aria-hidden="true" />)}
    </nav>
  );
}

/** Which tab the address opens. Me for everyone; the rest only for someone who may manage. `integrations` was
 * Channels' name before, and links to it still open Channels. */
function tabOf(raw: string | null, manager: boolean): SettingsTab {
  if (!manager) return "me";
  if (raw === "access" || raw === "routing" || raw === "ai" || raw === "firm") return raw;
  if (raw === "spend") return "ai";
  if (raw === "channels" || raw === "integrations") return "channels";
  return "me";
}

/** Renders again when only the address's hash changes, such as to `#slack`, which reading the query alone misses. */
function useHashChanges() {
  const [, setHash] = useState(window.location.hash);
  useEffect(() => {
    const follow = () => setHash(window.location.hash);
    window.addEventListener("hashchange", follow);
    window.addEventListener("popstate", follow);
    return () => {
      window.removeEventListener("hashchange", follow);
      window.removeEventListener("popstate", follow);
    };
  }, []);
}

/** Everyone's own settings: where their notices go, and their accounts on the firm's channels. */
function MeTab({ me, onMeChanged }: { me: Me; onMeChanged?: () => void }) {
  // A link made or undone changes the chats a notice may go to, so the notifications are read again.
  const [stamp, setStamp] = useState(0);
  return (
    <>
      <NameSetting me={me} onChanged={onMeChanged} />
      <LanguageSetting />
      <NotificationSettings stamp={stamp} />
      <MyAccounts onChanged={() => setStamp((s) => s + 1)} />
      {/* Their own mailbox and app passwords, when Sepia runs the firm's mail. */}
      <YourMail />
      {/* Anyone signed in may connect their own AI: it acts as them, through the guard. */}
      <YourAI />
    </>
  );
}

type AccessView = "people" | "signin" | "directory" | "roles" | "teams" | "audit";
/** Which Access section a setup's address opens on. */
const accessViewOf = (open?: string): AccessView | undefined => (open === "siem" ? "audit" : open && ["entra", "okta", "google", "oidc"].includes(open) ? "signin" : undefined);

/** Shared manager shell mounted across every Settings section so switching sections is instant with zero flicker. */
function ManagerShell({ tab, me, open, onSignedOut, onSignOut, onMeChanged }: {
  tab: SettingsTab;
  me: Me;
  open?: string;
  onSignedOut: () => void;
  onSignOut: () => void;
  onMeChanged?: () => void;
}) {
  const settingsRead = useLoad<Read>(() => settings.read(), [], onSignedOut);
  const setupsRead = useLoad<SetupsRead>(() => setups.read(), [], onSignedOut);
  const agentsRead = useLoad<{ agents: ListedAgent[] }>({ key: "agents list", load: () => agents.list().catch(() => ({ agents: [] })) }, []);
  const toast = useToast();
  const [problem, setProblem] = useState<string>();
  const [spendOpen, setSpendOpen] = useState(false);
  const [accessView, setAccessView] = useState<AccessView>(() => accessViewOf(open) ?? "people");

  // Form states for header dialogs on Access pills
  const blankPerson = { id: "", name: "", level: "", password: "" };
  const [person, setPerson] = useState(blankPerson);
  const blankRole = { id: "", name: "", spaces: ["home", "decisions", "explore"] };
  const [role, setRole] = useState(blankRole);
  const [team, setTeam] = useState({ id: "", name: "" });

  useEffect(() => {
    const view = accessViewOf(open);
    if (tab === "access" && view) {
      setAccessView(view);
    }
  }, [tab, open]);

  const reloadAll = () => {
    settingsRead.reload();
    setupsRead.reload();
    agentsRead.reload();
  };
  const attempt: Attempt = async (body, said) => {
    try {
      await settings.change(body);
      if (said) toast({ text: said });
      reloadAll();
      // A role, or someone's role, may have changed, and with it the spaces on this person's own rail.
      onMeChanged?.();
      return undefined;
    } catch (error) {
      return describe(error);
    }
  };
  const change: Change = async (body, said) => {
    setProblem(undefined);
    const why = await attempt(body, said);
    setProblem(why);
    return !why;
  };

  const r = settingsRead.data;
  const s = setupsRead.data;

  // Header action: at most 1 clean control matching Sources' `Sync & status` / `Sync now` grammar.
  let headerActions: ReactNode;
  if (tab === "me") {
    headerActions = <SignOut me={me} onSignOut={onSignOut} />;
  } else if (tab === "ai" && r?.spend) {
    headerActions = (
      <Button variant="ghost" size="s" onClick={() => setSpendOpen(true)}>
        <IconAdjustmentsHorizontal size={15} aria-hidden="true" />
        {t("Spend & cap")}
      </Button>
    );
  } else if (tab === "access" && r) {
    if (accessView === "people") {
      const add = () => attempt({ do: "add_person", id: person.id.trim(), name: person.name.trim(), level: person.level || r.levels[0], compartments: [], password: person.password }, t("Added {name}.", { name: person.name.trim() || person.id.trim() }));
      headerActions = (
        <FormDialog trigger={t("Add person")} title={t("Add person")} submit={t("Add person")} icon={<IconPlus size={14} aria-hidden="true" />} ready={Boolean(person.id.trim())} onSubmit={add} onClose={() => setPerson(blankPerson)}>
          <Field label={t("Name")}>
            <TextInput value={person.name} onChange={(e) => setPerson({ ...person, name: e.target.value })} placeholder="Jane Doe" maxLength={80} autoComplete="off" autoFocus />
          </Field>
          <Field label={t("Username")}>
            <TextInput value={person.id} onChange={(e) => setPerson({ ...person, id: e.target.value })} placeholder="jane.doe" autoComplete="off" />
          </Field>
          <Field label={t("Clearance")}>
            <Select value={person.level || r.levels[0]} onChange={(level) => setPerson({ ...person, level })} options={levelOptions(r.levels)} />
          </Field>
          <Field label={t("Password")}>
            <TextInput type="password" value={person.password} onChange={(e) => setPerson({ ...person, password: e.target.value })} placeholder={t("Min 12 characters")} autoComplete="new-password" />
          </Field>
        </FormDialog>
      );
    } else if (accessView === "roles") {
      const toggleSpace = (spaces: string[], space: string) => (spaces.includes(space) ? spaces.filter((x) => x !== space) : [...spaces, space]);
      const add = () => attempt({ do: "add_role", id: role.id.trim(), name: role.name.trim(), spaces: role.spaces }, t("Added {name}.", { name: role.name.trim() || role.id.trim() }));
      headerActions = (
        <FormDialog trigger={t("Add role")} title={t("Add role")} submit={t("Add role")} icon={<IconPlus size={14} aria-hidden="true" />} ready={Boolean(role.id.trim())} onSubmit={add} onClose={() => setRole(blankRole)}>
          <div className="ui-form-row">
            <Field label={t("Role ID")}>
              <TextInput value={role.id} onChange={(e) => setRole({ ...role, id: e.target.value })} placeholder="clerk" autoComplete="off" autoFocus />
            </Field>
            <Field label={t("Name")}>
              <TextInput value={role.name} onChange={(e) => setRole({ ...role, name: e.target.value })} placeholder={t("Receivables clerk")} autoComplete="off" />
            </Field>
          </div>
          <div className="ui-field">
            <span className="ui-label">{t("Visible spaces")}</span>
            <div className="settings-compartments" role="group" aria-label={t("Visible spaces")}>
              {SPACES.map((sp) => (
                <Checkbox key={sp.id} label={t(sp.label)} disabled={sp.id === "home"} checked={role.spaces.includes(sp.id)} onChange={() => setRole({ ...role, spaces: toggleSpace(role.spaces, sp.id) })} />
              ))}
            </div>
          </div>
        </FormDialog>
      );
    } else if (accessView === "teams") {
      const add = () => attempt({ do: "add_team", id: team.id.trim(), name: team.name.trim() }, t("Added {name}.", { name: team.name.trim() || team.id.trim() }));
      headerActions = (
        <FormDialog trigger={t("Add team")} title={t("Add team")} submit={t("Add team")} icon={<IconPlus size={14} aria-hidden="true" />} ready={Boolean(team.id.trim())} onSubmit={add} onClose={() => setTeam({ id: "", name: "" })}>
          <Field label={t("Team ID")}>
            <TextInput value={team.id} onChange={(e) => setTeam({ ...team, id: e.target.value })} placeholder="buyers" autoComplete="off" autoFocus />
          </Field>
          <Field label={t("Name")}>
            <TextInput value={team.name} onChange={(e) => setTeam({ ...team, name: e.target.value })} placeholder={t("Buyers")} autoComplete="off" />
          </Field>
        </FormDialog>
      );
    }
  }

  let body: ReactNode;
  if (tab === "me") {
    body = <MeTab me={me} onMeChanged={onMeChanged} />;
  } else if (tab === "channels") {
    body = <ChannelsBoard open={open} data={setupsRead.data} reload={setupsRead.reload} onSignedOut={onSignedOut} />;
  } else if (settingsRead.problem) {
    body = <p className="problem mb-4" role="alert">{settingsRead.problem}</p>;
  } else if (setupsRead.problem) {
    body = <p className="problem mb-4" role="alert">{setupsRead.problem}</p>;
  } else if (!r || !s) {
    body = <div className="quiet">{t("Loading…")}</div>;
  } else if (tab === "access") {
    const peopleCount = r.accounts.filter((a) => a.kind === "person").length;
    const accessPills: [AccessView, string][] = [
      ["people", t("People ({n})", { n: peopleCount })],
      ["signin", t("Sign-in")],
      ["directory", t("Directory")],
      ["roles", r.roles?.length ? t("Roles ({n})", { n: r.roles.length }) : t("Roles")],
      ["teams", r.teams.length ? t("Teams ({n})", { n: r.teams.length }) : t("Teams")],
      ["audit", t("Audit log")],
    ];
    body = (
      <>
        {problem ? <p className="problem mb-4" role="alert">{problem}</p> : null}
        <div className="connect-filter">
          <div className="connect-chips" role="group" aria-label={t("Access sections")}>
            {accessPills.map(([id, text]) => (
              <button key={id} type="button" className={`connect-chip${accessView === id ? " on" : ""}`} aria-pressed={accessView === id} onClick={() => setAccessView(id)}>{text}</button>
            ))}
          </div>
        </div>
        <div key={accessView} className="page-enter">
          {accessView === "people" ? <PeopleList r={r} me={me} onChange={change} /> : null}
          {accessView === "signin" ? <SignInBoard bare open={open} data={s} reload={setupsRead.reload} onChanged={settingsRead.reload} onSignedOut={onSignedOut} /> : null}
          {accessView === "directory" ? <DirectoryView roles={(r.roles ?? []).map((x) => ({ id: x.id, name: x.name }))} onChanged={settingsRead.reload} onSignedOut={onSignedOut} /> : null}
          {accessView === "roles" ? <RolesList roles={r.roles ?? []} onChange={change} /> : null}
          {accessView === "teams" ? <TeamsList r={r} onChange={change} /> : null}
          {accessView === "audit" ? <AuditBoard open={open} data={s} reload={setupsRead.reload} onSignedOut={onSignedOut} /> : null}
        </div>
      </>
    );
  } else if (tab === "firm") {
    body = (
      <>
        {problem ? <p className="problem mb-4" role="alert">{problem}</p> : null}
        <FirmProfile firm={r.firm ?? {}} onSave={(firm) => change({ do: "set_firm", firm }, t("Saved the firm's profile."))} />
      </>
    );
  } else if (tab === "routing") {
    body = (
      <>
        {problem ? <p className="problem mb-4" role="alert">{problem}</p> : null}
        <RoutingSection routing={r.routing ?? []} accounts={r.accounts} teams={r.teams} listedAgents={agentsRead.data?.agents} onChange={change} />
      </>
    );
  } else {
    body = (
      <>
        {problem ? <p className="problem mb-4" role="alert">{problem}</p> : null}
        <ProvidersBoard open={open} data={s} agents={agentsRead.data?.agents} reload={setupsRead.reload} onChanged={() => { settingsRead.reload(); agentsRead.reload(); }} onSignedOut={onSignedOut} />
        <Dialog open={spendOpen} onOpenChange={setSpendOpen} wide title={t("Model spend & cap")}>
          <SpendSettings bare spend={r.spend} endpoints={r.endpoints.map((e) => e.name)} activeAgents={agentsRead.data?.agents} onChange={change} />
        </Dialog>
      </>
    );
  }

  return (
    <div key={tab} className="page settings page-enter">
      <PageHead title={t(SETTINGS_TITLE[tab])} actions={headerActions} />
      {body}
    </div>
  );
}

export function Settings({ me, onSignedOut, onSignOut, onMeChanged }: { me: Me; onSignedOut: () => void; onSignOut: () => void; onMeChanged?: () => void }) {
  const search = useSearch();
  useHashChanges();
  const manager = Boolean(me.may_manage);
  const rawTab = search.get("tab");
  const connectTile = search.get("connect") ?? undefined;
  useEffect(() => {
    if (manager && rawTab === "sources") {
      replace(connectTile ? `/build/data?connect=${encodeURIComponent(connectTile)}` : "/build/data");
    }
  }, [manager, rawTab, connectTile]);
  const tab = tabOf(rawTab, manager);
  const folded = useColumnFolded();
  // A setup's sheet opens from the address: `setup`, or `channel` and the hash older links to Integrations carried.
  const open = setupFromAddress(search);

  if (!manager) {
    return (
      <div className="page settings">
        <PageHead title={t("Settings")} actions={<SignOut me={me} onSignOut={onSignOut} />} />
        <MeTab me={me} onMeChanged={onMeChanged} />
      </div>
    );
  }
  return (
    <div className={`subnav-shell${folded ? " folded" : ""}`}>
      <SettingsNav at={tab} />
      <div className="subnav-main min-w-0">
        <ManagerShell tab={tab} me={me} open={open} onSignedOut={onSignedOut} onSignOut={onSignOut} onMeChanged={onMeChanged} />
      </div>
    </div>
  );
}

/** Who gets each signal rule's work, and how many days they have. Setting it hands over the rule's unowned work. A
 * rule an enabled agent already starts on is marked, so routing and agents' triggers are seen together. */
function RoutingSection({ routing, accounts, teams, listedAgents, onChange }: { routing: Route[]; accounts: Account[]; teams: Team[]; listedAgents?: ListedAgent[]; onChange: Change }) {
  const onSignal: Record<string, string[]> = {};
  for (const a of listedAgents ?? []) {
    if (!a.enabled) continue;
    for (const rule of a.trigger ? (a.trigger.flags ?? []) : (a.handles ?? [])) (onSignal[rule] ??= []).push(a.id);
  }
  const owners = [
    ...accounts.filter((a) => !a.disabled && a.kind === "person").map((a) => ({ value: `person:${a.id}`, label: a.id, hint: t("Person") })),
    ...teams.map((team) => ({ value: `team:${team.id}`, label: team.name, hint: t("Team") })),
    ...accounts.filter((a) => !a.disabled && a.kind === "agent").map((a) => ({ value: `agent:${a.id}`, label: a.id, hint: t("Agent") })),
  ];
  if (routing.length === 0) {
    return <div className="card rows"><div className="row soft small">{t("No signal rules configured.")}</div></div>;
  }
  return (
    <div className="card rows mb-3" aria-label={t("Signal routing")}>
      {routing.map((route) => (
        <RoutingRow key={route.rule} route={route} owners={owners} agentsOn={onSignal[route.rule] ?? []} onChange={onChange} />
      ))}
    </div>
  );
}

function RoutingRow({ route, owners, agentsOn, onChange }: { route: Route; owners: { value: string; label: string; hint: string }[]; agentsOn: string[]; onChange: Change }) {
  const current = route.owner ? `${route.owner_kind}:${route.owner}` : "";
  const [days, setDays] = useState(route.due_days ? String(route.due_days) : "");
  const [type, rule] = route.rule.split(".");
  const ruleLabel = label(rule ?? route.rule);
  const set = (owner: string, dueDays: string) => {
    if (!owner) return onChange({ do: "clear_routing", rule: route.rule }, t("{rule} unassigned.", { rule: ruleLabel }));
    const [kind, ...id] = owner.split(":");
    return onChange({ do: "set_routing", rule: route.rule, owner_kind: kind, owner: id.join(":"), ...(dueDays ? { due_days: Number(dueDays) } : {}) }, t("{rule} assigned to {owner}.", { rule: ruleLabel, owner: id.join(":") }));
  };
  return (
    <div className="row" data-rule={route.rule}>
      <div className="grow min-w-0">
        <div className="row-title">
          <span className={`severity ${route.severity ?? "low"}`} aria-hidden="true" /> {ruleLabel}{" "}
          {type ? <span className="quiet t-s">· {typePlural(type)}</span> : null}
          {agentsOn.map((a) => (
            <Link key={a} href={`/build/agents/${encodeURIComponent(a)}`} className="badge routing-agent" title={t("Agent {name}", { name: a })}>{t("On signal · {name}", { name: a })}</Link>
          ))}
        </div>
        {route.meaning ? <div className="row-sub truncate">{route.meaning}</div> : null}
      </div>
      <div className="settings-row-actions">
        <Combobox
          aria-label={t("Assignee for {rule}", { rule: route.rule })}
          value={current}
          placeholder={t("Unassigned")}
          options={[{ value: "", label: t("Unassigned") }, ...owners]}
          onChange={(owner) => void set(owner, days)}
        />
        {current ? (
          <TextInput
            aria-label={t("Due days for {rule}", { rule: route.rule })}
            className="routing-days"
            placeholder={t("Days")}
            inputMode="numeric"
            value={days}
            onChange={(e) => setDays(e.target.value.replace(/\D/g, ""))}
            onBlur={() => (days !== (route.due_days ? String(route.due_days) : "") ? void set(current, days) : undefined)}
          />
        ) : null}
      </div>
    </div>
  );
}
