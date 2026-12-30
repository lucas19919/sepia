// A person's own accounts on the channels the firm set up: whether they're linked to each chat, a code to link
// themselves, their email address, and whether their queue comes once a day. Only the channels the firm set up show.
// Each person sets only their own; how a channel is set up is for whoever may manage, in Channels.

import { useState } from "react";
import { IconMail } from "@tabler/icons-react";
import { useLoad } from "../load";
import { Button, useToast } from "../ui";
import { t } from "../i18n";
import { CHATS, CHAT_IDS, ceilingWords, chatApi, type Chat, type ChatRead } from "./ChatChannel";
import { mail, type MailRead } from "./MailSettings";
import { useSaving, type Setting } from "./SettingTable";

type Reads = { chats: [Chat, ChatRead][]; mail?: MailRead };
type Code = { code: string; minutes: number; send: string };

/** Every channel's read, each on its own, so one that fails doesn't hide the others. */
async function readAccounts(): Promise<Reads> {
  const chats = await Promise.all(CHAT_IDS.map(async (c) => [c, await chatApi(c).catch(() => undefined)] as const));
  return {
    chats: chats.filter((c): c is [Chat, ChatRead] => Boolean(c[1]?.configured)),
    mail: await mail().catch(() => undefined),
  };
}

/** How to send a link code, with the code itself set in where the sentence puts it. */
function CodeLine({ code, sendIn }: { code: Code; sendIn: string }) {
  const [before, after] = t("Send {code} to Sepia {where} within {minutes} minutes.", { where: sendIn, minutes: code.minutes }).split("{code}");
  return <>{before}<code>{code.send}</code>{after}</>;
}

/** The channels the firm set up, and the person's own link on each. */
export function useAccounts(): Setting[] {
  const read = useLoad<Reads>(readAccounts, []);
  const [codes, setCodes] = useState<Partial<Record<Chat, Code>>>({});
  const saving = useSaving();
  const toast = useToast();
  const part = t("Linked accounts");
  const change = async (call: () => Promise<unknown>, said?: string) => {
    const why = await saving(call, said);
    if (why) toast({ text: why });
    read.reload();
  };
  /** Whether what waits comes once a day, on or off. */
  const daily = (id: string, name: string, on: boolean, set: (on: boolean) => void): Setting =>
    ({ id: `${id}:digest`, part, name: t("{channel}, once a day", { channel: name }), picked: { value: on ? "on" : "off", options: [{ value: "on", label: t("On") }, { value: "off", label: t("Off") }], pick: (value) => set(value === "on") } });

  const chats = (read.data?.chats ?? []).flatMap(([chat, r]): Setting[] => {
    const spec = CHATS[chat];
    const mine = r.me;
    const code = codes[chat];
    const row: Setting = { id: `account:${chat}`, part, name: spec.name, icon: spec.icon, note: t("Max clearance: {ceiling}", { ceiling: ceilingWords(r.ceiling) }) };
    if (!mine) {
      const asked = r.asked ? t("{person} asked to link {account}.", { person: r.asked.asked_by, account: r.asked.account }) : t("Not linked");
      const link = () => change(async () => {
        const made = (await chatApi(chat, { do: "code" })) as Code;
        setCodes((all) => ({ ...all, [chat]: made }));
      });
      return [{ ...row, said: code ? <CodeLine code={code} sendIn={t(spec.sendIn)} /> : asked, onOpen: () => void link(), end: <Button size="s" onClick={() => void link()}>{code ? t("New code") : t("Generate code")}</Button> }];
    }
    return [
      {
        ...row,
        said: t("Linked as {name}", { name: String(mine[spec.user.key] ?? "") }),
        end: <Button variant="ghost" size="s" onClick={() => void change(() => chatApi(chat, { do: "unlink" }), t("{chat} unlinked.", { chat: spec.short }))}>{t("Unlink")}</Button>,
      },
      daily(chat, spec.short, mine.digest, (on) => void change(() => chatApi(chat, { do: "digest", on }), on ? t("{chat}: daily queue digest on.", { chat: spec.short }) : t("{chat}: decisions arrive at once.", { chat: spec.short }))),
    ];
  });
  const m = read.data?.mail;
  if (!m?.configured) return chats;
  const mine = m.me;
  return [
    ...chats,
    {
      id: "account:mail",
      part,
      name: t("Email"),
      icon: <IconMail size={16} aria-hidden="true" />,
      typed: [{
        value: mine?.address ?? "",
        placeholder: "you@firm.example",
        inputMode: "email",
        autoComplete: "email",
        save: async (address) => {
          const why = await saving(() => mail(address ? { do: "me", address, digest: mine?.digest ?? true } : { do: "forget" }), address ? t("Address saved.") : t("Address removed."));
          read.reload();
          return why;
        },
      }],
    },
    ...(mine ? [daily("mail", t("Email"), mine.digest, (on) => void change(() => mail({ do: "me", address: mine.address, digest: on }), on ? t("Email: daily queue digest on.") : t("Email: daily queue digest off.")))] : []),
  ];
}
