// Settings. Me is everyone's own: where their notices go, and their accounts on the channels the firm set up. Someone
// who may manage also has Firm (the firm's profile its documents show), Access (sign-in, the directory, people, roles and teams), Routing, Spend, and Channels. Each chat
// and sign-in is set up from its tile's sheet (`components/Setups.tsx`), with its keys pasted once and sealed. Every change is on the record. A role decides which spaces a person's rail shows, and nothing
// they may read: the guard decides that from their clearance alone.

import { Column, useColumnFolded } from "../components/ColumnFold";
import { useEffect, useState, type ReactNode } from "react";
import { IconBuilding, IconCoins, IconMessage, IconPlus, IconRoute, IconShieldLock, IconUser } from "@tabler/icons-react";
import { agents, settings, setups, type Me } from "../api";
import { describe, useLoad } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { k, t } from "../i18n";
import { Button, PageHead, useToast } from "../ui";
import { AccessLists, AccessSheet, accessHref, type AccessRead, type Attempt } from "../components/AccessSettings";
import { MeBoard } from "../components/MeBoard";
import { AuditBoard, ChannelsBoard, SignInBoard, setupFromAddress, Unread } from "../components/Setups";
import { pathFor, type SetupsRead } from "../components/SetupSpecs";
import { DirectoryView } from "../components/Directory";
import { SpendSettings, type AgentSpend, type SpendRead } from "../components/SpendSettings";
import { FirmProfile, type Firm } from "../components/FirmProfile";
import { RoutingSettings, type Route } from "../components/RoutingSettings";

type Endpoint = { name: string; model: string };
type Read = AccessRead & { endpoints: Endpoint[]; routing?: Route[]; spend?: SpendRead; firm?: Firm };

type SettingsTab = "me" | "firm" | "channels" | "spend" | "access" | "routing";
type ListedAgent = AgentSpend & { handles?: string[]; trigger?: { flags?: string[] } | null };

/** Who's signed in, and signing out. */
function SignOut({ me, onSignOut }: { me: Me; onSignOut: () => void }) {
  return (
    <span className="ui-actions">
      <span className="soft small">{t("Signed in as {name}", { name: me.name ?? me.id })}</span>
      <Button onClick={onSignOut}>{t("Sign out")}</Button>
    </span>
  );
}

const SETTINGS_TITLE: Record<SettingsTab, string> = {
  me: k("Me"),
  firm: k("Firm"),
  channels: k("Channels"),
  spend: k("Spend"),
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
    <Column title={t("Settings")}>
      {item("/settings", "me", t("Me"), <IconUser size={16} aria-hidden="true" />)}
      {item("/settings?tab=firm", "firm", t("Firm"), <IconBuilding size={16} aria-hidden="true" />)}
      {item("/settings?tab=channels", "channels", t("Channels"), <IconMessage size={16} aria-hidden="true" />)}
      {item("/settings?tab=spend", "spend", t("Spend"), <IconCoins size={16} aria-hidden="true" />)}
      {item("/settings?tab=access", "access", t("Access"), <IconShieldLock size={16} aria-hidden="true" />)}
      {item("/settings?tab=routing", "routing", t("Routing"), <IconRoute size={16} aria-hidden="true" />)}
    </Column>
  );
}

/** Which tab the address opens. Me for everyone; the rest only for someone who may manage. `integrations` was
 * Channels' name before, and links to it still open Channels. */
