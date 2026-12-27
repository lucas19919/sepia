// Links for people outside, as a record's dossier shows them inside Sepia: Send for signing on a finalized
// record whose app has a signing page, the record's links with their state and Revoke, and once it's signed, the
// Signature card, which is its protocol. And an app's request forms, for whoever may manage Sepia. Everything here is
// read and changed through the engine's tools at the reader's clearance; Sepia never has a link to show again.

import { useState } from "react";
import { IconCopy, IconDownload, IconSend } from "@tabler/icons-react";
import { attachments, tool } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp } from "../format";
import { t } from "../i18n";
import { Button, Dialog, Field, Segmented, TextArea, TextInput, useToast } from "../ui";
import { words as said } from "./Answers";

export type LinkEvent = { event: string; at: string; detail?: Record<string, unknown> };

export type OutsideLink = {
  id: number;
  page: string;
  label: string;
  // Who it went to, what they signed as and why it was revoked are withheld from a reader who can't read the frozen
  // document, and what someone typed is marked as theirs, so each is read through `said`.
  signer_name?: unknown;
  address: unknown;
  state: "sending" | "not_sent" | "waiting" | "confirmed" | "signed" | "revoked" | "expired" | "locked" | "stopped";
  made_by: string;
  made_at: string;
  sent_at?: string | null;
  expires_at: string;
  opened_at?: string | null;
  opens: number;
  wrong_codes: number;
  revoked_at?: string | null;
  revoked_by?: string | null;
  revoked_why?: unknown;
  signed_at?: string | null;
  signed_name?: unknown;
  events: LinkEvent[];
  protocol?: {
    name: unknown;
    address: unknown;
    signed_at: string;
    right_first_time: boolean;
    from_sha256?: string | null;
    run?: number | null;
    document_sha256?: string | null;
    signed_document?: string | null;
    signed_document_sha256?: string | null;
  };
};

export type SigningOffer = {
  app: string;
  page: string;
  label: string;
  days: number[];
  default_days: number;
  can_send: boolean;
  signer_name?: string | null;
  address?: string;
  title?: string;
  why?: string;
  fix?: string;
};

export type RecordOutside = { object: string; links: OutsideLink[]; offers: SigningOffer[] };

/** A record's links for people outside, for the types an installed app lets be sent for signing. */
export function useOutside(object: string, signs: boolean) {
  return useLoad<RecordOutside | null>(() => (signs ? tool("public_links", { object }) : Promise.resolve(null)), [object, signs]);
}

function stateLabel(state: OutsideLink["state"]): string {
  switch (state) {
    case "sending":
      return t("Sending");
    case "not_sent":
      return t("Not sent");
    case "waiting":
      return t("Waiting");
    case "confirmed":
      return t("Code confirmed");
    case "signed":
      return t("Signed#link");
    case "revoked":
      return t("Revoked");
    case "expired":
      return t("Expired");
    case "stopped":
      return t("Stopped");
    case "locked":
      return t("Locked");
  }
}

/** What a link's events were, each as a line. */
function eventLabel(e: LinkEvent): string {
  switch (e.event) {
    case "made":
      return t("Link made");
    case "sent":
      return t("Link sent through the outbox");
    case "opened":
      return t("Opened");
    case "code_sent":
      return t("Code sent");
    case "wrong_code":
      return t("Wrong code");
    case "confirmed":
      return t("Code accepted");
    case "locked":
      return t("Locked after five wrong codes");
    case "signed":
      return t("Signed; the record moved on by its own action");
    case "signed_copy_sent":
      return t("Signed copy emailed");
    case "revoked":
      return t("Revoked");
    case "not_sent":
      return t("The email couldn't be sent");
    default:
      return e.event;
  }
}

