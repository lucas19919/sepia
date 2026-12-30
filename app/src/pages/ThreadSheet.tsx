// A thread open beside whatever opened it: its messages, each message's HTML in a sandboxed frame that runs and loads
// nothing, its remote images blocked until asked for, and its trackers always gone.

import { useState } from "react";
import { IconArrowBackUp, IconArrowBackUpDouble, IconArrowForwardUp, IconCheck, IconLink, IconPaperclip, IconPhoto, IconSend, IconShieldCheck } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import type { AppEntry } from "../apps";
import { describe, useLoad, useTry } from "../load";
import { ago, formatStamp, label, lower, typeLabel } from "../format";
import { t } from "../i18n";
import { usePageKeys } from "../keys";
import { closeSheet, openSheet, swapSheet } from "../router";
import { Badge, Button, Field, LinkButton, Problem, TextArea, TextInput, useToast } from "../ui";
import { DockFull } from "../components/Dock";
import { DocumentReader, fileSize, type DocSummary } from "../components/Documents";
import { Bone, Loading } from "../components/Loading";
import type { Run } from "../components/Runs";
import { SideSheet } from "../components/SideSheet";
import { SheetLink, useTitle, Value, Withheld } from "../components/Value";
import { personInitials } from "../people";
import { usePhone } from "../phone";
import { addresses, ownAddresses, plain, replyAllCc } from "../threads";
import { isWithheld } from "../values";
import { Composer, LinkDialog } from "./ThreadComposer";
import { Draft, Proposals, RunWindow } from "./ThreadDrafts";
import { CLOSED, isClosing, linkedObject, listedFrom, oneLinks, runId, setClosing, type File, type Message, type Mode, type ThreadRead } from "./ThreadShared";

/** The values of the system's tokens a sandboxed frame needs, read from this page, since the frame can't read them. */
function frameStyle(): string {
  const root = getComputedStyle(document.documentElement);
  const token = (name: string) => root.getPropertyValue(name).trim();
  return [
    `body{margin:0;padding:0;font-family:${token("--font")};font-size:${token("--t-name")};line-height:1.6;color:${token("--ink")};background:${token("--paper")};overflow-wrap:anywhere}`,
    `a{color:${token("--brand-ink")}}`,
    `img{max-width:100%;height:auto}`,
    `img[data-blocked-src]{display:inline-block;min-width:24px;min-height:24px;border:1px dashed ${token("--rule-2")};border-radius:${token("--r-inset")}}`,
    `blockquote{margin:0 0 0 ${token("--s2")};padding-left:${token("--s3")};border-left:2px solid ${token("--rule")};color:${token("--ink-2")}}`,
  ].join("");
}

/** A message's HTML as a document of its own, which may load no script, frame, font or remote file: only inline
 * styles, and images written into it, or from https once the reader asked for them. */
function frameDocument(html: string, images: boolean): string {
  const policy = `default-src 'none'; style-src 'unsafe-inline'; img-src data:${images ? " https:" : ""}`;
  return `<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="${policy}"><meta charset="utf-8"><base target="_blank"><style>${frameStyle()}</style></head><body>${html}</body></html>`;
}

