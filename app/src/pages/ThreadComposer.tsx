// Writing in a thread, at the foot of its sheet, and linking the thread to a record.

import { useRef, useState } from "react";
import { IconSend } from "@tabler/icons-react";
import { tool, type TypeInfo } from "../api";
import { describe } from "../load";
import { label } from "../format";
import { t } from "../i18n";
import { Button, Dialog, LinkButton, Problem, Segmented, TextArea, TextInput } from "../ui";
import { ActionForm } from "../components/Actions";
import type { Run } from "../components/Runs";
import { type Mode, runId } from "./ThreadShared";

/** Writing a reply, a reply to all, or a forward: it runs the type's sending action, which then waits out its window. */
export function Composer({ type, object, mode, action, correspondent, cc: startCc, text: startText, replaces, onClose, onSent }: {
  type: TypeInfo;
  object: string;
  mode: Mode;
  action: string;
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
  const [copied, setCopied] = useState(Boolean(startCc));
  const focused = useRef(false);
  // Once, when it opens: whoever is writing isn't taken back to it.
  const first = (at: HTMLElement | null) => {
    if (!at || focused.current) return;
    focused.current = true;
    at.focus({ preventScroll: true });
  };
  const [text, setText] = useState(startText);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [key] = useState(() => crypto.randomUUID());
  const title = mode === "all" ? t("Reply all") : forward ? t("Forward") : mode === "new" ? t("Write") : t("Reply");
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
    <section
      className="thread-compose"
      aria-label={title}
      data-composer={mode}
      // Escape puts away an answer nobody wrote anything in, and never one with words in it.
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.preventDefault();
        if (text === startText) onClose();
      }}
    >
      <div className="thread-to">
        <span>{t("To")}</span>
        {forward ? <TextInput ref={first} value={to} onChange={(e) => setTo(e.target.value)} aria-label={t("To")} /> : <span className="grow truncate">{correspondent}</span>}
        {takes.has("cc") && !copied ? <LinkButton onClick={() => setCopied(true)}>{t("Copy to")}</LinkButton> : null}
      </div>
      {copied ? (
        <div className="thread-to">
          <span>{t("CC")}</span>
          <TextInput value={cc} onChange={(e) => setCc(e.target.value)} aria-label={t("CC")} />
          {takes.has("bcc") ? <><span>{t("BCC")}</span><TextInput value={bcc} onChange={(e) => setBcc(e.target.value)} aria-label={t("BCC")} /></> : null}
        </div>
      ) : null}
      <TextArea ref={forward ? undefined : first} rows={6} value={text} onChange={(e) => setText(e.target.value)} aria-label={t("Message")} />
      <div className="btn-row">
        <span className="meta grow">{t("You can stop it for 2 minutes.")}</span>
        <Button variant="ghost" disabled={busy} onClick={onClose}>{t("Discard")}</Button>
        <Button variant="primary" icon={<IconSend size={16} aria-hidden="true" />} disabled={busy} onClick={() => void send()} data-send>
          {t("Send")}
        </Button>
      </div>
      <Problem>{problem}</Problem>
    </section>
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
