// The chat channels Sepia carries (Slack, Discord and Microsoft Teams): their names, how a person on each is named,
// and reading or changing one's settings. Each is set up in Settings' Channels (`Setups.tsx`); a person's own link and
// digest are in Me (`MyAccounts.tsx`). See docs/slack.md, docs/discord.md and docs/teams.md.

import { useState, type ReactNode } from "react";
import { IconBrandDiscord, IconBrandSlack, IconBrandTeams } from "@tabler/icons-react";
import { Refused, SignedOut } from "../api";
import { levelName } from "../format";
import { describe } from "../load";
import { useToast } from "../ui";
import { k, t } from "../i18n";

export type Chat = "slack" | "discord" | "teams";
export type Ceiling = { level: string; compartments: string[] };
type Link = { person: string; digest: boolean; linked_by: string; linked_at: string; chat_open?: boolean } & Record<string, unknown>;
type SharedChannel = { id: string; name: string; ceiling: Ceiling; team?: string | null; decisions: boolean };

/** What a chat's settings read gives, the same shape for each chat, with its own names for the person's address. */
export type ChatRead = {
  configured: boolean;
  may_manage: boolean;
  me?: ({ digest: boolean } & Record<string, unknown>) | null;
  asked?: { account: string; asked_by: string } | null;
  asks?: { person: string; account: string; asked_by: string }[];
  setup?: (Record<string, unknown> & { service_url?: string; sign_in_problem?: string | null }) | null;
  links?: Link[];
  messages?: Record<string, number>;
  ceiling?: Ceiling | null;
  ceiling_is_set?: boolean;
  levels?: string[];
  compartments?: string[];
  channels?: SharedChannel[];
} & Record<string, unknown>;

/** What differs between the chats, for a person's own link: their names, and how a person on them is named. */
type Spec = {
  name: string;
  short: string;
  icon: ReactNode;
  /** The field naming a person on the chat, in a link. */
  user: { key: string; label: string; placeholder: string };
  /** How a code is sent to Sepia there. */
  sendIn: string;
};

export const CHATS: Record<Chat, Spec> = {
  slack: {
    name: "Slack",
    short: "Slack",
    icon: <IconBrandSlack size={16} aria-hidden="true" />,
    user: { key: "slack_user", label: "Slack member ID", placeholder: "U012AB3CD" },
    sendIn: k("in Slack"),
  },
  discord: {
    name: "Discord",
    short: "Discord",
    icon: <IconBrandDiscord size={16} aria-hidden="true" />,
    user: { key: "discord_user", label: "Discord user ID", placeholder: "80351110224678912" },
    sendIn: k("in Discord"),
  },
  teams: {
    name: "Microsoft Teams",
    short: "Teams",
    icon: <IconBrandTeams size={16} aria-hidden="true" />,
    user: { key: "aad_object_id", label: "Azure AD object ID", placeholder: "00000000-0000-0000-0000-000000000000" },
    sendIn: k("in its Teams chat"),
  },
};

export const CHAT_IDS = Object.keys(CHATS) as Chat[];

/** A ceiling formatted concisely, e.g. "internal" or "internal · procurement". */
export function ceilingWords(c?: Ceiling | null) {
  if (!c) return t("none");
  return c.compartments.length ? `${levelName(c.level)} · ${c.compartments.join(", ")}` : levelName(c.level);
}

/** Reads a chat's settings, or makes one change to them. */
export async function chatApi(chat: Chat, body?: Record<string, unknown>): Promise<any> {
  const response = await fetch(`/api/${chat}`, {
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

/** A change that confirms with a toast, or shows why it failed; the read is loaded again after either. */
export function useChange(send: (body: Record<string, unknown>) => Promise<any>, reload: () => void) {
  const toast = useToast();
  const [problem, setProblem] = useState<string>();
  const change = async (body: Record<string, unknown>, said?: string) => {
    setProblem(undefined);
    try {
      const done = await send(body);
      if (said) toast({ text: said });
      reload();
      return done ?? true;
    } catch (error) {
      setProblem(describe(error));
      return undefined;
    }
  };
  return { change, problem };
}