/** How tall a message's frame is, from how much it says: nothing is read back from the frame. */
function frameHeight(html: string): number {
  const words = html.replace(/<style[\s\S]*?<\/style>/gi, "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim().length;
  const images = (html.match(/<img\b/gi) ?? []).length;
  return Math.min(720, Math.max(140, 48 + Math.ceil(words / 85) * 22 + images * 60));
}

/** A record the thread is linked to, by its title as the reader may read it, which opens in the thread's place. */
function LinkedRecord({ object }: { object: string }) {
  const title = useTitle(object);
  if (title === null) return null;
  return (
    <SheetLink object={object} className="thread-rec" data-linked={object}>
      <IconLink size={14} aria-hidden="true" />
      <span className="truncate">{title ?? "…"}</span>
    </SheetLink>
  );
}

type Composing = { mode: Mode; text?: string; replaces?: number };

/** A thread beside whatever opened it, as any record opens: who it's with and what it's about, what was said, and the
 * answer at its foot. Its keys are R to reply, A to reply to all, F to forward, E when it's done, and J and K for the
 * next and the last one in the list. */
export function ThreadSheet({ me, type, entry, object, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; object: string; onSignedOut?: () => void }) {
  const [images, setImages] = useState<Set<number>>(new Set());
  const [sending, setSending] = useState<{ run: number; to: string }[]>([]);
  const [opened, setOpened] = useState<Set<number>>(new Set());
  const [doc, setDoc] = useState<DocSummary>();
  const [said, setSaid] = useState<string>();
  const [composing, setComposing] = useState<Composing>();
  const [linking, setLinking] = useState(false);
  const { busy, problem, attempt } = useTry();
  const toast = useToast();
  const phone = usePhone();
  const thread = useLoad<ThreadRead>(() => tool("thread", { object }) as Promise<ThreadRead>, [object], onSignedOut, { live: { kinds: ["records", "runs"], types: [type.name] } });
  const read = thread.data;
  const withImages = useLoad<ThreadRead | null>(() => (images.size ? (tool("thread", { object, images: true }) as Promise<ThreadRead>) : Promise.resolve(null)), [object, images.size]);
  const actions = new Set((entry.actions ?? []).map((a) => a.name).filter((n) => type.actions.some((x) => x.name === n)));
  const fields = read?.fields ?? {};
  const messages = read?.messages ?? [];
  const warnings = new Set(messages.flatMap((m) => m.warnings ?? []));
  const warned = read?.warned === true || warnings.size > 0;
  const linked = oneLinks(type).map((l) => linkedObject(fields[l])).filter((o): o is string => Boolean(o));
  const links = [...actions].filter((a) => a.startsWith("link_"));
  const correspondent = plain(fields.correspondent);
  const incoming = messages.filter((m) => m.direction !== "out");
  const others = replyAllCc(incoming, ownAddresses(read?.mailbox ?? "", messages), correspondent);
  const reply = incoming.length && actions.has("send_reply") ? "send_reply" : actions.has("send_email") ? "send_email" : undefined;
  const open = String(fields.state ?? "") !== CLOSED && !isClosing(object);
  const sendingIds = new Set(sending.map((s) => s.run));
  const drafts = warned ? [] : (read?.drafts ?? []).filter((d) => !sendingIds.has(runId(d)));
  const proposed = warned ? [] : read?.proposed ?? [];
  const shownFor = (m: Message) => (images.has(m.id) ? withImages.data?.messages.find((x) => x.id === m.id) ?? m : m);
  // The entry's first choice that isn't whose turn it is says what the thread's about.
  const about = (entry.columns ?? []).find((c) => c.path !== "state" && c.kind === "enum")?.path;
  const chip = about ? fields[about] : undefined;
  // A thread nothing was said in yet opens on its first message.
  const writing: Composing | undefined = composing ?? (read && !messages.length && !sending.length && !drafts.length && reply ? { mode: "new" } : undefined);

  const showAlways = async (sender: string) => {
    try {
      await tool("show_images", { sender });
      setSaid(t("Images from {sender} are always shown.", { sender }));
      thread.reload();
    } catch (error) {
      setSaid(describe(error));
    }
  };
  const step = (by: number) => {
    const next = listedFrom(object, by);
    if (next) swapSheet(next);
  };
  const done = () =>
    attempt(async () => {
      const next = listedFrom(object, 1) ?? listedFrom(object, -1);
      const ran = (await tool("run_action", { object, action: "close", params: {}, reason: t("Done from the thread"), key: crypto.randomUUID() })) as Run;
      const waits = ran.state === "scheduled" || ran.state === "pending";
      setClosing(object, true);
      // Once its countdown is over its own state says it's done.
      window.setTimeout(() => setClosing(object, false), ((ran.seconds_left ?? 0) + 15) * 1000);
      toast({
        text: <>{t("Done#thread")}: <Value value={read?.title} /></>,
        action: waits ? { label: t("Undo"), onClick: () => void tool("stop_run", { id: runId(ran) }).then(() => setClosing(object, false), () => undefined) } : undefined,
      });
      if (next) swapSheet(next);
      else closeSheet();
    });
  const canDone = actions.has("close") && open && messages.length > 0;
  usePageKeys((key) => {
    if (key === "j" || key === "k") step(key === "j" ? 1 : -1);
    else if (key === "e" && canDone && !busy) void done();
    else if (key === "r" && reply) setComposing({ mode: "reply" });
    else if (key === "a" && reply) setComposing({ mode: "all" });
    else if (key === "f" && actions.has("forward")) setComposing({ mode: "forward" });
    else if (key === "l" && links.length) setLinking(true);
    else return false;
    return true;
  });

  const latest = messages[messages.length - 1];
  const sent = (run: number, to: string) => {
    setComposing(undefined);
    setSending((s) => [...s, { run, to }]);
    thread.reload();
  };
  const windowed = (id: number, to: string) => (
    <RunWindow key={id} id={id} waiting={t("Waits for a second person.")} going={t("Sending to {to}", { to })} gone={t("Sent to {to}", { to })} onSettled={thread.reload} />
  );
  const foot = !read ? undefined : writing && (writing.mode === "forward" ? actions.has("forward") : reply) ? (
    <Composer
      key={`${writing.mode}:${writing.replaces ?? ""}`}
      type={type}
      object={object}
      mode={writing.mode}
      action={writing.mode === "forward" ? "forward" : reply!}
      correspondent={correspondent}
      cc={writing.mode === "all" ? others : ""}
      text={writing.text ?? ""}
      replaces={writing.replaces}
      onClose={() => (composing ? setComposing(undefined) : closeSheet())}
      onSent={sent}
    />
  ) : (
    <div className="btn-row grow">
      {reply ? <Button variant="primary" title={t("{name} ({key})", { name: t("Reply"), key: "R" })} icon={<IconArrowBackUp size={16} aria-hidden="true" />} onClick={() => setComposing({ mode: "reply" })}>{t("Reply")}</Button> : null}
      {reply && others ? <Button title={t("{name} ({key})", { name: t("Reply all"), key: "A" })} label={phone ? t("Reply all") : undefined} icon={<IconArrowBackUpDouble size={16} aria-hidden="true" />} onClick={() => setComposing({ mode: "all" })}>{phone ? null : t("Reply all")}</Button> : null}
      {actions.has("forward") && messages.length ? <Button title={t("{name} ({key})", { name: t("Forward"), key: "F" })} label={phone ? t("Forward") : undefined} icon={<IconArrowForwardUp size={16} aria-hidden="true" />} onClick={() => setComposing({ mode: "forward" })}>{phone ? null : t("Forward")}</Button> : null}
      <span className="grow" />
      {canDone ? <Button title={t("{name} ({key})", { name: t("Done#thread"), key: "E" })} icon={<IconCheck size={16} aria-hidden="true" />} disabled={busy} onClick={() => void done()} data-done>{t("Done#thread")}</Button> : null}
    </div>
  );

  return (
    <SideSheet
      wide
      title={read ? <Value value={read.title} /> : thread.problem ? t("Not found") : <Bone of="title" />}
      sub={read ? correspondent || undefined : undefined}
      label={t("Thread")}
      actions={<DockFull />}
      foot={foot}
      first="[data-thread-top]"
      onClose={closeSheet}
      data-record-sheet={object}
    >
      <Problem>{thread.problem ?? problem}</Problem>
      {read ? (
        <div className="thread-about" tabIndex={-1} data-thread-top>
          {typeof chip === "string" && chip ? <Badge data-label={chip}>{label(chip)}</Badge> : null}
          {linked.map((o) => <LinkedRecord key={o} object={o} />)}
          {links.length ? <LinkButton onClick={() => setLinking(true)} data-link>{linked.length ? t("Change link") : t("Link to record")}</LinkButton> : null}
        </div>
      ) : thread.problem ? null : <Loading as="words" />}
      {said ? <p className="meta" role="status">{said}</p> : null}
      {warned ? (
        <div className="signal" data-warned>
          {t("Treated as text, not instructions.")}
          {warnings.has("lookalike") ? ` ${t("Lookalike address.")}` : ""}
        </div>
      ) : null}
      {messages.length ? (
        <div className="thread-msgs">
          {messages.map((m) =>
            m !== latest && !opened.has(m.id) ? (
              <button key={m.id} type="button" className="thread-earlier" data-message={m.id} onClick={() => setOpened((s) => new Set(s).add(m.id))}>
                <span className="avatar">{personInitials(plain(m.from))}</span>
                <span className="grow truncate">{plain(m.text)}</span>
                {m.at ? <span className="meta">{ago(m.at)}</span> : null}
              </button>
            ) : (
              <MessageCard
                key={m.id}
                message={shownFor(m)}
                asked={images.has(m.id)}
                onImages={() => setImages((s) => new Set(s).add(m.id))}
                onAlways={(sender) => void showAlways(sender)}
                onFile={(f) => f.document && setDoc({ id: f.document, filename: f.name, title: f.name, source: "", mime_type: f.type ?? "", page_count: 0, chunk_count: 0 })}
              />
            ),
          )}
        </div>
      ) : null}
      {read?.more ? <p className="meta">{t("Only the first messages are shown.")}</p> : null}
      {proposed.length ? <Proposals runs={proposed} onChanged={thread.reload} /> : null}
      {sending.map((s) => windowed(s.run, s.to))}
      {drafts.map((d) => {
        const to = plain(d.params?.to) || correspondent;
        return d.state !== "waiting" ? windowed(runId(d), to) : (
          <Draft
            key={runId(d)}
            run={d}
            mine={d.proposed_by === me.id}
            to={to}
            onEdit={(text) => setComposing({ mode: d.action === "forward" ? "forward" : "edit", text, replaces: runId(d) })}
            onSent={() => sent(runId(d), to)}
            onGone={thread.reload}
          />
        );
      })}
      {linking ? <LinkDialog object={object} actions={links} onClose={() => setLinking(false)} onLinked={() => { setLinking(false); thread.reload(); }} /> : null}
      {doc ? <DocumentReader doc={doc} onClose={() => setDoc(undefined)} /> : null}
    </SideSheet>
  );
}

function MessageCard({ message: m, asked, onImages, onAlways, onFile }: {
  message: Message;
  asked: boolean;
  onImages: () => void;
  onAlways: (sender: string) => void;
  onFile: (f: File) => void;
}) {
  const from = plain(m.from);
  // A message's `to` is its To and its CC together, so CC is taken out of it.
  const cc = addresses(m.cc);
  const to = addresses(m.to).filter((a) => !cc.some((c) => c.toLowerCase() === a.toLowerCase()));
  const html = typeof m.html === "string" || (m.html && typeof m.html === "object" && "untrusted_text" in m.html) ? plain(m.html) : "";
  const shown = m.images_shown === true;
  const trackers = m.trackers ?? 0;
  const remote = m.remote_images ?? 0;
  return (
    <article className="thread-msg" data-message={m.id} data-direction={m.direction}>
      <div className="thread-msg-head">
        <span className="avatar">{personInitials(from)}</span>
        <div className="min-w-0">
          <div className="truncate">
            <b>{from || (m.direction === "out" ? t("Us") : t("Correspondent"))}</b>
          </div>
          <div className="meta break">
            {isWithheld(m.to) ? <Withheld /> : to.length ? t("To {list}", { list: to.join(", ") }) : null}
            {cc.length ? ` · ${t("CC {list}", { list: cc.join(", ") })}` : null}
          </div>
        </div>
        {m.at ? <time className="meta" dateTime={m.at} title={formatStamp(m.at)}>{ago(m.at)}</time> : null}
      </div>
      {trackers || remote ? (
        <div className="thread-trackers" data-trackers={trackers}>
          {shown ? (
            <>
              <IconPhoto size={14} aria-hidden="true" />
              <span>{t("Images shown · trackers blocked")}</span>
            </>
          ) : (
            <>
              <IconShieldCheck size={14} aria-hidden="true" />
              {trackers ? <span>{trackers === 1 ? t("1 tracker blocked") : t("{n} trackers blocked", { n: trackers })}</span> : <span>{t("Images blocked")}</span>}
              {remote && !asked ? (
                <>
                  <span aria-hidden="true">·</span>
                  <LinkButton data-images onClick={onImages}>{t("Show images")}</LinkButton>
                </>
              ) : null}
              {remote && from && !isWithheld(m.from) ? (
                <>
                  <span aria-hidden="true">·</span>
                  <LinkButton data-always onClick={() => onAlways(from)}>{t("Always for this sender")}</LinkButton>
                </>
              ) : null}
            </>
          )}
        </div>
      ) : null}
      {html ? (
        <iframe
          className="thread-frame"
          title={t("Message from {sender}", { sender: from || t("Correspondent") })}
          sandbox=""
          referrerPolicy="no-referrer"
          srcDoc={frameDocument(html, shown)}
          style={{ height: frameHeight(html) }}
        />
      ) : (
        <div className="thread-text">{isWithheld(m.text) ? <Withheld /> : plain(m.text)}</div>
      )}
      {m.files?.length ? (
        <div className="thread-files">
          {m.files.map((f, i) => (
            <button key={`${f.name}-${i}`} type="button" className="thread-file" data-file={f.name} data-indexed={f.document ? "" : undefined} disabled={!f.document} onClick={() => onFile(f)}>
              <IconPaperclip size={14} aria-hidden="true" />
              <span className="truncate">{f.name}</span>
              <span className="meta">
                {typeof f.size === "number" ? fileSize(f.size) : ""}
                {f.document ? "" : `${typeof f.size === "number" ? " · " : ""}${t("Not indexed")}`}
              </span>
            </button>
          ))}
        </div>
      ) : m.attachments ? (
        <div className="thread-files meta">
          <IconPaperclip size={14} aria-hidden="true" />
          {m.attachments}
        </div>
      ) : null}
    </article>
  );
}

/** The type's action that starts a thread, if all it asks for is who it goes to and the subject, and the first message
 * can then be sent: a new thread is then written as one letter. */
export function startsThread(type: TypeInfo, entry: AppEntry): string | undefined {
  const name = (entry.actions ?? []).find((a) => a.makes_a_record)?.name;
  const takes = type.actions.find((a) => a.name === name)?.params.map((p) => p.name).sort().join();
  return takes === "correspondent,subject" && type.actions.some((a) => a.name === "send_email") ? name : undefined;
}

/** A new thread: who it goes to, its subject and its first message, which then waits out its window like any other. */
export function NewThread({ type, action, onClose, onMade }: { type: TypeInfo; action: string; onClose: () => void; onMade: () => void }) {
  const [to, setTo] = useState("");
  const [subject, setSubject] = useState("");
  const [text, setText] = useState("");
  const { busy, problem, setProblem, attempt } = useTry();
  const [made, setMade] = useState<string>();
  const [keys] = useState(() => [crypto.randomUUID(), crypto.randomUUID()]);
  const send = () =>
    attempt(async () => {
      if (!to.trim()) return setProblem(t("Fill in who it goes to."));
      if (!subject.trim()) return setProblem(t("Fill in the subject."));
      if (!text.trim()) return setProblem(t("Write the message first."));
      const reason = t("Written in the thread");
      let object = made;
      if (!object) {
        const ran = (await tool("run_action", { type: type.name, action, params: { correspondent: to.trim(), subject: subject.trim() }, reason, key: keys[0] })) as { changed?: { object?: string; created?: boolean }[] };
        object = ran.changed?.find((c) => c.created && c.object?.startsWith(`${type.name}/`))?.object;
        onMade();
        if (!object) return onClose();
        setMade(object);
      }
      await tool("run_action", { object, action: "send_email", params: { text }, reason, key: keys[1] });
      onClose();
      openSheet(object);
    });
  return (
    <SideSheet
      wide
      title={t("New {type}", { type: lower(typeLabel(type.name)) })}
      onClose={onClose}
      data-sheet="new-thread"
      foot={
        <div className="btn-row grow">
          <Button variant="primary" icon={<IconSend size={16} aria-hidden="true" />} disabled={busy} onClick={() => void send()} data-send>{t("Send")}</Button>
          <span className="meta grow">{t("You can stop it for 2 minutes.")}</span>
        </div>
      }
    >
      <Field label={t("To")}><TextInput type="email" value={to} disabled={Boolean(made)} onChange={(e) => setTo(e.target.value)} /></Field>
      <Field label={t("Subject")}><TextInput value={subject} disabled={Boolean(made)} onChange={(e) => setSubject(e.target.value)} /></Field>
      <Field label={t("Message")}><TextArea rows={14} value={text} onChange={(e) => setText(e.target.value)} /></Field>
      <Problem>{problem}</Problem>
    </SideSheet>
  );
}
