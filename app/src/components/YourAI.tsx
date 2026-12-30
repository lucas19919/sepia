// Settings' Me: connecting one's own AI to Sepia over MCP. A token acts as the person who made it, through the
// guard, and every call it makes is on the audit log as theirs. It's shown once, as it's made, and can be revoked.

import { useState, type ReactNode } from "react";
import { aiTokens, type AiToken } from "../api";
import { useLoad } from "../load";
import { formatStamp } from "../format";
import { t } from "../i18n";
import { Button, useToast } from "../ui";
import { CopyButton } from "./Copy";
import { useSaving, type Setting } from "./SettingTable";
import { SideSheet } from "./SideSheet";

/** A secret shown this once, and what it goes into, on a sheet beside the page. */
function Fresh({ name, token, address, onClose }: { name: string; token: string; address: string; onClose: () => void }) {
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
      {copied(t("Other AIs: the address and the token."), address, t("Copy address"))}
    </SideSheet>
  );
}

export function useYourAI(): { settings: Setting[]; sheet?: ReactNode } {
  const read = useLoad<{ tokens: AiToken[]; address?: string | null; path: string }>(() => aiTokens.list(), []);
  const [made, setMade] = useState<{ name: string; token: string }>();
  const saving = useSaving();
  const toast = useToast();
  if (!read.data) return { settings: [] };
  const part = t("Your AI");
  const address = read.data.address ?? `${window.location.origin}${read.data.path}`;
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
      { id: "token", part, name: t("New token"), typed: [{ value: "", placeholder: t("Claude Code on the laptop"), save: make }] },
    ],
    sheet: made ? <Fresh {...made} address={address} onClose={() => setMade(undefined)} /> : undefined,
  };
}
