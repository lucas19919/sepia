// Everyone's own settings, a row each: their name, their language, where their notices go, their accounts on the
// firm's channels, their mailbox where Sepia runs the firm's mail, and their own AI, which acts as them.

import type { ReactNode } from "react";
import { IconBell, IconLanguage, IconMail, IconMessage, IconSparkles, IconUser } from "@tabler/icons-react";
import { aiTokens, mailServer, type AiToken, type Me, type MyMail } from "../api";
import { useLoad } from "../load";
import { navigate, useSearch } from "../router";
import { plural } from "../format";
import { LANGUAGES, t, useLanguage } from "../i18n";
import { LanguageSetting } from "./LanguageSetting";
import { linkedCount, MyAccounts, readAccounts } from "./MyAccounts";
import { NameSetting } from "./NameSetting";
import { NotificationSettings, placesSaid, readNotifications } from "./NotificationSettings";
import { SettingRows, type SettingItem } from "./SideSheet";
import { YourAI } from "./YourAI";
import { YourMail } from "./YourMail";

const href = (setting?: string) => `/settings${setting ? `?sheet=${setting}` : ""}`;
const glyph = (icon: ReactNode) => <span className="glyph brand">{icon}</span>;

export function MeBoard({ me, onMeChanged }: { me: Me; onMeChanged?: () => void }) {
  const shown = useLanguage();
  // Each row says how its part stands, read again as a sheet opens or closes.
  const open = useSearch().get("sheet");
  const notices = useLoad(() => readNotifications().catch(() => undefined), [open]);
  const accounts = useLoad(() => readAccounts().catch(() => undefined), [open]);
  const mail = useLoad<MyMail>(() => mailServer.mine().catch(() => ({ on: false })), []);
  const ai = useLoad<{ tokens: AiToken[] }>(() => aiTokens.list().catch(() => ({ tokens: [] })), [open]);
  const linked = accounts.data ? linkedCount(accounts.data) : 0;
  const tokens = ai.data?.tokens.length ?? 0;
  const items: SettingItem[] = [
    { id: "name", name: t("Your name"), state: me.name ?? t("No name yet"), mark: glyph(<IconUser size={16} aria-hidden="true" />), body: <NameSetting me={me} onSaved={() => { navigate(href()); onMeChanged?.(); }} /> },
    { id: "language", name: t("Language"), state: String(LANGUAGES.find((l) => l.value === shown)?.label ?? ""), mark: glyph(<IconLanguage size={16} aria-hidden="true" />), body: <LanguageSetting /> },
    { id: "notifications", name: t("Notifications"), state: notices.data ? placesSaid(notices.data) : undefined, mark: glyph(<IconBell size={16} aria-hidden="true" />), body: <NotificationSettings /> },
    { id: "accounts", name: t("Linked accounts"), state: linked ? t("{n} linked", { n: linked }) : t("Not linked"), mark: glyph(<IconMessage size={16} aria-hidden="true" />), body: <MyAccounts /> },
    ...(mail.data?.on && mail.data.mailbox ? [{ id: "mail", name: t("Your mailbox"), state: mail.data.mailbox.address, mark: glyph(<IconMail size={16} aria-hidden="true" />), body: <YourMail /> }] : []),
    { id: "ai", name: t("Your AI"), state: tokens ? plural(tokens, t("token"), t("tokens")) : t("Not connected"), mark: glyph(<IconSparkles size={16} aria-hidden="true" />), body: <YourAI /> },
  ];
  return <SettingRows label={t("Me")} items={items} href={href} />;
}
