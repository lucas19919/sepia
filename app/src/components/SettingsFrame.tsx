// Settings' frame: what's yours, the firm's and who gets in, in a column beside the page, and a search over all of it on
// top. On a phone Settings opens on that list as a page of its own.

import { useState, type ReactNode } from "react";
import { IconBell, IconBuilding, IconChevronRight, IconCoins, IconFileText, IconLock, IconMessage, IconRoute, IconUser, IconUsers, type Icon } from "@tabler/icons-react";
import type { Me } from "../api";
import { k, t } from "../i18n";
import { usePhone } from "../phone";
import { Link, navigate, useSearch } from "../router";
import { PageHead, SearchField } from "../ui";
import { findSettings, type Place } from "../settingsearch";
import { SpaceFrame, SpaceNav } from "./SpaceFrame";

export type SettingsTab = "me" | "notices" | "firm" | "channels" | "routing" | "spend" | "access" | "signin" | "audit";

export const SETTINGS_TITLE: Record<SettingsTab, string> = {
  me: k("Profile"),
  notices: k("Notifications"),
  firm: k("Company details"),
  channels: k("Chat and email"),
  routing: k("Who handles what"),
  spend: k("AI costs"),
  access: k("People"),
  signin: k("Sign-in"),
  audit: k("Audit log"),
};

const ICONS: Record<SettingsTab, Icon> = { me: IconUser, notices: IconBell, firm: IconBuilding, channels: IconMessage, routing: IconRoute, spend: IconCoins, access: IconUsers, signin: IconLock, audit: IconFileText };
const GROUPS: { label: string; tabs: SettingsTab[] }[] = [
  { label: k("You"), tabs: ["me", "notices"] },
  { label: k("Firm"), tabs: ["firm", "channels", "routing", "spend"] },
  { label: k("Access"), tabs: ["access", "signin", "audit"] },
];

/** Which page the address opens: the company's for someone who may manage, and their own for everyone else. Sign-in, the
 * directory and the audit log were parts of `access`, and `integrations` was the channels' name, so links to those still
 * open them. */
export function tabOf(search: URLSearchParams, manager: boolean): SettingsTab {
  const raw = search.get("tab");
  if (raw === "notices") return raw;
  if (!manager || raw === "me" || (!raw && search.get("sheet"))) return "me";
  if (raw === "access") {
    const [setup, sheet] = [search.get("setup"), search.get("sheet")?.split(":")[0] ?? ""];
    if (setup === "siem" || sheet === "audit" || sheet === "export") return "audit";
    return setup || ["scim", "group", "map", "directory"].includes(sheet) ? "signin" : "access";
  }
  if (raw === "integrations") return "channels";
  return raw && raw in ICONS ? (raw as SettingsTab) : "firm";
}

type Line = { id: string; href: string; label: string; Glyph?: Icon; on: boolean };

/** The groups with their pages, or while something is looked for, the pages that hold it with what was found there. */
function useLines(search: string, manager: boolean): { label: string; lines: Line[] }[] {
  const address = useSearch();
  const at = tabOf(address, manager);
  if (search.trim()) {
    const name = (place: Place) => t(place in SETTINGS_TITLE ? SETTINGS_TITLE[place as SettingsTab] : k("Build"));
    const found = findSettings(search, manager);
    return [...new Set(found.map((f) => f.place))].map((place) => ({
      label: name(place),
      lines: found.filter((f) => f.place === place).map((f) => ({ id: `found:${f.href}`, href: f.href, label: f.name, on: false })),
    }));
  }
  return GROUPS.filter((g) => manager || g.label === "You").map((g) => ({
    label: t(g.label),
    lines: g.tabs.map((id) => ({ id, href: `/settings?tab=${id}`, label: t(SETTINGS_TITLE[id]), Glyph: ICONS[id], on: at === id })),
  }));
}

function useSettingsFind(manager: boolean) {
  const [search, setSearch] = useState("");
  const groups = useLines(search, manager);
  const first = groups[0]?.lines[0];
  const box = (
    <SearchField
      className="settings-find"
      value={search}
      onChange={setSearch}
      placeholder={t("Find a setting")}
      onKeyDown={(e) => {
        if (e.key === "Enter" && search.trim() && first) navigate(first.href);
        if (e.key === "Escape") setSearch("");
      }}
    />
  );
  return { groups, box: groups.length ? box : <>{box}<p className="meta settings-none">{t("Nothing found.")}</p></> };
}

export function SettingsFrame({ me, children }: { me: Me; children: ReactNode }) {
  const { groups, box } = useSettingsFind(Boolean(me.may_manage));
  // A phone searches in Settings' own list.
  const phone = usePhone();
  const nav = groups.map((g) => ({
    label: g.label,
    sections: g.lines.map(({ Glyph, ...line }) => ({ ...line, lead: Glyph ? <Glyph size={16} aria-hidden="true" /> : undefined })),
  }));
  return (
    <SpaceFrame nav={<SpaceNav title={t("Settings")} top={phone ? undefined : box} groups={nav} />} routeKey="settings">
      {children}
    </SpaceFrame>
  );
}

/** On a phone, all of Settings as a list to go into. */
export function SettingsList({ me }: { me: Me }) {
  const { groups, box } = useSettingsFind(Boolean(me.may_manage));
  return (
    <div className="page" data-loaded>
      <PageHead title={t("Settings")} />
      <div className="cards">
        {box}
        {groups.map((g) => (
          <section key={g.label} className="card rows" aria-label={g.label}>
            <h2>{g.label}</h2>
            {g.lines.map(({ id, href, label, Glyph }) => (
              <Link key={id} href={href} className="row" data-nav={id}>
                {Glyph ? <Glyph size={20} aria-hidden="true" /> : null}
                <span className="grow truncate">{label}</span>
                <IconChevronRight className="setting-goes" size={16} aria-hidden="true" />
              </Link>
            ))}
          </section>
        ))}
      </div>
    </div>
  );
}

/** Whether the address is Settings itself, which a phone shows as its list. */
export function useSettingsList(): boolean {
  const search = useSearch();
  return usePhone() && !["tab", "setup", "channel", "sheet", "connect"].some((key) => search.get(key)) && !window.location.hash;
}
