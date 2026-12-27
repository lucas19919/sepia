// Notifications: where a mention, a watch firing and a decision waiting past its due time reach you, and how often.
// Rendered as Sepia's clean `.card.rows` list (no wide spreadsheet tables or stretched dropdowns).

import { useState } from "react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { Field, Segmented, Select, useToast } from "../ui";
import { k, t } from "../i18n";

type Choice = { kind: "mention" | "watch" | "past_due"; place: "channel" | "email" | "sepia"; often: "now" | "digest"; chosen: boolean };
type Read = { choices: Choice[]; channel?: string | null; chats?: string[]; set_up?: string | null; email?: string | null; mail_set_up: boolean };

const KIND_LABEL: Record<Choice["kind"], string> = {
  mention: k("Mentions"),
  watch: k("Your watches"),
  past_due: k("Past due"),
};

const CARRIERS: Record<string, string> = { slack: "Slack", discord: "Discord", teams: "Teams" };
const carrierLabel = (channel?: string | null) => (channel ? (CARRIERS[channel] ?? channel) : t("Chat"));

export const readNotifications = () => tool("notifications", {}) as Promise<Read>;

/** Where a person's notices go, in a few words. */
export function placesSaid(r: Read): string {
  const out = [...new Set(r.choices.map((c) => c.place))].filter((p) => p !== "sepia").map((p) => (p === "email" ? t("Email") : carrierLabel(r.channel ?? r.set_up)));
  return out.length ? out.join(" · ") : t("Only in Sepia");
}

export function NotificationSettings() {
  const read = useLoad<Read>(readNotifications, []);
  const toast = useToast();
  const [problem, setProblem] = useState<string>();
  const r = read.data;
  if (!r) return read.problem ? <p className="problem mt-4">{read.problem}</p> : null;
  const send = async (args: Record<string, unknown>, said: string) => {
    setProblem(undefined);
    try {
      await tool("set_notifications", args);
      toast({ text: said });
      read.reload();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const set = (choice: Choice, change: Partial<Choice>) => {
    const next = { ...choice, ...change };
    return send({ kind: next.kind, place: next.place, often: next.often }, t("Notifications saved."));
  };
  const chats = r.chats ?? [];
  const chat = carrierLabel(r.channel ?? r.set_up);
  const places = [
    { value: "channel", label: chat, hint: r.channel ? t("Direct message") : t("Not linked"), disabled: !r.channel },
    { value: "email", label: t("Email"), hint: r.email ? r.email : r.mail_set_up ? t("No address") : t("Not configured"), disabled: !r.email },
    { value: "sepia", label: t("Only in Sepia") },
  ];
  return (
    <>
      {problem ? <p className="problem mb-3" role="alert">{problem}</p> : null}
      {chats.length > 1 ? (
        <div className="connect-part">
          <Field label={t("Preferred chat")}>
            <Select
              aria-label={t("Preferred chat")}
              value={r.channel ?? chats[0]}
              options={chats.map((c) => ({ value: c, label: carrierLabel(c) }))}
              onChange={(chat) => void send({ chat }, t("Notices and questions go to {chat}.", { chat: carrierLabel(chat) }))}
            />
          </Field>
        </div>
      ) : null}
      <div className="card rows setup-rows" aria-label={t("Notifications")}>
        {r.choices.map((c) => (
          <div key={c.kind} className="row" data-kind={c.kind}>
            <div className="grow">
              <div className="row-title">{t(KIND_LABEL[c.kind])}</div>
              <div className="row-sub">
                {c.place === "sepia" ? t("In Home and Decisions") : c.often === "digest" ? t("Daily digest") : t("At once")}
              </div>
            </div>
            <div className="settings-row-actions">
              {c.place !== "sepia" ? (
                <Segmented
                  aria-label={t("{kind}: how often", { kind: t(KIND_LABEL[c.kind]) })}
                  size="s"
                  value={c.often}
                  onChange={(often) => void set(c, { often })}
                  options={[
                    { value: "now", label: t("At once") },
                    { value: "digest", label: t("Daily digest") },
                  ]}
                />
              ) : null}
              <Select
                className="settings-compact-select"
                aria-label={t("{kind}: where", { kind: t(KIND_LABEL[c.kind]) })}
                size="s"
                value={c.place}
                options={places}
                onChange={(place) => void set(c, { place: place as Choice["place"] })}
              />
            </div>
          </div>
        ))}
      </div>
    </>
  );
}
