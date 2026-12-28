// Writing in a thread: the composer, what the thread's records link to beside it, and linking the thread to a record.

import { useState } from "react";
import { IconSend, IconX } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { describe, useLoad } from "../load";
import { openSheet } from "../router";
import { label, typeLabel, typeOf } from "../format";
import { t } from "../i18n";
import { Button, Dialog, Segmented, TextArea, TextInput } from "../ui";
import { ActionForm } from "../components/Actions";
import { Value } from "../components/Value";
import type { Run } from "../components/Runs";
import { type Mode, runId } from "./ThreadShared";

/** Writing a reply, a reply to all, or a forward: it runs the type's sending action, which then waits out its window. */
export function Composer({ type, object, mode, action, subject, correspondent, cc: startCc, text: startText, replaces, onClose, onSent }: {
  type: TypeInfo;
  object: string;
  mode: Mode;
  action: string;
  subject: string;
  correspondent: string;
  cc: string;
  text: string;
  replaces?: number;
  onClose: () => void;
  onSent: (run: number, to: string) => void;
}) {
  const takes = new Set(type.actions.find((a) => a.name === action)?.params.map((p) => p.name) ?? []);
  const forward = mode === "forward";
  const [to, setTo] = useState(forward ? "" : correspondent);
  const [cc, setCc] = useState(startCc);
  const [bcc, setBcc] = useState("");
  const [withBcc, setWithBcc] = useState(false);
  const [text, setText] = useState(startText);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [key] = useState(() => crypto.randomUUID());
  const title = mode === "all" ? t("Reply all") : forward ? t("Forward") : t("Reply");
  const shownSubject = `${forward ? "Fwd: " : "Re: "}${subject.replace(/^(re|fwd?|aw|wg):\s*/i, "")}`;
  const send = async () => {
    if (forward && !to.trim()) return setProblem(t("Fill in who it goes to."));
    if (!text.trim()) return setProblem(t("Write the message first."));
    setBusy(true);
    setProblem(undefined);
    const params: Record<string, unknown> = { text };
    if (forward) params.to = to.trim();
    if (takes.has("cc") && cc.trim()) params.cc = cc.trim();
    if (takes.has("bcc") && bcc.trim()) params.bcc = bcc.trim();
    try {
      const ran = (await tool("run_action", { object, action, params, reason: t("Written in the thread"), key })) as Run;
      // The draft it was written from is no longer what goes.
      if (replaces) await tool("decide", { id: replaces, decision: "decline" }).catch(() => tool("proposal", { id: replaces, withdraw: true }).catch(() => undefined));
      onSent(runId(ran), forward ? to.trim() : correspondent);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="card thread-card stack-3 thread-compose" aria-label={title} data-composer={mode}>
      <div className="thread-card-head">
        <h3 className="h3 mt-0 mb-0">{title}</h3>
        <span className="grow" />
        <Button variant="ghost" icon={<IconX size={16} aria-hidden="true" />} label={t("Close")} onClick={onClose} />
      </div>
      <div className="stack-2">
        <label className="thread-compose-row">
          <span>{t("To")}</span>
          {forward ? <TextInput value={to} onChange={(e) => setTo(e.target.value)} aria-label={t("To")} /> : <span className="thread-fixed">{correspondent}</span>}
          <span />
        </label>
        {takes.has("cc") ? (
          <label className="thread-compose-row">
            <span>{t("CC")}</span>
            <TextInput value={cc} onChange={(e) => setCc(e.target.value)} aria-label={t("CC")} />
            {takes.has("bcc") && !withBcc ? <Button variant="ghost" onClick={() => setWithBcc(true)}>{t("Bcc")}</Button> : <span />}
          </label>
        ) : null}
        {withBcc ? (
          <label className="thread-compose-row">
            <span>{t("BCC")}</span>
            <TextInput value={bcc} onChange={(e) => setBcc(e.target.value)} aria-label={t("BCC")} />
            <span />
          </label>
        ) : null}
        <div className="thread-compose-row">
          <span>{t("Subject")}</span>
          <span className="thread-fixed">{shownSubject}</span>
          <span />
        </div>
        <TextArea rows={7} value={text} onChange={(e) => setText(e.target.value)} aria-label={t("Message")} />
      </div>
      <div className="btn-row mt-1">
        <span className="meta grow">{t("You can stop it for 2 minutes.")}</span>
        <Button variant="ghost" disabled={busy} onClick={onClose}>{t("Discard")}</Button>
        <Button variant="primary" icon={<IconSend size={16} aria-hidden="true" />} disabled={busy} onClick={() => void send()} data-send>
          {t("Send")}
        </Button>
      </div>
      {problem ? <p className="problem">{problem}</p> : null}
    </section>
  );
}

type NbLink = { link: string; to: string; total?: number; records?: { object: string; title: unknown }[]; withheld?: boolean };

/** A record the thread is linked to, and the records linked to it, by link, each opening in the side sheet. Links the
 * reader can't read aren't named or counted. */
export function Context({ me, object, thread }: { me: Me; object: string; thread: string }) {
  const around = useLoad<{ title: unknown; links: NbLink[] }>(() => tool("neighbourhood", { object, per_link: 5 }), [object]);
  const ty = typeOf(object);
  const known = me.catalog.types.some((x) => x.name === ty);
  if (around.problem || !known) return null;
  const groups = (around.data?.links ?? []).filter((l) => !l.withheld && l.to !== thread && (l.records?.length ?? 0) > 0);
  return (
    <div className="stack-1" data-context={object}>
      <p className="caption">{typeLabel(ty)}</p>
      <button type="button" className="thread-ctx-item" onClick={() => openSheet(object)}>
        <span className="truncate">{around.data ? <Value value={around.data.title} /> : "…"}</span>
      </button>
      {groups.map((g) => (
        <div key={g.link} className="stack-1 mt-3" data-link={g.link}>
          <p className="caption">{label(g.link)}</p>
          {g.records!.map((r) => (
            <button key={r.object} type="button" className="thread-ctx-item" onClick={() => openSheet(r.object)}>
              <span className="truncate"><Value value={r.title} /></span>
            </button>
          ))}
          {(g.total ?? 0) > g.records!.length ? <span className="meta">{t("and {n} more", { n: (g.total ?? 0) - g.records!.length })}</span> : null}
        </div>
      ))}
    </div>
  );
}

/** Correcting what a thread is linked to, with the type's own link actions. */
export function LinkDialog({ object, actions, onClose, onLinked }: { object: string; actions: string[]; onClose: () => void; onLinked: () => void }) {
  const [action, setAction] = useState(actions[0]);
  if (!action) return null;
  return (
    <Dialog open onOpenChange={(o) => (o ? null : onClose())} title={t("Link to record")}>
      {actions.length > 1 ? (
        <Segmented aria-label={t("Link to")} value={action} onChange={setAction} options={actions.map((a) => ({ value: a, label: label(a.replace(/^link_/, "")) }))} />
      ) : null}
      <ActionForm key={action} object={object} action={action} onCancel={onClose} onDone={onLinked} />
    </Dialog>
  );
}
