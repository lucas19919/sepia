// Notifications: where a mention, a watch firing and a decision waiting past its due time reach you, and how often.
// Rendered as Sepia's clean `.card.rows` list (no wide spreadsheet tables or stretched dropdowns).

import { useState } from "react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { Field, Section, Segmented, Select, useToast } from "../ui";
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

/** `stamp` changes when a link is made or undone elsewhere on the page, so the chats offered are read again. */
export function NotificationSettings({ stamp }: { stamp?: number }) {
  const read = useLoad<Read>(() => tool("notifications", {}), [stamp]);
  const toast = useToast();
  const [problem, setProblem] = useState<string>();
  const r = read.data;
  if (!r) return read.problem ? <Section title={t("Notifications")}><p className="problem">{read.problem}</p></Section> : null;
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
    <Section title={t("Notifications")}>
      {problem ? <p className="problem mb-3" role="alert">{problem}</p> : null}
      {chats.length > 1 ? (
        <div className="notification-chat mb-3">
          <Field label={t("Preferred chat")} inline>
            <Select
              aria-label={t("Preferred chat")}
              size="s"
              value={r.channel ?? chats[0]}
              options={chats.map((c) => ({ value: c, label: carrierLabel(c) }))}
              onChange={(chat) => void send({ chat }, t("Notices and questions go to {chat}.", { chat: carrierLabel(chat) }))}
            />
          </Field>
        </div>
      ) : null}
      <div className="card rows" aria-label={t("Notifications")}>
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
    </Section>
  );
}
