// Settings. Me is everyone's own: where their notices go, and their accounts on the channels the firm set up. Someone
// who may manage also has Firm (the firm's profile its documents show), Access (sign-in, the directory, people, roles and teams), who handles each signal, Spend, and Channels. Each chat
// and sign-in is set up from its tile's sheet (`components/Setups.tsx`), with its keys pasted once and sealed. Every change is on the record. A role decides which spaces a person's rail shows, and nothing
// they may read: the guard decides that from their clearance alone.

import { useEffect, useState, type ReactNode } from "react";
import { IconPlus } from "@tabler/icons-react";
import { agents, settings, setups, type Me } from "../api";
import { describe, useLoad } from "../load";
import { navigate, replace, useSearch } from "../router";
import { t } from "../i18n";
import { Button, PageHead, Segmented, useToast } from "../ui";
import { AccessEntry, AccessTable, accessHref, entryOf, type AccessRead, type Attempt } from "../components/AccessSettings";
import { LoadingPage } from "../components/Loading";
import { MePage } from "../components/MeBoard";
import { AuditBoard, ChannelsBoard, SignInBoard, setupFromAddress, Unread } from "../components/Setups";
import { type SetupsRead } from "../components/SetupSpecs";
import { DirectoryView } from "../components/Directory";
import { SETTINGS_TITLE, tabOf, type SettingsTab } from "../components/SettingsFrame";
import { SpendPage, type AgentSpend, type SpendRead } from "../components/SpendSettings";
import { FirmPage, type Firm } from "../components/FirmProfile";
import { RoutingPage, type Route } from "../components/RoutingSettings";
import { pathFor } from "../spaces";

type Endpoint = { name: string; model: string };
type Read = AccessRead & { endpoints: Endpoint[]; routing?: Route[]; spend?: SpendRead; firm?: Firm };

type ListedAgent = AgentSpend & { handles?: string[]; trigger?: { flags?: string[] } | null };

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

/** Every section for someone who may manage. It stays while the section changes, so what it read is there at once. */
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

  const [showOthers, setShowOthers] = useState(false);

  const reloadAll = () => {
    settingsRead.reload();
    setupsRead.reload();
    agentsRead.reload();
  };
  const attempt: Attempt = async (body, said, onDone) => {
    try {
      const answer = await settings.change(body);
      if (said) toast({ text: said });
      onDone?.(answer);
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

  const loading = tab !== "me" && !(settingsRead.problem ?? setupsRead.problem) && !(s && (r || tab === "channels"));
  if (loading) return <LoadingPage path="/settings" />;
  if (tab === "me") return <MePage me={me} title={t(SETTINGS_TITLE.me)} actions={<Button onClick={onSignOut}>{t("Sign out")}</Button>} onMeChanged={onMeChanged} />;
  if (tab === "channels" && s) return <Plain tab={tab}><ChannelsBoard open={open} read={s} onChanged={setupsRead.reload} onSignedOut={onSignedOut} /></Plain>;
  if (!r || !s || settingsRead.problem || setupsRead.problem) return <Plain tab={tab}><Unread problem={settingsRead.problem ?? setupsRead.problem} /></Plain>;
  const listed = agentsRead.data?.agents ?? [];
  if (tab === "firm") return <FirmPage firm={r.firm ?? {}} attempt={attempt} />;
  if (tab === "routing") return <RoutingPage routing={r.routing ?? []} accounts={r.accounts} teams={r.teams} agents={listed} attempt={attempt} />;
  if (tab === "spend") return r.spend ? <SpendPage spend={r.spend} endpoints={r.endpoints} agents={listed} attempt={attempt} /> : null;

  const entry = entryOf(sheet, r);
  if (entry) return <AccessEntry entry={entry} all={r} me={me} attempt={attempt} />;
  const adds: Partial<Record<AccessView, [sheet: string, text: string]>> = { people: ["person", t("Add person")], roles: ["role", t("Add role")], teams: ["team", t("Add team")], directory: ["map", t("Map group")] };
  const add = adds[accessView];
  const others = r.accounts.filter((a) => a.kind !== "person" && a.kind !== "agent").length;
  const list = accessView === "people" || accessView === "roles" || accessView === "teams" ? accessView : undefined;
  const frame = (body: ReactNode) => (
    <div className={list ? "page list-page" : "page"} data-loaded>
      <PageHead title={t(SETTINGS_TITLE.access)} actions={add ? <Button icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => navigate(accessHref(add[0]))}>{add[1]}</Button> : undefined} />
      <div className="connect-filter">
        <Segmented
          views
          aria-label={t("Show")}
          value={accessView}
          onChange={(view) => { setAccessView(view); if (sheet) navigate(accessHref()); }}
          options={[
            { value: "people", label: t("People") },
            { value: "roles", label: t("Roles") },
            { value: "teams", label: t("Teams") },
            { value: "signin", label: t("Sign-in") },
            { value: "directory", label: t("Directory") },
            { value: "audit", label: t("Audit log") },
          ]}
        />
        {accessView === "people" && others ? (
          <Button variant="ghost" className="filter-end" onClick={() => setShowOthers(!showOthers)}>{showOthers ? t("Hide other accounts") : t("Other accounts · {n}", { n: others })}</Button>
        ) : null}
      </div>
      {body}
    </div>
  );
  if (list) return frame(<AccessTable view={list} all={r} others={showOthers} />);
  if (accessView === "directory") return <DirectoryView roles={(r.roles ?? []).map((x) => ({ id: x.id, name: x.name }))} onChanged={settingsRead.reload} onSignedOut={onSignedOut} frame={frame} />;
  if (accessView === "audit") return frame(<AuditBoard open={open} read={s} onChanged={setupsRead.reload} onSignedOut={onSignedOut} />);
  return frame(<SignInBoard open={open} read={s} onChanged={() => { setupsRead.reload(); settingsRead.reload(); }} onSignedOut={onSignedOut} />);
}

/** A section that's neither a list nor one thing: its name, over what it shows. */
function Plain({ tab, children }: { tab: SettingsTab; children: ReactNode }) {
  return <div className="page"><PageHead title={t(SETTINGS_TITLE[tab])} />{children}</div>;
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
    // Models are in Build's Agents, and older links to them still open there.
    if (manager && rawTab === "ai") replace(pathFor("ai", setup));
  }, [manager, rawTab, connectTile, setup]);
  const tab = tabOf(search, manager);
  // A setup's sheet opens from the address: `setup`, or `channel` and the hash older links to Integrations carried.
  const open = setupFromAddress(search);

  if (!manager) {
    return <MePage me={me} title={t("Settings")} actions={<Button onClick={onSignOut}>{t("Sign out")}</Button>} onMeChanged={onMeChanged} />;
  }
  return <ManagerShell tab={tab} me={me} open={open} onSignedOut={onSignedOut} onSignOut={onSignOut} onMeChanged={onMeChanged} />;
}