/** The button that opens Send for signing, when the reader may send this record for signing. */
export function SendForSigning({ object, outside, onSent }: { object: string; outside: RecordOutside; onSent: () => void }) {
  const [open, setOpen] = useState<SigningOffer | null>(null);
  const offers = outside.offers.filter((o) => o.can_send);
  if (!offers.length) return null;
  return (
    <>
      {offers.map((offer) => (
        <Button key={`${offer.app}/${offer.page}`} variant="primary" icon={<IconSend size={16} aria-hidden="true" />} onClick={() => setOpen(offer)} data-send-signing>
          {t(offer.label)}
        </Button>
      ))}
      {open ? <SendSheet object={object} offer={open} onClose={() => setOpen(null)} onSent={onSent} /> : null}
    </>
  );
}

function SendSheet({ object, offer, onClose, onSent }: { object: string; offer: SigningOffer; onClose: () => void; onSent: () => void }) {
  const [days, setDays] = useState(String(offer.default_days));
  const [message, setMessage] = useState("");
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const toast = useToast();
  const send = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("send_for_signing", { object, page: offer.page, days: Number(days), message });
      toast({ text: t("Sent to {name}.", { name: offer.signer_name ?? offer.address ?? "" }) });
      onSent();
      onClose();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => (o ? null : onClose())}
      title={t(offer.label)}
      dataSheet="send-signing"
      footer={
        <>
          <Button variant="primary" disabled={busy} onClick={() => void send()} data-send>
            {t("Send")}
          </Button>
          <Button variant="ghost" onClick={onClose}>{t("Cancel")}</Button>
        </>
      }
    >
      <Field label={t("Who signs")}>
        <TextInput readOnly value={[offer.signer_name, offer.address].filter(Boolean).join(" · ")} />
      </Field>
      <Field label={t("The link expires after")}>
        <Segmented aria-label={t("The link expires after")} value={days} onChange={setDays} options={offer.days.map((d) => ({ value: String(d), label: t("{n} days", { n: d }) }))} />
      </Field>
      <Field label={t("Message")} hint={t("Optional.")}>
        <TextArea value={message} maxLength={2000} onChange={(e) => setMessage(e.target.value)} />
      </Field>
      {problem ? <p className="problem">{problem}</p> : null}
    </Dialog>
  );
}

/** A line under the record's title while a link is out, and once it's signed. */
export function OutsideSignal({ outside }: { outside: RecordOutside }) {
  const signed = outside.links.find((l) => l.state === "signed");
  if (signed?.signed_at) {
    return (
      <div className="signal info mt-2" data-outside-signal="signed">
        <span className="grow">{t("Signed by {name} on {when}.", { name: said(signed.signed_name) || t("withheld"), when: formatStamp(signed.signed_at) })}</span>
      </div>
    );
  }
  const out = outside.links.find((l) => l.state === "waiting" || l.state === "confirmed" || l.state === "sending");
  if (!out) return null;
  return (
    <div className="signal info mt-2" data-outside-signal="waiting">
      <span className="grow">{t("Waiting for {name} to sign. The link expires on {when}.", { name: said(out.signer_name) || said(out.address) || t("withheld"), when: formatStamp(out.expires_at) })}</span>
    </div>
  );
}

/** The record's links: who each is for, where it stands, and Revoke while it's out. */
export function OutsideLinks({ outside, onChanged }: { outside: RecordOutside; onChanged: () => void }) {
  const [revoking, setRevoking] = useState<OutsideLink | null>(null);
  if (!outside.links.length && !outside.offers.length) return null;
  return (
    <section aria-label={t("Links for people outside")} data-outside-links>
      <div className="section-head">
        <h2 className="h2">{t("Links for people outside")}</h2>
        {outside.links.length ? <span className="count">{outside.links.length}</span> : null}
      </div>
      <div className="card rows">
        {outside.links.length === 0 ? (
          <div className="row">
            <span className="soft small">
              {outside.offers.find((o) => !o.can_send)?.why ?? t("No link has been sent for this record.")}
            </span>
          </div>
        ) : null}
        {outside.links.map((l) => (
          <div key={l.id} className="row" data-link={l.id} data-state={l.state}>
            <div className="grow">
              <div className="row-title">
                {t(l.label)} · {said(l.signer_name) || said(l.address) || t("withheld")} <span className={`badge outside-state ${l.state}`}>{stateLabel(l.state)}</span>
              </div>
              <div className="row-sub">{linkLine(l)}</div>
            </div>
            {["sending", "waiting", "confirmed", "locked", "not_sent", "stopped"].includes(l.state) ? (
              <Button size="s" variant="ghost" onClick={() => setRevoking(l)} data-revoke>
                {t("Revoke")}
              </Button>
            ) : null}
          </div>
        ))}
      </div>
      {revoking ? <RevokeDialog link={revoking} onClose={() => setRevoking(null)} onDone={onChanged} /> : null}
    </section>
  );
}

