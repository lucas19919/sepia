// Settings' Me: connecting one's own AI to Sepia over MCP. A token acts as the person who made it, through the
// guard, and every call it makes is on the audit log as theirs. It's shown once, as it's made, and can be revoked.
// Built.

import { useState, type FormEvent } from "react";
import { IconCopy, IconPlus } from "@tabler/icons-react";
import { aiTokens, type AiToken } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp } from "../format";
import { t } from "../i18n";
import { Button, Field, Section, TextInput, useToast } from "../ui";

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

export function YourAI() {
  const read = useLoad<{ tokens: AiToken[]; address?: string | null; path: string }>(() => aiTokens.list(), []);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");
  const [made, setMade] = useState<{ name: string; token: string }>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const address = read.data?.address ?? `${window.location.origin}${read.data?.path ?? "/api/mcp"}`;

  const make = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      const fresh = await aiTokens.make(name.trim());
      setMade({ name: fresh.name, token: fresh.token });
      setNaming(false);
      setName("");
      read.reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const revoke = async (id: number) => {
    setProblem(undefined);
    try {
      await aiTokens.revoke(id);
      read.reload();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const command = made ? `claude mcp add --transport http sepia ${address} --header "Authorization: Bearer ${made.token}"` : "";
  return (
    <Section title={t("Your AI")} id="your-ai" className="your-ai">
      <dl className="pairs">
        <dt>{t("Address")}</dt>
        <dd>
          <code data-mcp-address="">{address}</code> <Copy value={address} label={t("Copy address")} />
        </dd>
        <dt>{t("Acts as")}</dt>
        <dd>{t("You, audited")}</dd>
      </dl>
      {naming ? (
        <form className="btn-row mt-4" onSubmit={make}>
          <Field label={t("What it's for")}>
            <TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Claude Code on the laptop")} autoFocus />
          </Field>
          <Button type="submit" variant="primary" disabled={busy || !name.trim()}>{t("Make")}</Button>
          <Button type="button" onClick={() => setNaming(false)}>{t("Cancel")}</Button>
        </form>
      ) : (
        <div className="btn-row mt-4">
          <Button variant="primary" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => setNaming(true)}>{t("Make a token")}</Button>
        </div>
      )}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {made ? (
        <section className="card token-fresh" aria-label={made.name} data-token-fresh="">
          <div className="btn-row">
            <span className="strong grow">{made.name}</span>
            <span className="meta">{t("Shown once")}</span>
          </div>
          <div className="token-copy mt-2">
            <p className="token-code" data-token="">{made.token}</p>
            <Copy value={made.token} label={t("Copy token")} />
          </div>
          <p className="meta mt-4">{t("For Claude Code")}</p>
          <div className="token-copy mt-2">
            <p className="token-code">{command}</p>
            <Copy value={command} label={t("Copy command")} />
          </div>
          <p className="meta mt-2">{t("Other AIs: the address and the token.")}</p>
        </section>
      ) : null}
      {read.data?.tokens.length ? (
        <div className="card rows mt-4">
          {read.data.tokens.map((token) => (
            <div key={token.id} className="token-row" data-ai-token={token.id}>
              <div className="grow">
                <div className="row-title">{token.name}</div>
                <div className="row-sub">
                  {t("Made {when}", { when: formatStamp(token.made_at) })} · {token.used_at ? t("used {when}", { when: formatStamp(token.used_at) }) : t("not used yet")} · <code>…{token.last_four}</code>
                </div>
              </div>
              <Button onClick={() => void revoke(token.id)}>{t("Revoke")}</Button>
            </div>
          ))}
        </div>
      ) : null}
    </Section>
  );
}