function tabOf(raw: string | null, manager: boolean): SettingsTab {
  if (!manager) return "me";
  if (raw === "access" || raw === "routing" || raw === "spend" || raw === "firm") return raw;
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

type AccessView = "people" | "signin" | "directory" | "roles" | "teams" | "audit";
/** Which Access section a setup's address, or an open sheet's, opens on. */
const accessViewOf = (open?: string, sheet?: string | null): AccessView | undefined => {
  if (open === "siem") return "audit";
  if (open && ["entra", "okta", "google", "oidc"].includes(open)) return "signin";
  const kind = sheet?.split(":")[0];
  if (kind === "export" || kind === "audit") return "audit";
  if (kind === "scim" || kind === "group" || kind === "map" || kind === "directory") return "directory";
  return kind === "role" ? "roles" : kind === "team" ? "teams" : kind === "person" ? "people" : undefined;
};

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
  const sheet = useSearch().get("sheet");
  const [accessView, setAccessView] = useState<AccessView>(() => accessViewOf(open, sheet) ?? "people");
  useEffect(() => {
    const view = accessViewOf(open, sheet);
    if (tab === "access" && view) setAccessView(view);
  }, [tab, open, sheet]);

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
  const r = settingsRead.data;
  const s = setupsRead.data;

  // Header action: at most 1 clean control matching Sources' `Sync & status` / `Sync now` grammar.
  let headerActions: ReactNode;
  if (tab === "me") {
    headerActions = <SignOut me={me} onSignOut={onSignOut} />;
  } else if (tab === "access" && r) {
    const adds: Partial<Record<AccessView, [sheet: string, text: string]>> = { people: ["person", t("Add person")], roles: ["role", t("Add role")], teams: ["team", t("Add team")], directory: ["map", t("Map group")] };
    const add = adds[accessView];
    headerActions = add ? <Button size="s" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => navigate(accessHref(add[0]))}>{add[1]}</Button> : undefined;
  }

  let body: ReactNode;
  if (tab === "me") {
    body = <MeBoard me={me} onMeChanged={onMeChanged} />;
  } else if (tab === "channels") {
    body = s ? <ChannelsBoard open={open} read={s} onChanged={setupsRead.reload} onSignedOut={onSignedOut} /> : <Unread problem={setupsRead.problem} />;
  } else if (!r || !s || settingsRead.problem || setupsRead.problem) {
    body = <Unread problem={settingsRead.problem ?? setupsRead.problem} />;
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
        <div className="connect-filter">
          <div className="connect-chips" role="group" aria-label={t("Access sections")}>
            {accessPills.map(([id, text]) => (
              <button key={id} type="button" className={`connect-chip${accessView === id ? " on" : ""}`} aria-pressed={accessView === id} onClick={() => { setAccessView(id); if (sheet) navigate(accessHref()); }}>{text}</button>
            ))}
          </div>
        </div>
        <div key={accessView} className="page-enter">
          {accessView === "people" || accessView === "roles" || accessView === "teams" ? <AccessLists view={accessView} all={r} /> : null}
          {accessView === "signin" ? <SignInBoard open={open} read={s} onChanged={() => { setupsRead.reload(); settingsRead.reload(); }} onSignedOut={onSignedOut} /> : null}
          {accessView === "directory" ? <DirectoryView roles={(r.roles ?? []).map((x) => ({ id: x.id, name: x.name }))} onChanged={settingsRead.reload} onSignedOut={onSignedOut} /> : null}
          {accessView === "audit" ? <AuditBoard open={open} read={s} onChanged={setupsRead.reload} onSignedOut={onSignedOut} /> : null}
        </div>
        <AccessSheet all={r} me={me} attempt={attempt} />
      </>
    );
  } else if (tab === "firm") {
    body = <FirmProfile firm={r.firm ?? {}} attempt={attempt} />;
  } else if (tab === "routing") {
    body = <RoutingSettings routing={r.routing ?? []} accounts={r.accounts} teams={r.teams} agents={agentsRead.data?.agents ?? []} attempt={attempt} />;
  } else {
    body = r.spend ? <SpendSettings spend={r.spend} endpoints={r.endpoints} agents={agentsRead.data?.agents ?? []} attempt={attempt} /> : null;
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
  const setup = search.get("setup") ?? undefined;
  useEffect(() => {
    if (manager && rawTab === "sources") {
      replace(connectTile ? `/build/data?connect=${encodeURIComponent(connectTile)}` : "/build/data");
    }
    // Models are in Build's Studio, and older links to them still open there.
    if (manager && rawTab === "ai") replace(pathFor("ai", setup));
  }, [manager, rawTab, connectTile, setup]);
  const tab = tabOf(rawTab, manager);
  const folded = useColumnFolded();
  // A setup's sheet opens from the address: `setup`, or `channel` and the hash older links to Integrations carried.
  const open = setupFromAddress(search);

  if (!manager) {
    return (
      <div className="page settings">
        <PageHead title={t("Settings")} actions={<SignOut me={me} onSignOut={onSignOut} />} />
        <MeBoard me={me} onMeChanged={onMeChanged} />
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
