// Settings' Me: a person's own mailbox on the mail server Sepia runs, the shared ones they read, and an app
// password for each phone or mail app, shown once as it's made. Nothing shows while Sepia doesn't run the firm's mail.

import { useState, type ReactNode } from "react";
import { mailServer, type MyMail } from "../api";
import { useLoad } from "../load";
import { formatStamp, levelName, formatBytes } from "../format";
import { t } from "../i18n";
import { Button, useToast } from "../ui";
import { CopyButton } from "./Copy";
import { FactLine } from "./RecordParts";
import { useSaving, type Setting } from "./SettingForm";
import { SideSheet } from "./SideSheet";

export function useYourMail(): { settings: Setting[]; sheet?: ReactNode } {
  const read = useLoad<MyMail>(() => mailServer.mine().catch(() => ({ on: false })), []);
  const [made, setMade] = useState<{ name: string; user: string; password: string }>();
  const saving = useSaving();
  const toast = useToast();
  const mail = read.data;
  if (!mail?.on || !mail.mailbox) return { settings: [] };
  const part = t("Your mailbox");
  const make = (name: string) => saving(async () => {
    const fresh = await mailServer.makePassword(name);
    setMade({ name: fresh.name, user: fresh.user, password: fresh.password });
    read.reload();
  });
  const revoke = async (id: string) => {
    const why = await saving(() => mailServer.revokePassword(id));
    if (why) toast({ text: why });
    read.reload();
  };
  return {
    settings: [
      { id: "mailbox", part, name: t("Address"), said: <span data-my-mailbox="">{mail.mailbox.address}</span> },
      { id: "mailbox:size", part, name: t("Size"), said: formatBytes(mail.mailbox.bytes) },
      ...(mail.shared ?? []).map((s) => ({ id: `shared:${s.address}`, part, name: t("Shared"), said: `${s.address} · ${levelName(s.level)}` })),
      ...(mail.app_passwords ?? []).map((p) => ({
        id: `phone:${p.id}`,
        part,
        name: p.name,
        said: t("Made {when}", { when: formatStamp(p.made_at) }),
        end: <Button variant="ghost" size="s" onClick={() => void revoke(p.id)}>{t("Revoke")}</Button>,
      })),
      { id: "phone", part, name: t("Add a phone"), typed: [{ value: "", placeholder: t("Which phone or app"), save: make, submit: t("Add") }] },
    ],
    sheet: made ? (
      <SideSheet title={made.name} sub={t("Shown once")} onClose={() => setMade(undefined)} data-app-password="">
        <div>
          <FactLine name={t("User")}>{made.user}</FactLine>
          <FactLine name={t("Server")}>{mail.settings?.host}</FactLine>
        </div>
        <div className="token-copy">
          <p className="token-code" data-password="">{made.password}</p>
          <CopyButton value={made.password} label={t("Copy password")} />
        </div>
        <p className="meta">{t("For mail, contacts and calendars.")}</p>
      </SideSheet>
    ) : undefined,
  };
}
