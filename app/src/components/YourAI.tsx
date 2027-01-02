// Connecting one's own AI to Sepia over MCP, from Settings' Me and from Build's External tools. An AI given the address
// signs its person in by itself; one that can't takes a token, shown once as it's made. Either acts as the person,
// through the guard, with every call on the audit log as theirs, and can be revoked.

import { useState, type ReactNode } from "react";
import { IconRobot } from "@tabler/icons-react";
import { aiTokens, type AiToken } from "../api";
import { useLoad } from "../load";
import { formatStamp } from "../format";
import { t } from "../i18n";
import { Button, useToast } from "../ui";
import { CopyButton } from "./Copy";
import { useSaving, type Setting } from "./SettingForm";
import { SideSheet } from "./SideSheet";

type Tokens = { tokens: AiToken[]; address?: string | null; path: string };
type Made = { name: string; token: string };

const addressOf = (read: Tokens) => read.address ?? `${window.location.origin}${read.path}`;

/** Something to paste into an AI, and the button that copies it. */
function Copied({ title, text, label, ...data }: { title: string; text: string; label: string } & { [key: `data-${string}`]: string }) {
  return (
    <section>
      <p className="meta">{title}</p>
      <div className="token-copy mt-2">
        <p className="token-code" {...data}>{text}</p>
        <CopyButton value={text} label={label} />
      </div>
    </section>
  );
}

/** A token shown this once, and what it goes into, on a sheet beside the page. */
function Fresh({ name, token, address, onClose }: Made & { address: string; onClose: () => void }) {
  const config = JSON.stringify({ mcpServers: { sepia: { url: address, headers: { Authorization: `Bearer ${token}` } } } }, null, 2);
  return (
    <SideSheet title={name} sub={t("Shown once")} onClose={onClose} data-token-fresh="">
      <Copied title={t("Token")} text={token} label={t("Copy token")} data-token="" />
      <Copied title={t("For Claude Code")} text={`claude mcp add --transport http sepia ${address} --header "Authorization: Bearer ${token}"`} label={t("Copy command")} />
      <Copied title={t("For Claude Desktop or Cursor")} text={config} label={t("Copy settings")} />
      <Copied title={t("Other AIs: the address and the token.")} text={address} label={t("Copy address")} />
    </SideSheet>
  );
}

/** Connecting an AI from Build: a line that has it set Sepia up with the person, or just the address. It signs them in
 * by itself. */
export function ConnectAI({ read, onClose }: { read?: Tokens; onClose: () => void }) {
  const address = read ? addressOf(read) : "";
  return (
    <SideSheet
      title={t("AI clients")}
      sub={t("It sees and does what the person it belongs to may")}
      mark={<span className="glyph"><IconRobot size={16} aria-hidden="true" /></span>}
      onClose={onClose}
    >
      {read ? (
        <>
          <Copied title={t("Paste this into your AI, and it sets Sepia up with you")} text={`Set up Sepia with me: ${address.slice(0, -read.path.length)}/setup.md`} label={t("Copy line")} data-setup-line="" />
          <Copied title={t("For Claude Code")} text={`claude mcp add --transport http sepia ${address}`} label={t("Copy command")} />
          <Copied title={t("For Claude, ChatGPT or Cursor")} text={address} label={t("Copy address")} />
        </>
      ) : null}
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
        said: <>{token.signed_in ? t("Signed in") : <code>…{token.last_four}</code>} · {token.used_at ? t("Used {when}", { when: formatStamp(token.used_at) }) : t("Not used yet")}</>,
        end: <Button variant="ghost" size="s" onClick={() => void revoke(token.id)}>{t("Revoke")}</Button>,
      })),
      { id: "token", part, name: t("New token"), typed: [{ value: "", placeholder: t("Claude Code on the laptop"), save: make, submit: t("Create") }] },
    ],
    sheet: made ? <Fresh {...made} address={address} onClose={() => setMade(undefined)} /> : undefined,
  };
}
