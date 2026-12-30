// Notifications: where a mention, a watch firing and a decision waiting past its due time reach you, and how often.

import { tool } from "../api";
import { useLoad } from "../load";
import { useToast } from "../ui";
import { k, t } from "../i18n";
import { useSaving, type Setting } from "./SettingTable";

type Choice = { kind: "mention" | "watch" | "past_due"; place: "channel" | "email" | "sepia"; often: "now" | "digest"; chosen: boolean };
type Read = { choices: Choice[]; channel?: string | null; chats?: string[]; set_up?: string | null; email?: string | null; mail_set_up: boolean };

const KIND_LABEL: Record<Choice["kind"], string> = {
  mention: k("Mentions"),
  watch: k("Your watches"),
  past_due: k("Past due"),
};

const CARRIERS: Record<string, string> = { slack: "Slack", discord: "Discord", teams: "Teams" };
const carrierLabel = (channel?: string | null) => (channel ? (CARRIERS[channel] ?? channel) : t("Chat"));

export function useNotifications(): Setting[] {
  const read = useLoad<Read>(() => tool("notifications", {}) as Promise<Read>, []);
  const saving = useSaving();
  const toast = useToast();
  const r = read.data;
  if (!r) return [];
  const send = async (args: Record<string, unknown>, said: string) => {
    toast({ text: (await saving(() => tool("set_notifications", args))) ?? said });
    read.reload();
  };
  const part = t("Notifications");
  const chats = r.chats ?? [];
  const chat = carrierLabel(r.channel ?? r.set_up);
  // Where and how often are one choice, and a place that isn't linked can't be picked.
  const places = [
    { value: "sepia:now", label: t("Only in Sepia") },
    { value: "channel:now", label: t("{place}, at once", { place: chat }), disabled: !r.channel },
    { value: "channel:digest", label: t("{place}, once a day", { place: chat }), disabled: !r.channel },
    { value: "email:now", label: t("{place}, at once", { place: t("Email") }), disabled: !r.email },
    { value: "email:digest", label: t("{place}, once a day", { place: t("Email") }), disabled: !r.email },
  ];
  return [
    ...(chats.length > 1 ? [{
      id: "chat",
      part,
      name: t("Preferred chat"),
      picked: {
        value: r.channel ?? chats[0]!,
        options: chats.map((c) => ({ value: c, label: carrierLabel(c) })),
        pick: (picked: string) => void send({ chat: picked }, t("Notices and questions go to {chat}.", { chat: carrierLabel(picked) })),
      },
    }] : []),
    ...r.choices.map((c) => ({
      id: `notice:${c.kind}`,
      part,
      name: t(KIND_LABEL[c.kind]),
      note: t("Everywhere"),
      picked: {
        value: c.place === "sepia" ? "sepia:now" : `${c.place}:${c.often}`,
        options: places,
        pick: (picked: string) => {
          const [place, often] = picked.split(":");
          void send({ kind: c.kind, place, often }, t("Notifications saved."));
        },
      },
    })),
  ];
}
