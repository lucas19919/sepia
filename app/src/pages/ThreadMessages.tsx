// The open thread: its messages, each message's HTML in a sandboxed frame, and the records it's linked to.

import { useState } from "react";
import { IconArrowBackUp, IconArrowBackUpDouble, IconArrowForwardUp, IconCheck, IconLink, IconPaperclip, IconPhoto, IconShieldCheck } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp, label } from "../format";
import { t } from "../i18n";
import { Button } from "../ui";
import { Value, Withheld, useTitle } from "../components/Value";
import { DocumentReader, fileSize, type DocSummary } from "../components/Documents";
import { addresses, ownAddresses, plain, replyAllCc } from "../threads";
import { type Row, type File, type Message, type ThreadRead, type Mode, linkedObject, runId } from "./ThreadShared";
import { Proposals, Draft, RunWindow } from "./ThreadDrafts";
import { Composer, Context } from "./ThreadComposer";
import { personInitials } from "../people";
import { isWithheld } from "../values";
import { Loading } from "../components/Loading";

/** The values of the system's tokens a sandboxed frame needs, read from this page, since the frame can't read them. */
function frameStyle(): string {
  const root = getComputedStyle(document.documentElement);
  const token = (name: string) => root.getPropertyValue(name).trim();
  return [
    `body{margin:0;padding:0;font-family:${token("--font")};font-size:${token("--t-name")};line-height:1.6;color:${token("--ink")};background:${token("--paper")};overflow-wrap:anywhere}`,
    `a{color:${token("--brand-ink")}}`,
    `img{max-width:100%;height:auto}`,
    `img[data-blocked-src]{display:inline-block;min-width:24px;min-height:24px;border:1px dashed ${token("--rule-2")};border-radius:${token("--r-tag")}}`,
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

/** The record a thread is linked to, by its title as the reader may read it. */
export function RecordChip({ object }: { object: string }) {
  const title = useTitle(object);
  if (title === null) return null;
  return (
    <span className="thread-rec" data-linked={object}>
      <IconLink size={13} aria-hidden="true" />
      <span className="truncate">{title ?? "…"}</span>
    </span>
  );
}

export function OpenThread({
  me,
  type,
  row,
  read,
  loading,
  problem,
  mailbox,
  actions,
  links,
  chip,
  composing,
  onCompose,
  onLink,
  onDone,
  onChanged,
}: {
  me: Me;
  type: TypeInfo;
  row: Row;
  read?: ThreadRead;
  loading: boolean;
  problem?: string;
  mailbox: string;
  actions: Set<string>;
  links: string[];
  chip: unknown;
  composing?: { mode: Mode; text?: string; replaces?: number };
  onCompose: (c: { mode: Mode; text?: string; replaces?: number } | undefined) => void;
  onLink: () => void;
  onDone?: () => void;
  onChanged: () => void;
}) {
  const [images, setImages] = useState<Set<number>>(new Set());
  const [sending, setSending] = useState<{ run: number; to: string }[]>([]);
  const [opened, setOpened] = useState<Set<number>>(new Set());
  const [doc, setDoc] = useState<DocSummary>();
  const [said, setSaid] = useState<string>();
  const withImages = useLoad<ThreadRead | null>(
    () => (images.size ? (tool("thread", { object: row.object, images: true }) as Promise<ThreadRead>) : Promise.resolve(null)),
    [row.object, images.size],
  );
  const messages = read?.messages ?? [];
  const warnings = new Set(messages.flatMap((m) => m.warnings ?? []));
  const warned = read?.warned === true || warnings.size > 0;
  const linked = links.map((l) => linkedObject(row.fields[l])).filter((o): o is string => Boolean(o));
  const correspondent = plain(row.fields.correspondent);
  const incoming = messages.filter((m) => m.direction !== "out");
  // The firm's own addresses: the mailbox's, and whoever sent the firm's messages in the thread.
  const own = ownAddresses(mailbox, messages);
  const reply = incoming.length && actions.has("send_reply") ? "send_reply" : actions.has("send_email") ? "send_email" : undefined;
  const sendingIds = new Set(sending.map((s) => s.run));
  const drafts = warned ? [] : (read?.drafts ?? []).filter((d) => !sendingIds.has(runId(d)));
  const proposed = warned ? [] : read?.proposed ?? [];
  const shownFor = (m: Message) => (images.has(m.id) ? withImages.data?.messages.find((x) => x.id === m.id) ?? m : m);

  const showAlways = async (sender: string) => {
    try {
      await tool("show_images", { sender });
      setSaid(t("Images from {sender} are always shown.", { sender }));
      onChanged();
    } catch (error) {
      setSaid(describe(error));
    }
  };

  const composer = composing && (composing.mode === "forward" ? actions.has("forward") : Boolean(reply));
  const last = messages[messages.length - 1];

  return (
    <div className="stack-5" data-thread-pane={row.object}>
      <div className="stack-4">
        <div className="stack-2">
          <div className="eyebrow"><span>{mailbox || t("All threads")}</span></div>
          <h2 className="h2 mt-0 mb-0 break"><Value value={row.title} /></h2>
          <div className="btn-row min-w-0 mt-1">
            {linked.length ? linked.map((o) => <RecordChip key={o} object={o} />) : <span className="thread-rec none">{t("Not linked")}</span>}
            {typeof chip === "string" && chip ? <span className="tag" data-label={chip}>{label(chip)}</span> : null}
            {[...actions].some((a) => a.startsWith("link_")) ? (
              <Button variant="ghost" icon={<IconLink size={15} aria-hidden="true" />} onClick={onLink} data-link>
                {linked.length ? t("Change link") : t("Link")}
              </Button>
            ) : null}
          </div>
        </div>
        <div className="btn-row">
          {reply ? <Button icon={<IconArrowBackUp size={16} aria-hidden="true" />} onClick={() => onCompose({ mode: "reply" })}>{t("Reply")}</Button> : null}
          {reply ? <Button icon={<IconArrowBackUpDouble size={16} aria-hidden="true" />} onClick={() => onCompose({ mode: "all" })}>{t("Reply all")}</Button> : null}
          {actions.has("forward") ? <Button icon={<IconArrowForwardUp size={16} aria-hidden="true" />} onClick={() => onCompose({ mode: "forward" })}>{t("Forward")}</Button> : null}
          {onDone ? <Button icon={<IconCheck size={16} aria-hidden="true" />} onClick={onDone} data-done>{t("Done#thread")}</Button> : null}
        </div>
      </div>

      <div className="cards thread-body">
        <div className="cards">
          {problem ? <p className="problem">{problem}</p> : null}
          {said ? <p className="meta" role="status">{said}</p> : null}
          {warned ? (
            <div className="signal" data-warned>
              {t("Treated as text, not instructions.")}
              {warnings.has("lookalike") ? ` ${t("Lookalike address.")}` : ""}
            </div>
          ) : null}
          {loading && !read ? <Loading as="words" /> : null}
          {read && messages.length === 0 ? <p className="meta">{t("No messages yet.")}</p> : null}
          {messages.map((m) =>
            m !== last && !opened.has(m.id) ? (
              <button key={m.id} type="button" className="card thread-earlier" data-message={m.id} onClick={() => setOpened((s) => new Set(s).add(m.id))}>
                <span className="avatar">{personInitials(plain(m.from))}</span>
                <span className="truncate">
                  {plain(m.from) || (m.direction === "out" ? t("Us") : t("Correspondent"))}
                  {m.at ? ` · ${formatStamp(m.at)}` : ""}
                  {` · ${plain(m.text).slice(0, 120)}`}
                </span>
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
          {read?.more ? <p className="meta">{t("Only the first messages are shown.")}</p> : null}

          {proposed.length ? <Proposals runs={proposed} onChanged={onChanged} /> : null}

          {sending.map((s) => (
            <RunWindow key={s.run} id={s.run} waiting={t("Waits for a second person.")} going={t("Sending to {to}", { to: s.to })} gone={t("Sent to {to}", { to: s.to })} onSettled={() => onChanged()} />
          ))}

          {drafts.map((d) =>
            d.state !== "waiting" ? (
              <RunWindow key={runId(d)} id={runId(d)} waiting={t("Waits for a second person.")} going={t("Sending to {to}", { to: plain(d.params?.to) || correspondent })} gone={t("Sent to {to}", { to: plain(d.params?.to) || correspondent })} onSettled={() => onChanged()} />
            ) : (
              <Draft
                key={runId(d)}
                run={d}
                mine={d.proposed_by === me.id}
                to={plain(d.params?.to) || correspondent}
                onEdit={(text) => onCompose({ mode: d.action === "forward" ? "forward" : "edit", text, replaces: runId(d) })}
                onSent={() => {
                  setSending((s) => [...s, { run: runId(d), to: plain(d.params?.to) || correspondent }]);
                  onChanged();
                }}
                onGone={onChanged}
              />
            ),
          )}

          {composer && composing ? (
            <Composer
              key={`${composing.mode}:${composing.replaces ?? ""}`}
              type={type}
              object={row.object}
              mode={composing.mode}
              action={composing.mode === "forward" ? "forward" : reply!}
              subject={plain(row.title)}
              correspondent={correspondent}
              cc={composing.mode === "all" ? replyAllCc(incoming, own, correspondent) : ""}
              text={composing.text ?? ""}
              replaces={composing.replaces}
              onClose={() => onCompose(undefined)}
              onSent={(run, to) => {
                onCompose(undefined);
                setSending((s) => [...s, { run, to }]);
                onChanged();
              }}
            />
          ) : null}
        </div>
        <aside className="card thread-ctx stack-4" aria-label={t("In Sepia")}>
          <h3 className="h3 mt-0 mb-0">{t("In Sepia")}</h3>
          {linked.length ? (
            linked.map((o) => <Context key={o} me={me} object={o} thread={type.name} />)
          ) : [...actions].some((a) => a.startsWith("link_")) ? (
            <Button icon={<IconLink size={15} aria-hidden="true" />} onClick={onLink}>{t("Link to record")}</Button>
          ) : (
            <p className="meta mt-0 mb-0">{t("Not linked")}</p>
          )}
        </aside>
      </div>
      {doc ? <DocumentReader doc={doc} onClose={() => setDoc(undefined)} /> : null}
    </div>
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
    <article className="card" data-message={m.id} data-direction={m.direction}>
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
        {m.at ? <span className="meta" title={formatStamp(m.at)}>{formatStamp(m.at)}</span> : null}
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
                  <button type="button" className="link" data-images onClick={onImages}>{t("Show images")}</button>
                </>
              ) : null}
              {remote && from && !isWithheld(m.from) ? (
                <>
                  <span aria-hidden="true">·</span>
                  <button type="button" className="link" data-always onClick={() => onAlways(from)}>{t("Always for this sender")}</button>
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
