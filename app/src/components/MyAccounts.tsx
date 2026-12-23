// A person's own accounts on the channels the firm set up: whether they're linked to each chat, a code to link
// themselves, their email address, and whether their queue comes once a day. Only the channels the firm set up show.
// Each person sets only their own; how a channel is set up is for whoever may manage, in Channels.

import { useState, type FormEvent } from "react";
import { IconMail } from "@tabler/icons-react";
import { useLoad } from "../load";
import { Button, Checkbox, Section, TextInput } from "../ui";
import { t } from "../i18n";
import { CHATS, CHAT_IDS, ceilingWords, chatApi, useChange, type Chat, type ChatRead } from "./ChatChannel";
import { mail, type MailRead } from "./MailSettings";

type Reads = { chats: [Chat, ChatRead][]; mail?: MailRead };

/** Every channel's read, each on its own, so one that fails doesn't hide the others. */
async function readAll(): Promise<Reads> {
  const chats = await Promise.all(CHAT_IDS.map(async (c) => [c, await chatApi(c).catch(() => undefined)] as const));
  return {
    chats: chats.filter((c): c is [Chat, ChatRead] => Boolean(c[1]?.configured)),
    mail: await mail().catch(() => undefined),
  };
}

function ChatAccount({ chat, r, onChanged }: { chat: Chat; r: ChatRead; onChanged: () => void }) {
  const spec = CHATS[chat];
  const [code, setCode] = useState<{ code: string; minutes: number; send: string }>();
  const { change, problem } = useChange((body) => chatApi(chat, body), onChanged);
  const me = r.me;
  const linkedAs = me ? String(me[spec.user.key] ?? "") : "";
  return (
    <div className="row my-account" data-channel={chat}>
      <span className="my-account-icon">{spec.icon}</span>
      <span className="grow">
        <span className="row-title">{spec.name}</span>
        <div className="row-sub">
          {me ? t("Linked as {name}", { name: linkedAs }) : t("Not linked")} · {t("Max clearance: {ceiling}", { ceiling: ceilingWords(r.ceiling) })}
        </div>
        {!me && r.asked ? <div className="t-s mt-1">{t("{person} asked to link {account}.", { person: r.asked.asked_by, account: r.asked.account })}</div> : null}
        {!me && code ? <CodeLine code={code} sendIn={t(spec.sendIn)} /> : null}
        {problem ? <div className="problem t-s mt-1" role="alert">{problem}</div> : null}
      </span>
      <span className="my-account-controls">
        {me ? (
          <>
            <Checkbox
              checked={me.digest}
              onChange={(on) => void change({ do: "digest", on }, on ? t("{chat}: daily queue digest on.", { chat: spec.short }) : t("{chat}: decisions arrive at once.", { chat: spec.short }))}
              label={t("Daily queue digest")}
            />
            <Button variant="ghost" size="s" onClick={() => void change({ do: "unlink" }, t("{chat} unlinked.", { chat: spec.short }))}>{t("Unlink")}</Button>
          </>
        ) : (
          <Button size="s" onClick={async () => setCode((await change({ do: "code" })) as typeof code)}>{code ? t("New code") : t("Generate code")}</Button>
        )}
      </span>
    </div>
  );
}

/** How to send a link code, with the code itself set in where the sentence puts it. */
function CodeLine({ code, sendIn }: { code: { code: string; minutes: number; send: string }; sendIn: string }) {
  const [before, after] = t("Send {code} to Sepia {where} within {minutes} minutes.", { where: sendIn, minutes: code.minutes }).split("{code}");
  return (
    <div className="t-s mt-1">
      {before}<code>{code.send}</code>{after}
    </div>
  );
}

function MailAccount({ r, onChanged }: { r: MailRead; onChanged: () => void }) {
  const [address, setAddress] = useState<string>();
  const { change, problem } = useChange(mail, onChanged);
  const mine = address ?? r.me?.address ?? "";
  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (await change({ do: "me", address: mine.trim(), digest: r.me?.digest ?? true }, t("Address saved."))) setAddress(undefined);
  };
  return (
    <div className="row my-account" data-channel="mail">
      <span className="my-account-icon">
        <IconMail size={16} aria-hidden="true" />
      </span>
      <span className="grow">
        <span className="row-title">{t("Email")}</span>
        <form className="settings-inline-form mt-1" onSubmit={save}>
          <TextInput type="email" value={mine} onChange={(e) => setAddress(e.target.value)} placeholder="you@firm.example" autoComplete="email" aria-label={t("Your email")} />
          <Button type="submit" size="s" disabled={!mine.trim() || mine.trim() === r.me?.address}>{t("Save")}</Button>
        </form>
        {problem ? <div className="problem t-s mt-1" role="alert">{problem}</div> : null}
      </span>
      {r.me ? (
        <span className="my-account-controls">
          <Checkbox
            checked={r.me.digest}
            onChange={(on) => void change({ do: "me", address: r.me?.address, digest: on }, on ? t("Email: daily queue digest on.") : t("Email: daily queue digest off."))}
            label={t("Daily queue digest")}
          />
          <Button variant="ghost" size="s" onClick={() => void change({ do: "forget" }, t("Address removed."))}>{t("Remove")}</Button>
        </span>
      ) : null}
    </div>
  );
}

/** The channels the firm set up, and the person's own link on each. `onChanged` hears of a link made or undone. */
export function MyAccounts({ onChanged }: { onChanged?: () => void }) {
  const read = useLoad<Reads>(readAll, []);
  const r = read.data;
  if (!r) return read.problem ? <Section title={t("My connected accounts")}><p className="problem">{read.problem}</p></Section> : null;
  const changed = () => {
    read.reload();
    onChanged?.();
  };
  const mailSetUp = Boolean(r.mail?.configured);
  return (
    <Section title={t("My connected accounts")} className="my-accounts">
      {r.chats.length === 0 && !mailSetUp ? (
        <div className="card rows"><div className="row soft small">{t("No channels configured.")}</div></div>
      ) : (
        <div className="card rows">
          {r.chats.map(([chat, theirs]) => (
            <ChatAccount key={chat} chat={chat} r={theirs} onChanged={changed} />
          ))}
          {mailSetUp && r.mail ? <MailAccount r={r.mail} onChanged={changed} /> : null}
        </div>
      )}
    </Section>
  );
}
