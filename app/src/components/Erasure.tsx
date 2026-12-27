// Erasing a person under the GDPR, keeping what GoBD retains: a preview of what goes and what stays, another manager's
// approval, and a certificate that lists counts and addresses, never values.

import { useState, type ReactNode } from "react";
import { tool, type Me } from "../api";
import { useLoad, useTry } from "../load";
import { Link } from "../router";
import { formatDate, label, lower, plural, recordPath, typeLabel, typePlural, formatBytes, idOf, typeOf } from "../format";
import { k, t } from "../i18n";
import { Button, Drawer, Field, Select, TextInput, useToast } from "../ui";
import { Value } from "./Value";

/** What else Sepia keeps about somebody: their email, conversations that read their records, what's about their
 * records, and what somebody else wrote that names them. */
type Words = { emails: number; conversations: number; about: number; named: number; runs?: number };

type ErasurePreview = {
  object?: string;
  title?: unknown;
  blank: { type: string; records: number; named: { object: string; title: string | null }[]; fields: string[]; versions: number }[];
  blank_total: { records: number; versions: number };
  delete: { notes: number; attachments: { document: string; filename: string; bytes: number }[]; attachment_bytes: number; filed_copies: number; search_entries: number; words: Words };
  /** Other files that name them, which stay. */
  named_in: { document: string; title: string }[];
  kept: { object: string; type: string; number: string | null; finalized_on: string; until: string }[];
  kept_until: string | null;
  elsewhere: { object: string; type: string; system: string }[];
};

type Certificate = {
  request: number;
  asked_on: string;
  asked_how: string;
  started_by: string;
  approved_by: string;
  blanked: { records: number; versions: number; runs: number };
  deleted: { notes: number; attachments: number; attachment_bytes: number; search_entries: number; words?: Words };
  kept: { object: string; number: string | null; until: string }[];
  kept_until: string | null;
  audit_id: number;
};

type ErasureRequest = {
  id: number;
  object: string;
  title: unknown;
  asked_on: string;
  asked_how: string;
  state: "asked" | "done" | "declined" | "withdrawn";
  started_by: string;
  started_at: string;
  decided_by: string | null;
  decided_at: string | null;
  due_on: string;
  late: boolean;
  you_can_decide?: boolean;
  why_not?: string;
  preview?: ErasurePreview;
  certificate?: Certificate | null;
  kept?: { object: string; number: string | null; until: string }[];
  kept_until?: string | null;
  kept_due?: boolean;
  kept_erased?: { by: string; at: string; audit_id: number };
};

const HOW: Record<string, string> = { email: k("By email"), letter: k("By letter"), in_person: k("In person"), form: k("Through the public form") };

/** How they asked, in words. */
const howWords = (how: string) => t(HOW[how] ?? how);

