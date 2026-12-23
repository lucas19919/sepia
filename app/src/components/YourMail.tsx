// Settings' Me: a person's own mailbox on the mail server Sepia runs, the shared ones they read, and an app
// password for each phone or mail app, shown once as it's made. Nothing shows while Sepia doesn't run the firm's mail.
// Built, Anna's Me.

import { useState, type FormEvent } from "react";
import { IconCopy, IconPlus } from "@tabler/icons-react";
import { mailServer, type MyMail } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp, levelName } from "../format";
import { t } from "../i18n";
import { Button, Field, Section, TextInput, useToast } from "../ui";

/** A size in bytes, as the mailbox's page shows it. */
export function sizeOf(bytes?: number | null): string {
  if (bytes === undefined || bytes === null) return "—";
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  return `${Math.max(0, Math.round(bytes / 1e3))} KB`;
}

function Copy({ value, label }: { value: string; label: string }) {
  const toast = useToast();
  return (
    <Button
      variant="ghost"
      icon={<IconCopy size={14} aria-hidden="true" />}
      label={label}
      onClick={() => void navigator.clipboard?.writeText(value).then(() => toast({ text: t("Copied.") }), () => undefined)}
    />
  );
}

export function YourMail() {
  const read = useLoad<MyMail>(() => mailServer.mine().catch(() => ({ on: false })), []);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");
  const [made, setMade] = useState<{ name: string; user: string; password: string }>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const mail = read.data;
  if (!mail?.on || !mail.mailbox) return null;

  const make = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      const fresh = await mailServer.makePassword(name.trim());
      setMade({ name: fresh.name, user: fresh.user, password: fresh.password });
      setNaming(false);
      setName("");
      read.reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const revoke = async (id: string) => {
    setProblem(undefined);
    try {
      await mailServer.revokePassword(id);
      read.reload();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const host = mail.settings?.host ?? "";
  return (
    <>
      <Section title={t("Your mailbox")} id="your-mail" className="your-mail">
        <div className="card mail-card">
          <dl className="pairs">
            <dt>{t("Address")}</dt>
            <dd data-my-mailbox="">{mail.mailbox.address}</dd>
            <dt>{t("Kept")}</dt>
            <dd>{t("This server")}</dd>
            <dt>{t("Size")}</dt>
            <dd>{sizeOf(mail.mailbox.bytes)}</dd>
          </dl>
          {naming ? (
            <form className="btn-row mt-4" onSubmit={make}>
              <Field label={t("Which phone or app")}>
                <TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Phone")} autoFocus />
              </Field>
              <Button type="submit" variant="primary" disabled={busy || !name.trim()}>{t("Make")}</Button>
              <Button type="button" onClick={() => setNaming(false)}>{t("Cancel")}</Button>
            </form>
          ) : (
            <div className="btn-row mt-4">
              <Button variant="primary" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => setNaming(true)}>{t("Add a phone")}</Button>
            </div>
          )}
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
          {made ? (
            <section className="card token-fresh mt-4" aria-label={made.name} data-app-password="">
              <div className="btn-row">
                <span className="strong grow">{made.name}</span>
                <span className="meta">{t("Shown once")}</span>
              </div>
              <dl className="pairs mt-2">
                <dt>{t("User")}</dt>
                <dd>{made.user}</dd>
                <dt>{t("Server")}</dt>
                <dd>{host}</dd>
              </dl>
              <div className="token-copy mt-2">
                <p className="token-code" data-password="">{made.password}</p>
                <Copy value={made.password} label={t("Copy password")} />
              </div>
              <p className="meta mt-2">{t("For mail, contacts and calendars.")}</p>
            </section>
          ) : null}
          {mail.app_passwords?.length ? (
            <div className="rows mt-4">
              {mail.app_passwords.map((p) => (
                <div key={p.id} className="token-row" data-app-password-row={p.id}>
                  <div className="grow">
                    <div className="row-title">{p.name}</div>
                    <div className="row-sub">{t("Made {when}", { when: formatStamp(p.made_at) })}</div>
                  </div>
                  <Button onClick={() => void revoke(p.id)}>{t("Revoke")}</Button>
                </div>
              ))}
            </div>
          ) : null}
        </div>
      </Section>
      {mail.shared?.length ? (
        <Section title={t("Shared")} className="your-shared-mail">
          <div className="card rows">
            {mail.shared.map((s) => (
              <div key={s.address} className="token-row" data-shared-mailbox={s.address}>
                <div className="grow">
                  <div className="row-title">{s.address}</div>
                  <div className="row-sub">{levelName(s.level)}</div>
                </div>
              </div>
            ))}
          </div>
        </Section>
      ) : null}
    </>
  );
}
