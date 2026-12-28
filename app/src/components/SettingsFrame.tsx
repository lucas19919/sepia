// Settings' frame: its sections in a column beside the page, there before the page itself is.

import type { ReactNode } from "react";
import { IconBuilding, IconCoins, IconMessage, IconRoute, IconShieldLock, IconUser } from "@tabler/icons-react";
import type { Me } from "../api";
import { k, t } from "../i18n";
import { Link, useSearch } from "../router";
import { Column, useColumnFolded } from "./ColumnFold";

export type SettingsTab = "me" | "firm" | "channels" | "spend" | "access" | "routing";

export const SETTINGS_TITLE: Record<SettingsTab, string> = {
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
      <span className="subnav-label">{text}</span>
    </Link>
  );
  return (
    <Column title={t("Settings")}>
      {item("/settings?tab=firm", "firm", t("Firm"), <IconBuilding size={16} aria-hidden="true" />)}
      {item("/settings?tab=channels", "channels", t("Channels"), <IconMessage size={16} aria-hidden="true" />)}
      {item("/settings?tab=spend", "spend", t("Spend"), <IconCoins size={16} aria-hidden="true" />)}
      {item("/settings?tab=access", "access", t("Access"), <IconShieldLock size={16} aria-hidden="true" />)}
      {item("/settings?tab=routing", "routing", t("Routing"), <IconRoute size={16} aria-hidden="true" />)}
      {item("/settings?tab=me", "me", t("Me"), <IconUser size={16} aria-hidden="true" />)}
    </Column>
  );
}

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
  const tab = tabOf(useSearch(), Boolean(me.may_manage));
  const folded = useColumnFolded();
  if (!me.may_manage) return children;
  return (
    <div className={`subnav-shell${folded ? " folded" : ""}`}>
      <SettingsNav at={tab} />
      <div className="subnav-main min-w-0">{children}</div>
    </div>
  );
}