function today(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** The records of one type the preview names, by title, and how many more. */
function Named({ row }: { row: ErasurePreview["blank"][number] }) {
  const more = row.records - row.named.length;
  return (
    <>
      {row.named.map((n, i) => (
        <span key={n.object}>
          {i ? ", " : ""}
          <Link href={recordPath(n.object)}>{n.title ?? idOf(n.object)}</Link>
        </span>
      ))}
      {more > 0 ? <span className="meta"> {t("and {n} more", { n: more })}</span> : null}
    </>
  );
}

/** Everything erasing touches, grouped as blanked, deleted and kept by law, as the preview and the decision show it. */
function PreviewGroups({ p }: { p: ErasurePreview }) {
  const files = p.delete.attachments;
  const w = p.delete.words;
  const about = w.about + (w.runs ?? 0);
  const words: [string, string][] = [];
  if (w.emails) words.push([t("Email"), plural(w.emails, t("message"), t("messages"))]);
  if (w.conversations) words.push([t("Conversations"), t("{n} with AI", { n: w.conversations })]);
  if (about) words.push([t("Words about them"), t("in {places}", { places: plural(about, t("signal, task or request"), t("signals, tasks and requests")) })]);
  if (w.named) words.push([t("Their name"), t("taken out of {places}", { places: plural(w.named, t("other text"), t("other texts")) })]);
  return (
    <div className="erasure-groups" data-erasure-preview>
      {p.blank.length ? (
        <>
          <p className="erasure-group">{t("Blanked")}</p>
          <table className="table small" data-group="blank">
            <thead>
              <tr>
                <th>{t("Type")}</th>
                <th>{t("Record")}</th>
                <th>{t("Fields")}</th>
                <th className="end num">{t("History")}</th>
              </tr>
            </thead>
            <tbody>
              {p.blank.map((row) => (
                <tr key={row.type} data-type={row.type}>
                  <td className="soft">{row.records > 1 ? typePlural(row.type) : typeLabel(row.type)}</td>
                  <td>
                    <Named row={row} />
                  </td>
                  <td>{row.fields.map((f) => lower(label(f))).join(", ")}</td>
                  <td className="end num meta">{plural(row.versions, t("version"), t("versions"))}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      ) : null}

      <p className="erasure-group">{t("Deleted")}</p>
      <table className="table small" data-group="delete">
        <tbody>
          <tr>
            <td className="soft">{t("Notes")}</td>
            <td colSpan={2}>{plural(p.delete.notes, t("note"), t("notes"))}</td>
          </tr>
          {files.length ? (
            <tr>
              <td className="soft">{t("Attachments")}</td>
              <td>{files.map((f) => f.filename).join(", ")}</td>
              <td className="end num meta">{`${plural(files.length, t("file"), t("files"))}, ${formatBytes(p.delete.attachment_bytes)}`}</td>
            </tr>
          ) : null}
          {words.map(([name, what]) => (
            <tr key={name}>
              <td className="soft">{name}</td>
              <td colSpan={2}>{what}</td>
            </tr>
          ))}
          {p.delete.search_entries ? (
            <tr>
              <td className="soft">{t("Search entries")}</td>
              <td>{t("{n}, for the records above", { n: p.delete.search_entries })}</td>
              <td className="end num meta">{t("indexed again blank")}</td>
            </tr>
          ) : null}
        </tbody>
      </table>
      {p.delete.filed_copies ? <p className="meta mt-2">{t("{n} filed in the connected file store. Delete them there too.", { n: p.delete.filed_copies })}</p> : null}

      {p.named_in.length ? (
        <>
          <p className="erasure-group">{t("Mentioned in")}</p>
          <ul className="erasure-kept-list" data-group="named-in">
            {p.named_in.map((d) => (
              <li key={d.document}>
                <Link href={recordPath(`Document/${d.document}`)}>{d.title}</Link>
              </li>
            ))}
          </ul>
        </>
      ) : null}

      {p.kept.length ? (
        <>
          <p className="erasure-group">{t("Kept by law")}</p>
          <table className="table small" data-group="kept">
            <tbody>
              {p.kept.map((k) => (
                <tr key={k.object} data-kept={k.object}>
                  <td className="soft">{typeLabel(k.type)}</td>
                  <td>
                    <Link href={recordPath(k.object)}>{k.number ?? idOf(k.object)}</Link>
                    <span className="meta"> · {t("finalized {date}", { date: formatDate(k.finalized_on) })}</span>
                  </td>
                  <td className="end num erasure-kept">{t("until {date}", { date: formatDate(k.until) })}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      ) : null}

      {p.elsewhere.length ? (
        <>
          <p className="erasure-group">{t("In other systems")}</p>
          <table className="table small" data-group="elsewhere">
            <tbody>
              {p.elsewhere.map((r) => (
                <tr key={r.object}>
                  <td className="soft">{typeLabel(r.type)}</td>
                  <td>
                    <Link href={recordPath(r.object)}>{idOf(r.object)}</Link>
                  </td>
                  <td className="end num meta source">{r.system}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      ) : null}
    </div>
  );
}

/** The side sheet from a dossier: when and how the person asked, and the preview, before anything is asked. */
export function EraseSheet({ object, title, onClose, onAsked }: { object: string; title: ReactNode; onClose: () => void; onAsked: () => void }) {
  const [askedOn, setAskedOn] = useState(today());
  const [how, setHow] = useState("email");
  const { busy, problem, attempt } = useTry();
  const toast = useToast();
  const preview = useLoad<ErasurePreview>(() => tool("erasure_preview", { object }), [object]);
  const ty = typeOf(object);
  const ask = () =>
    attempt(async () => {
      await tool("start_erasure", { object, asked_on: askedOn, asked_how: how });
      toast({ text: t("In Decisions. Another manager approves it.") });
      onAsked();
      onClose();
    });
  return (
    <Drawer
      className="erasure-sheet"
      role="dialog"
      aria-modal="false"
      label={t("Erase personal data")}
      eyebrow={`${typeLabel(ty)} · ${idOf(object)}`}
      title={fillTitle(title)}
      onClose={onClose}
      data-erase-sheet={object}
    >
      <div className="erasure-form">
        <Field label={t("Asked by the person on")}>
          <TextInput type="date" value={askedOn} max={today()} onChange={(e) => setAskedOn(e.target.value)} data-asked-on />
        </Field>
        <Field label={t("How they asked")}>
          <Select aria-label={t("How they asked")} value={how} onChange={setHow} options={Object.keys(HOW).map((value) => ({ value, label: howWords(value) }))} />
        </Field>
      </div>
      {preview.problem ? <p className="problem">{preview.problem}</p> : preview.data ? <PreviewGroups p={preview.data} /> : <div className="skeleton tall" aria-label={t("Loading")} />}
      {problem ? <p className="problem">{problem}</p> : null}
      <div className="erasure-foot">
        <Button onClick={onClose}>{t("Cancel")}</Button>
        <span className="grow" />
        <Button variant="primary" disabled={busy || !preview.data || !askedOn} onClick={() => void ask()} data-ask-erasure>
          {t("Ask for approval")}
        </Button>
      </div>
    </Drawer>
  );
}

/** "Erase X's personal data", or without a name once there's none. */
function fillTitle(title: ReactNode) {
  if (!title) return t("Erase personal data");
  const [before, after] = t("Erase {name}'s personal data").split("{name}");
  return (
    <>
      {before}
      {title}
      {after}
    </>
  );
}

/** One erasure to decide, as the dossier and Decisions show it: whoever asked sees it but can't approve it. */
export function ErasureDecision({ request, onDecided }: { request: ErasureRequest; onDecided: () => void }) {
  const [note, setNote] = useState("");
  const { busy, problem, attempt } = useTry();
  const toast = useToast();
  const kept = Boolean(request.kept_due);
  const decide = (decision: "approve" | "decline") =>
    attempt(async () => {
      await tool("decide_erasure", { id: request.id, decision, note: note || undefined });
      toast({ text: decision === "decline" ? t("Declined. Nothing was erased.") : kept ? t("Erased what was kept by law.") : t("Erased in one transaction.") });
      onDecided();
    });
  const mine = request.why_not === "asked_it";
  const title = request.title ? <Value value={request.title} /> : <Link href={recordPath(request.object)}>{request.object}</Link>;
  return (
    <section className="card erasure-card" aria-label={t("Decision")} data-erasure-decision={request.id}>
      <div className="erasure-head">
        <span className="tag">{t("Erasure")}</span>
        <h3 className="h3">{kept ? t("Erase what was kept by law") : fillTitle(title)}</h3>
        <span className="grow" />
        <span className="meta">
          {kept
            ? t("Retention ended {date}", { date: formatDate(request.kept_until ?? "") })
            : t("Asked by {name} · {date} · due by {due}", { name: request.started_by, date: formatDate(request.started_at.slice(0, 10)), due: formatDate(request.due_on) })}
        </span>
      </div>
      <p className="small soft erasure-line">
        {kept
          ? t("The law no longer keeps these, so their documents and what they were issued to can go now.")
          : t("They asked {how} on {date}. The law gives a month to answer.", { how: lower(howWords(request.asked_how)), date: formatDate(request.asked_on) })}
      </p>
      {kept ? (
        <ul className="bullets erasure-kept-list">
          {(request.kept ?? []).map((k) => (
            <li key={k.object}>
              <Link href={recordPath(k.object)}>{k.number ?? k.object}</Link> <span className="meta">· {t("until {date}", { date: formatDate(k.until) })}</span>
            </li>
          ))}
        </ul>
      ) : request.preview ? (
        <PreviewGroups p={request.preview} />
      ) : null}
      {problem ? <p className="problem">{problem}</p> : null}
      {!kept && !mine ? (
        <Field label={t("Note")} hint={t("Optional. Whoever asked reads it.")}>
          <TextInput value={note} maxLength={2000} onChange={(e) => setNote(e.target.value)} />
        </Field>
      ) : null}
      <div className="erasure-foot">
        <span className="grow" />
        {mine ? <span className="meta">{t("You asked for this, so another manager approves it.")}</span> : null}
        {kept ? null : (
          <Button disabled={busy || mine} onClick={() => void decide("decline")} data-decline-erasure>
            {t("Decline")}
          </Button>
        )}
        <Button variant="primary" disabled={busy || mine} onClick={() => void decide("approve")} data-approve-erasure>
          {kept ? t("Erase now") : t("Approve and erase")}
        </Button>
      </div>
    </section>
  );
}

/** The certificate the audit log holds, for the person who asked and for an auditor. */
export function ErasureCertificate({ request }: { request: ErasureRequest }) {
  const c = request.certificate;
  if (!c) return null;
  return (
    <section className="card erasure-card" aria-label={t("Erasure certificate")} data-erasure-certificate={request.id}>
      <div className="erasure-head">
        <h3 className="h3">{t("Erasure certificate")}</h3>
        <span className="grow" />
        <span className="tag">ER-{String(request.id).padStart(4, "0")}</span>
      </div>
      <dl className="pairs mt-4">
        <dt>{t("Asked")}</dt>
        <dd>
          {formatDate(c.asked_on)}, {lower(howWords(c.asked_how))}
        </dd>
        <dt>{t("Started")}</dt>
        <dd>
          {c.started_by} · {formatDate(request.started_at.slice(0, 10))}
        </dd>
        <dt>{t("Approved")}</dt>
        <dd>
          {c.approved_by} · {request.decided_at ? formatDate(request.decided_at.slice(0, 10)) : ""}
        </dd>
        <dt>{t("Blanked")}</dt>
        <dd>
          {plural(c.blanked.records, t("record"), t("records"))}, {plural(c.blanked.versions, t("version"), t("versions"))}
        </dd>
        <dt>{t("Deleted")}</dt>
        <dd>
          {plural(c.deleted.notes, t("note"), t("notes"))}, {plural(c.deleted.attachments, t("attachment"), t("attachments"))}, {plural(c.deleted.search_entries, t("search entry"), t("search entries"))}
          {c.deleted.words?.emails ? `, ${plural(c.deleted.words.emails, t("message"), t("messages"))}` : null}
          {c.deleted.words?.conversations ? `, ${plural(c.deleted.words.conversations, t("conversation"), t("conversations"))}` : null}
        </dd>
        <dt>{t("Kept by law")}</dt>
        <dd>
          {request.kept_erased
            ? t("Erased too, once their retention ended, {date}", { date: formatDate(request.kept_erased.at.slice(0, 10)) })
            : c.kept.length
              ? t("{records}, until {date}", { records: plural(c.kept.length, t("frozen record"), t("frozen records")), date: formatDate(c.kept_until ?? "") })
              : t("Nothing")}
        </dd>
        <dt>{t("Audit entry")}</dt>
        <dd className="source">#{c.audit_id}</dd>
      </dl>
    </section>
  );
}

/** A dossier's erasures, for whoever may manage: the open one to decide, and the certificate of one done. */
export function useErasures(object: string, on: boolean, round: number) {
  return useLoad<{ requests: ErasureRequest[] }>(() => (on ? tool("erasure", { object }) : Promise.resolve({ requests: [] })), [object, on, round]);
}

/** An erasure in Decisions, opened beside the queue. */
export function ErasureView({ id, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<{ requests: ErasureRequest[] }>(() => tool("erasure", { id }), [id], onSignedOut);
  const request = read.data?.requests[0];
  return (
    <div className="detail-inner" data-erasure-view={id}>
      <div className="eyebrow">{eyebrow}</div>
      {read.problem ? <p className="problem">{read.problem}</p> : null}
      {request ? (
        <>
          <p className="meta">
            <Link href={recordPath(request.object)}>
              {typeLabel(typeOf(request.object))} · {idOf(request.object)}
            </Link>
          </p>
          <ErasureDecision request={request} onDecided={onDecided} />
        </>
      ) : null}
    </div>
  );
}