function linkLine(l: OutsideLink): string {
  const parts = [said(l.address) || t("withheld")];
  if (l.sent_at) parts.push(t("sent {when}", { when: formatStamp(l.sent_at) }));
  if (l.state === "revoked" && l.revoked_at) {
    parts.push(t("revoked {when} by {who}", { when: formatStamp(l.revoked_at), who: l.revoked_by ?? "" }) + (said(l.revoked_why) ? `: ${said(l.revoked_why)}` : ""));
  } else if (l.state === "signed" && l.signed_at) {
    parts.push(t("signed {when}", { when: formatStamp(l.signed_at) }));
  } else if (l.state === "stopped") {
    parts.push(t("{who} may no longer send it", { who: l.made_by }));
  } else {
    parts.push(t("expires {when}", { when: formatStamp(l.expires_at) }));
    parts.push(l.opens === 0 ? t("not opened yet") : l.opens === 1 ? t("opened once") : t("opened {n} times", { n: l.opens }));
    if (l.wrong_codes) parts.push(t("{n} wrong codes", { n: l.wrong_codes }));
  }
  return parts.join(" · ");
}

function RevokeDialog({ link, onClose, onDone }: { link: OutsideLink; onClose: () => void; onDone: () => void }) {
  const [why, setWhy] = useState("");
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const revoke = async () => {
    try {
      await tool("revoke_public_link", { link: link.id, why: why.trim() || undefined });
      toast({ text: t("Link revoked.") });
      onDone();
      onClose();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => (o ? null : onClose())}
      title={t("Revoke this link?")}
      description={t("The link will stop working immediately.")}
      footer={
        <>
          <Button variant="primary" onClick={() => void revoke()} data-confirm-revoke>{t("Revoke")}</Button>
          <Button variant="ghost" onClick={onClose}>{t("Cancel")}</Button>
        </>
      }
    >
      <Field label={t("Why, for the record")}>
        <TextInput value={why} maxLength={500} onChange={(e) => setWhy(e.target.value)} />
      </Field>
      {problem ? <p className="problem">{problem}</p> : null}
    </Dialog>
  );
}

