// Mail: reading and changing its settings, and the replies that named nothing Sepia sent, which wait to be dropped or
// put on the decision they answer, from Email's sheet in Settings' Channels (`Setups.tsx`), where mail is set up. A
// person's own address is in Me.

import { useState } from "react";
import { IconTrash } from "@tabler/icons-react";
import { Refused, SignedOut } from "../api";
import { formatStamp, formatWhen } from "../format";
import { t } from "../i18n";
import { words } from "./Answers";
import { Button, TextInput } from "../ui";

type Setup = { system: string; app_url: string; digest_hour: number; login_env: string; highest_level?: string | null; compartments?: string[] };
type Person = { person: string; address: string; digest: boolean; set_by: string; set_at: string };
type Inbox = { system: string; read_at?: string | null; problem?: string | null };
type Held = { reply: number; system: string; received_at: string; from?: string | null; subject?: unknown; text?: unknown; automatic?: boolean; withheld?: boolean };
export type MailRead = {
  configured: boolean;
  digest_hour?: number | null;
  may_manage: boolean;
  me?: { address: string; digest: boolean } | null;
  setup?: Setup | null;
  /** The model's compartments, which a manager may name for mail. */
  compartments?: string[];
  people?: Person[];
  messages?: Record<string, number>;
  inbox?: Inbox[];
  held?: Held[];
};

export async function mail(body?: Record<string, unknown>): Promise<any> {
  const response = await fetch("/api/mail", {
    method: body === undefined ? "GET" : "POST",
    headers: { "Content-Type": "application/json", "X-Sepia": "1" },
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "same-origin",
  });
  if (response.status === 401) throw new SignedOut();
  const value = await response.json().catch(() => ({ error: "bad_reply", message: "Sepia's reply couldn't be read." }));
  if (value && typeof value.error === "string") throw new Refused(value);
  return value;
}

/** The hour a digest goes, in the reader's own time, from the hour in UTC that settings keep. */
export function localHour(utcHour: number): string {
  const at = new Date();
  at.setUTCHours(utcHour, 0, 0, 0);
  return formatWhen(at, { hour: "2-digit", minute: "2-digit" });
}

/** Replies that named nothing Sepia sent, for someone who may manage: each is dropped, or put on its decision. */
export function HeldReplies({ inbox, held, onChange }: { inbox: Inbox[]; held: Held[]; onChange: (body: Record<string, unknown>, said?: string) => Promise<unknown> }) {
  const [answers, setAnswers] = useState<Record<number, string>>({});
  return (
    <div className="mt-3" aria-label={t("Replies")}>
      <h3 className="section-title mb-2">{t("Replies")}</h3>
      {inbox.length === 0 ? (
        <p className="quiet t-s mb-2">{t("IMAP not configured.")}</p>
      ) : (
        <p className="quiet t-s mb-2">
          {inbox.map((i) => (i.problem ? `${i.system}: ${i.problem}` : t("{system}: last read {when}.", { system: i.system, when: i.read_at ? formatStamp(i.read_at) : t("never") }))).join(" ")}
        </p>
      )}
      {held.length === 0 ? (
        inbox.length ? <p className="soft small">{t("No unmatched replies.")}</p> : null
      ) : (
        <div className="table-wrap">
          <table className="table data">
            <thead>
              <tr>
                <th>{t("Received")}</th>
                <th>{t("From")}</th>
                <th>{t("Message")}</th>
                <th aria-label={t("Actions")} />
              </tr>
            </thead>
            <tbody>
              {held.map((h) => (
                <tr key={h.reply} data-held={h.reply}>
                  <td>{formatStamp(h.received_at)}</td>
                  <td>{h.withheld ? <span className="withheld">{t("Above your clearance")}</span> : (h.from ?? t("No address"))}</td>
                  <td data-said>
                    {h.withheld ? null : (
                      <>
                        {words(h.subject) ? <b>{words(h.subject)}</b> : null}
                        {h.automatic ? <> <span className="badge">{t("Auto-reply")}</span></> : null}
                        <span className="break pre-wrap"> {words(h.text).slice(0, 300) || t("(empty)")}</span>
                      </>
                    )}
                  </td>
                  <td className="settings-row-actions">
                    {h.withheld ? null : (
                      <form
                        className="settings-inline-form"
                        onSubmit={(e) => {
                          e.preventDefault();
                          void onChange({ do: "reply_answers", reply: h.reply, decision: Number(answers[h.reply]) }, t("Assigned to decision {id}.", { id: answers[h.reply] }));
                        }}
                      >
                        <TextInput
                          value={answers[h.reply] ?? ""}
                          onChange={(e) => setAnswers({ ...answers, [h.reply]: e.target.value })}
                          placeholder={t("Decision ID")}
                          aria-label={t("Decision ID")}
                          inputMode="numeric"
                          autoComplete="off"
                        />
                        <Button type="submit" size="s" disabled={!/^\d+$/.test((answers[h.reply] ?? "").trim())}>{t("Assign")}</Button>
                        <Button variant="ghost" size="s" icon={<IconTrash size={14} aria-hidden="true" />} label={t("Drop reply")} onClick={() => void onChange({ do: "drop_reply", reply: h.reply }, t("Reply dropped."))} />
                      </form>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
