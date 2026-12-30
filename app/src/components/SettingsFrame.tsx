// Settings' frame: its sections in a column beside the page, there before the page itself is.

import type { ReactNode } from "react";
import { IconBuilding, IconCoins, IconMessage, IconRoute, IconShieldLock, IconUser, type Icon } from "@tabler/icons-react";
import type { Me } from "../api";
import { k, t } from "../i18n";
import { useSearch } from "../router";
import { SpaceFrame, SpaceNav } from "./SpaceFrame";

export type SettingsTab = "me" | "firm" | "channels" | "spend" | "access" | "routing";

export const SETTINGS_TITLE: Record<SettingsTab, string> = {
  me: k("Me"),
  firm: k("Firm"),
  channels: k("Channels"),
  spend: k("Spend"),
  access: k("Access"),
  routing: k("Who handles what"),
};

const ICONS: Record<SettingsTab, Icon> = { firm: IconBuilding, channels: IconMessage, spend: IconCoins, access: IconShieldLock, routing: IconRoute, me: IconUser };

/** Which tab the address opens: Firm for someone who may manage, and Me for everyone else. A sheet with no tab beside it
 * is one of Me's. `integrations` was Channels' name before, and links to it still open Channels. */
export function tabOf(search: URLSearchParams, manager: boolean): SettingsTab {
  const raw = search.get("tab");
  if (!manager || raw === "me" || (!raw && search.get("sheet"))) return "me";
  if (raw === "access" || raw === "routing" || raw === "spend") return raw;
  if (raw === "channels" || raw === "integrations") return "channels";
  return "firm";
}

export function SettingsFrame({ me, children }: { me: Me; children: ReactNode }) {
  const at = tabOf(useSearch(), Boolean(me.may_manage));
  if (!me.may_manage) return children;
  const sections = (Object.keys(ICONS) as SettingsTab[]).map((id) => {
    const Glyph = ICONS[id];
    return { id, href: `/settings?tab=${id}`, label: t(SETTINGS_TITLE[id]), lead: <Glyph size={16} aria-hidden="true" />, on: at === id };
  });
  return (
    <SpaceFrame nav={<SpaceNav title={t("Settings")} groups={[{ sections }]} />} routeKey="settings">
      {children}
    </SpaceFrame>
  );
}
