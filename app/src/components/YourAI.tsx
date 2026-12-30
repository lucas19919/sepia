// Connecting one's own AI to Sepia over MCP, from Settings' Me and from Build's External tools. A token acts as the
// person who made it, through the guard, and every call it makes is on the audit log as theirs. It's shown once, as it's
// made, with all an AI needs to use it, and can be revoked.

import { useState, type ReactNode } from "react";
import { IconRobot } from "@tabler/icons-react";
import { aiTokens, type AiToken } from "../api";
import { useLoad, useTry } from "../load";
import { formatStamp } from "../format";
import { t } from "../i18n";
import { Button, Field, Problem, TextInput, useToast } from "../ui";
import { CopyButton } from "./Copy";
import { useSaving, type Setting } from "./SettingForm";
import { SideSheet } from "./SideSheet";

type Tokens = { tokens: AiToken[]; address?: string | null; path: string };
type Made = { name: string; token: string };

const addressOf = (read: Tokens) => read.address ?? `${window.location.origin}${read.path}`;

/** A secret shown this once, and what it goes into, on a sheet beside the page. */
function Fresh({ name, token, address, onClose }: Made & { address: string; onClose: () => void }) {
  const config = JSON.stringify({ mcpServers: { sepia: { url: address, headers: { Authorization: `Bearer ${token}` } } } }, null, 2);
  const command = `claude mcp add --transport http sepia ${address} --header "Authorization: Bearer ${token}"`;
  const copied = (title: string, text: string, label: string, data: Record<string, string> = {}) => (
    <section>
      <p className="meta">{title}</p>
      <div className="token-copy mt-2">
        <p className="token-code" {...data}>{text}</p>
        <CopyButton value={text} label={label} />
      </div>
    </section>
  );
  return (
    <SideSheet title={name} sub={t("Shown once")} onClose={onClose} data-token-fresh="">
      {copied(t("Token"), token, t("Copy token"), { "data-token": "" })}
      {copied(t("For Claude Code"), command, t("Copy command"))}
      {copied(t("For Claude Desktop or Cursor"), config, t("Copy settings"))}
      {copied(t("Other AIs: the address and the token."), address, t("Copy address"))}
    </SideSheet>
  );
}

/** Connecting an AI from Build: say what it is, and its token and everything it needs come back. */
export function ConnectAI({ read, onMade, onClose }: { read?: Tokens; onMade: () => void; onClose: () => void }) {
  const [name, setName] = useState("");
  const [made, setMade] = useState<Made>();
  const { attempt, busy, problem } = useTry();
  if (made && read) return <Fresh {...made} address={addressOf(read)} onClose={onClose} />;
  const make = () => attempt(async () => {
    const fresh = await aiTokens.make(name.trim());
    setMade({ name: fresh.name, token: fresh.token });
    onMade();
  });
  return (
    <SideSheet
      title={t("AI clients")}
      sub={t("Over MCP, acting as the person whose token it has")}
      mark={<span className="glyph"><IconRobot size={16} aria-hidden="true" /></span>}
      onClose={onClose}
      foot={<Button className="wide" variant="primary" disabled={!read || !name.trim() || busy} onClick={() => void make()}>{t("Connect")}</Button>}
    >
      <Field label={t("Name")} hint={t("It reads and does only what you may.")}>
        <TextInput value={name} onChange={(e) => setName(e.target.value)} maxLength={60} autoComplete="off" placeholder={t("Claude Code on the laptop")} />
      </Field>
      <Problem>{problem}</Problem>
    </SideSheet>
  );
}

export function useYourAI(): { settings: Setting[]; sheet?: ReactNode } {
  const read = useLoad<Tokens>(() => aiTokens.list(), []);
  const [made, setMade] = useState<Made>();
  const saving = useSaving();
  const toast = useToast();
  if (!read.data) return { settings: [] };
  const part = t("Your AI");
  const address = addressOf(read.data);
  const make = (name: string) => saving(async () => {
    const fresh = await aiTokens.make(name);
    setMade({ name: fresh.name, token: fresh.token });
    read.reload();
  });
  const revoke = async (id: number) => {
    const why = await saving(() => aiTokens.revoke(id));
    if (why) toast({ text: why });
    read.reload();
  };
  return {
    settings: [
      { id: "ai", part, name: t("Address"), said: <code data-mcp-address="">{address}</code>, end: <CopyButton value={address} label={t("Copy address")} /> },
      ...read.data.tokens.map((token) => ({
        id: `token:${token.id}`,
        part,
        name: token.name,
        said: <><code>…{token.last_four}</code> · {token.used_at ? t("Used {when}", { when: formatStamp(token.used_at) }) : t("Not used yet")}</>,
        end: <Button variant="ghost" size="s" onClick={() => void revoke(token.id)}>{t("Revoke")}</Button>,
      })),
      { id: "token", part, name: t("New token"), typed: [{ value: "", placeholder: t("Claude Code on the laptop"), save: make, submit: t("Create") }] },
    ],
    sheet: made ? <Fresh {...made} address={address} onClose={() => setMade(undefined)} /> : undefined,
  };
}
