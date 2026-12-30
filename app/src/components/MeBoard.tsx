// Everyone's own settings. Me is who they are, how Sepia looks to them, their own AI, which acts as them, and their mailbox
// where Sepia runs the firm's mail. Notifications is where their notices go, and their accounts on the firm's channels.

import type { ReactNode } from "react";
import { tool, type Me } from "../api";
import { levelName } from "../format";
import { rememberNames } from "../people";
import { usePhone } from "../phone";
import { setTheme, useTheme } from "../theme";
import { setDensity, useDensity } from "../lists";
import { LANGUAGES, setLanguage, t, useLanguage, type Language } from "../i18n";
import { useToast } from "../ui";
import { densities } from "./DensitySetting";
import { LoadingPage } from "./Loading";
import { useAccounts } from "./MyAccounts";
import { useNotifications } from "./NotificationSettings";
import { SettingPage, useSaving, type Setting } from "./SettingForm";
import { useYourAI } from "./YourAI";
import { useYourMail } from "./YourMail";

export function MePage({ me, title, actions, onMeChanged }: { me: Me; title: string; actions: ReactNode; onMeChanged?: () => void }) {
  const toast = useToast();
  const saving = useSaving();
  const phone = usePhone();
  const [language, theme, density] = [useLanguage(), useTheme(), useDensity()];
  const ai = useYourAI();
  const mail = useYourMail();
  const [you, look, here] = [t("You"), t("Look"), t("This device")];
  /** Keeps the name people read, "Ida Berg" beside the sign-in name `ida`. Each person sets their own. */
  const rename = (name: string) => saving(async () => {
    const kept = (await tool("set_name", { name })) as { name?: string | null };
    rememberNames({ [me.id]: kept.name ?? null });
    onMeChanged?.();
  }, t("Name saved."));
  const speak = async (next: string) => {
    const why = await saving(async () => {
      await tool("set_language", { language: next });
      await setLanguage(next as Language);
    });
    toast({ text: why ?? t("Language saved.") });
  };
  const settings: Setting[] = [
    { id: "name", part: you, name: t("Your name"), typed: [{ value: me.name ?? "", placeholder: me.id, autoComplete: "name", maxLength: 80, save: rename }] },
    { id: "username", part: you, name: t("Username"), said: me.id },
    { id: "clearance", part: you, name: t("Can read"), said: [levelName(me.level), ...me.compartments].join(" · ") },
    { id: "language", part: look, name: t("Language"), picked: { value: language, options: LANGUAGES.map((l) => ({ value: l.value, label: l.label })), pick: (next) => void speak(next) } },
    {
      id: "appearance",
      part: look,
      name: t("Appearance"),
      note: here,
      picked: { value: theme, options: [{ value: "system", label: t("System") }, { value: "light", label: t("Light") }, { value: "dark", label: t("Dark") }], pick: (next) => setTheme(next as typeof theme) },
    },
    // On a phone a table is rows of two lines, which density doesn't change.
    ...(phone ? [] : [{ id: "density", part: look, name: t("Table density"), note: here, picked: { value: density, options: densities(), pick: (next: string) => setDensity(next as typeof density) } }]),
    ...ai.settings,
    ...mail.settings,
  ];
  return <SettingPage title={title} actions={actions} settings={settings}>{ai.sheet}{mail.sheet}</SettingPage>;
}

export function NoticesPage({ title }: { title: string }) {
  const settings = [...useNotifications(), ...useAccounts()];
  return settings.length ? <SettingPage title={title} settings={settings} /> : <LoadingPage path="/settings" />;
}
