// Everyone's own settings in one table: who they are and how Sepia looks to them, where their notices go, their accounts on
// the firm's channels, their own AI, which acts as them, and their mailbox where Sepia runs the firm's mail.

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
import { useAccounts } from "./MyAccounts";
import { useNotifications } from "./NotificationSettings";
import { SettingTable, useSaving, type Setting } from "./SettingTable";
import { useYourAI } from "./YourAI";
import { useYourMail } from "./YourMail";

export function MePage({ me, title, actions, onMeChanged }: { me: Me; title: string; actions: ReactNode; onMeChanged?: () => void }) {
  const toast = useToast();
  const saving = useSaving();
  const phone = usePhone();
  const [language, theme, density] = [useLanguage(), useTheme(), useDensity()];
  const notifications = useNotifications();
  const accounts = useAccounts();
  const ai = useYourAI();
  const mail = useYourMail();
  const you = t("You");
  const [everywhere, here] = [t("Everywhere"), t("This device")];
  /** Keeps the name people read, "Ida Berg" beside the sign-in name `ida`. Each person sets their own. */
  const rename = (name: string) => saving(async () => {
    const kept = (await tool("set_name", { name })) as { name?: string | null };
    rememberNames({ [me.id]: kept.name ?? null });
    onMeChanged?.();
  }, t("Name saved."));
  const speak = async (next: string) => {
    const why = await saving(async () => {
      await tool("set_language", { language: next });
      setLanguage(next as Language);
    });
    toast({ text: why ?? t("Language saved.") });
  };
  const settings: Setting[] = [
    { id: "name", part: you, name: t("Your name"), note: everywhere, typed: [{ value: me.name ?? "", placeholder: me.id, autoComplete: "name", maxLength: 80, save: rename }] },
    { id: "username", part: you, name: t("Username"), said: me.id, note: everywhere },
    { id: "clearance", part: you, name: t("Clearance"), said: [levelName(me.level), ...me.compartments].join(" · "), note: everywhere },
    { id: "language", part: you, name: t("Language"), note: everywhere, picked: { value: language, options: LANGUAGES.map((l) => ({ value: l.value, label: String(l.label) })), pick: (next) => void speak(next) } },
    {
      id: "appearance",
      part: you,
      name: t("Appearance"),
      note: here,
      picked: { value: theme, options: [{ value: "system", label: t("System") }, { value: "light", label: t("Light") }, { value: "dark", label: t("Dark") }], pick: (next) => setTheme(next as typeof theme) },
    },
    // On a phone a table is rows of two lines, which density doesn't change.
    ...(phone ? [] : [{ id: "density", part: you, name: t("Table density"), note: here, picked: { value: density, options: densities(), pick: (next: string) => setDensity(next as typeof density) } }]),
    ...notifications,
    ...accounts,
    ...ai.settings,
    ...mail.settings,
  ];
  return <SettingTable title={title} actions={actions} settings={settings} note={t("Applies to")}>{ai.sheet}{mail.sheet}</SettingTable>;
}
