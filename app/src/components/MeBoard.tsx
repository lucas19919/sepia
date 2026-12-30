// Everyone's own settings, a row each: their name, their language, where their notices go, their accounts on the
// firm's channels, their mailbox where Sepia runs the firm's mail, and their own AI, which acts as them.

import { aiTokens, mailServer, type AiToken, type Me, type MyMail } from "../api";
import { useLoad } from "../load";
import { navigate, useSearch } from "../router";
import { plural } from "../format";
import { t } from "../i18n";
import { LanguageSetting } from "./LanguageSetting";
import { ThemeSetting } from "./ThemeSetting";
import { DensitySetting } from "./DensitySetting";
import { linkedCount, MyAccounts, readAccounts } from "./MyAccounts";
import { NameSetting } from "./NameSetting";
import { NotificationSettings, placesSaid, readNotifications } from "./NotificationSettings";
import { SettingRows, type SettingItem } from "./SideSheet";
import { YourAI } from "./YourAI";
import { YourMail } from "./YourMail";

const href = (setting?: string) => `/settings?tab=me${setting ? `&sheet=${setting}` : ""}`;

export function MeBoard({ me, onMeChanged }: { me: Me; onMeChanged?: () => void }) {
  // Each row says how its part stands, read again as one opens or closes.
  const open = useSearch().get("sheet");
  const notices = useLoad(() => readNotifications().catch(() => undefined), [open]);
  const accounts = useLoad(() => readAccounts().catch(() => undefined), [open]);
  const mail = useLoad<MyMail>(() => mailServer.mine().catch(() => ({ on: false })), []);
  const ai = useLoad<{ tokens: AiToken[] }>(() => aiTokens.list().catch(() => ({ tokens: [] })), [open]);
  const linked = accounts.data ? linkedCount(accounts.data) : 0;
  const tokens = ai.data?.tokens.length ?? 0;
  const items: SettingItem[] = [
    { id: "name", name: t("Your name"), state: me.name ?? t("No name yet"), body: <NameSetting me={me} onSaved={() => { navigate(href()); onMeChanged?.(); }} /> },
    { id: "language", name: t("Language"), choice: <LanguageSetting /> },
    { id: "theme", name: t("Appearance"), choice: <ThemeSetting /> },
    { id: "density", name: t("Table density"), choice: <DensitySetting /> },
    { id: "notifications", name: t("Notifications"), state: notices.data ? placesSaid(notices.data) : undefined, body: <NotificationSettings /> },
    { id: "accounts", name: t("Linked accounts"), state: linked ? t("{n} linked", { n: linked }) : t("Not linked"), body: <MyAccounts /> },
    ...(mail.data?.on && mail.data.mailbox ? [{ id: "mail", name: t("Your mailbox"), state: mail.data.mailbox.address, body: <YourMail /> }] : []),
    { id: "ai", name: t("Your AI"), state: tokens ? plural(tokens, t("token"), t("tokens")) : t("Not connected"), body: <YourAI /> },
  ];
  return <SettingRows label={t("Me")} items={items} href={href} />;
}