/** Once it's signed: who, when, how they confirmed it, the document's hash as signed, and the link's events. */
export function SignatureCard({ object, outside }: { object: string; outside: RecordOutside }) {
  const signed = outside.links.find((l) => l.state === "signed" && l.protocol);
  if (!signed?.protocol) {
    if (!outside.links.some((l) => ["sending", "waiting", "confirmed"].includes(l.state))) return null;
    return (
      <section className="section" aria-label={t("Signature")} data-signature="not_yet">
        <div className="section-head"><h2 className="h2">{t("Signature")}</h2></div>
        <p className="soft small">{t("Not signed yet.")}</p>
      </section>
    );
  }
  const p = signed.protocol;
  const document = p.signed_document?.replace(/^Document\//, "");
  return (
    <section className="section" aria-label={t("Signature")} data-signature="signed">
      <div className="section-head">
        <h2 className="h2">{t("Signature")}</h2>
      </div>
      <div className="card outside-protocol">
        <dl className="pairs">
          <dt>{t("Signed by")}</dt>
          <dd>{t("{name}, typing their name", { name: said(p.name) || t("withheld") })}</dd>
          <dt>{t("Confirmed by")}</dt>
          <dd>{p.right_first_time ? t("A code sent to {address}, right first time", { address: said(p.address) || t("withheld") }) : t("A code sent to {address}", { address: said(p.address) || t("withheld") })}</dd>
          <dt>{t("When")}</dt>
          <dd>{formatStamp(p.signed_at)}</dd>
          {p.document_sha256 ? (
            <>
              <dt>{t("What was signed")}</dt>
              <dd className="outside-hash">SHA-256 {p.document_sha256}</dd>
            </>
          ) : null}
          {p.signed_document_sha256 ? (
            <>
              <dt>{t("Signed PDF")}</dt>
              <dd className="outside-hash">SHA-256 {p.signed_document_sha256}</dd>
            </>
          ) : null}
          <dt>{t("From")}</dt>
          <dd>{p.from_sha256 ? t("A browser; its network address is kept only as a hash") : t("Not known")}</dd>
        </dl>
        <ol className="timeline mt-4">
          {signed.events.map((e, i) => (
            <li key={i}>
              <span className="dot" />
              <span>{eventLabel(e)}</span>
              <span className="meta">{formatStamp(e.at)}</span>
            </li>
          ))}
        </ol>
        {document ? (
          <div className="btn-row mt-4">
            <a className="btn" href={attachments.href(object, document)} download data-signed-pdf>
              <IconDownload size={16} aria-hidden="true" />
              {t("Signed PDF")}
            </a>
          </div>
        ) : null}
      </div>
    </section>
  );
}

export type RequestForm = {
  app: string;
  name: string;
  label: string;
  summary?: string | null;
  action: string;
  fields: { param: string; label: string }[];
  on: boolean;
  /** Whoever turned it on may no longer run its action, so it's off until someone who may turns it on again. */
  stopped?: boolean;
  requests_this_month: number;
  address?: string;
  turned_on_by?: string;
  turned_on_at?: string;
};

/** An app's request forms, for whoever may manage Sepia: on or off, its link to copy, and how many came this month. */
export function RequestForms({ app }: { app: string }) {
  const read = useLoad<{ forms: RequestForm[] }>(() => tool("public_forms", {}), [app]);
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const forms = (read.data?.forms ?? []).filter((f) => f.app === app);
  if (read.problem || !forms.length) return null;
  const set = async (form: RequestForm, on: boolean) => {
    setProblem(undefined);
    try {
      await tool("set_public_form", { app: form.app, name: form.name, on });
      toast({ text: on ? t("Turned on. Anyone with its link can send a request.") : t("Turned off. The link opens nothing from now on.") });
      read.reload();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const copy = async (form: RequestForm) => {
    const link = `${window.location.origin}${form.address}`;
    try {
      await navigator.clipboard.writeText(link);
      toast({ text: t("Copied: {link}", { link }) });
    } catch {
      toast({ text: link });
    }
  };
  return (
    <section aria-label={t("Request forms")} data-request-forms>
      <div className="section-head">
        <h2 className="h2">{t("Request forms")}</h2>
      </div>
      <div className="card rows">
        {forms.map((f) => (
          <div key={f.name} className="row" data-form={f.name} data-on={f.on ? "" : undefined}>
            <div className="grow">
              <div className="row-title">
                {t(f.label)} <span className={`badge outside-state ${f.on ? "waiting" : "revoked"}`}>{f.on ? t("On") : t("Off")}</span>
              </div>
              <div className="row-sub">
                {t("Fields from {action}: {fields}", { action: f.action, fields: f.fields.map((x) => x.label).join(", ") })} ·{" "}
                {f.stopped
                  ? t("Stopped: {who} may no longer run it", { who: f.turned_on_by ?? "" })
                  : f.requests_this_month === 1
                    ? t("1 request this month")
                    : t("{n} requests this month", { n: f.requests_this_month })}
              </div>
            </div>
            {f.on && f.address ? (
              <Button size="s" icon={<IconCopy size={15} aria-hidden="true" />} onClick={() => void copy(f)} data-copy-form>
                {t("Copy link")}
              </Button>
            ) : null}
            <Button size="s" variant="ghost" onClick={() => void set(f, !f.on)} data-toggle-form>
              {f.on ? t("Turn off") : t("Turn on")}
            </Button>
          </div>
        ))}
      </div>
      {problem ? <p className="problem">{problem}</p> : null}
    </section>
  );
}
