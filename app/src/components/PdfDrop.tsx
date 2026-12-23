// PDFs dropped where spreadsheets are: on a type's list, on Uploads,
// or picked from Import. Each is kept and read by the engine's `drop_file`, and shows in a short queue on the page it was
// dropped on: what it is, or that it fits no type. One is reviewed beside its page and made with its type's own create
// action, or the rest go to Decisions as one card with a line for each. Nothing is made until a person accepts it.
//
// A field and its passage on the page light up together, from either side. What the page labels carries no mark. What a
// model read, or a record matched by its name, says "Check this". A file no model may read says so, and why.
//
// Everything is read through `dropped_files` at the reader's clearance: their own files, and in Decisions the ones they
// may read and accept. The page's text is only ever shown as text.

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { IconChevronRight, IconFileText, IconFileUnknown, IconLock, IconX } from "@tabler/icons-react";
import { manager, tool, type Me } from "../api";
import { describe, useLoad } from "../load";
import type { Live } from "../events";
import { Link } from "../router";
import { formatNumber, label, levelName, lower, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { Button, Combobox, Dialog, useToast } from "../ui";
import { ParamInput, givenValue } from "./Actions";
import { NewTypeFields, asBase64, fieldsOf, publishAndWait, type Draft } from "./SheetDrop";
import { pathFor } from "./SetupSpecs";
import { Value } from "./Value";

/** What the PDF chooser takes. */
export const PDFS = ".pdf,application/pdf";

/** The most a file may be, as the engine takes it. */
const MOST_BYTES = 25 * 1024 * 1024;

/** How many files are sent to be read at once. */
const AT_ONCE = 2;

/** One input of the type's create action, as it was read. */
type FileField = {
  name: string;
  /** Its kind, or `record`, of the type `of`. */
  type: string;
  of?: string | null;
  required: boolean;
  values?: string[];
  value: unknown;
  title?: unknown;
  by?: "rule" | "model";
  matched?: boolean;
  check?: boolean;
  words?: string;
  sure?: number | null;
  page?: number | null;
  start?: number | null;
  end?: number | null;
};

/** A dropped file, as `dropped_files` gives it. */
export type DroppedFile = {
  id: number;
  name: string;
  level?: string;
  on?: string | null;
  state: "reading" | "ready" | "no_type" | "no_text" | "not_read";
  why?: "no_model" | "not_cleared" | "model_failed" | "stopped" | null;
  type?: string;
  fields?: FileField[];
  checks?: number;
  complete?: boolean;
  model?: { name: string; level?: string; missing?: string[] };
  /** It couldn't be read before, and can be now. */
  again?: boolean;
  pages?: { page: number; text: string }[];
};

type Mine = { files: DroppedFile[]; may_draft: boolean };

/** A file on its way to the engine, or that it didn't take. */
type Sending = { key: string; name: string; problem?: string };

const isPdf = (file: File) => file.type === "application/pdf" || file.name.toLowerCase().endsWith(".pdf");

/** What was dropped, as PDFs and the rest, which the spreadsheet drop takes. */
export function sorted(files: File[]): { pdfs: File[]; sheets: File[] } {
  return { pdfs: files.filter(isPdf), sheets: files.filter((f) => !isPdf(f)) };
}

/** Where files were dropped, by name: a type's list, or Uploads. */
const placeOf = (on?: string | null) => (on ? typePlural(on) : t("Uploads"));

/** The person's own dropped files on a list, or on Uploads, and what sends more. */
export function usePdfs(on: string | undefined, enabled: boolean) {
  const read = useLoad<Mine>(() => (enabled ? tool("dropped_files", on ? { type: on } : {}) : Promise.resolve({ files: [], may_draft: false })), [on ?? "", enabled]);
  const [sending, setSending] = useState<Sending[]>([]);
  const waiting = useRef<{ key: string; file: File }[]>([]);
  const busy = useRef(0);
  const n = useRef(0);
  const { reload } = read;

  const next = useCallback(() => {
    while (busy.current < AT_ONCE && waiting.current.length) {
      const { key, file } = waiting.current.shift()!;
      busy.current += 1;
      const send = async () => {
        if (file.size > MOST_BYTES) throw new Error(t("Files must be 25 MB or smaller."));
        await tool("drop_file", { name: file.name, content_base64: await asBase64(file), ...(on ? { type: on } : {}) });
      };
      send()
        .then(
          () => {
            setSending((now) => now.filter((s) => s.key !== key));
            reload();
          },
          (error) => setSending((now) => now.map((s) => (s.key === key ? { ...s, problem: describe(error) } : s))),
        )
        .finally(() => {
          busy.current -= 1;
          next();
        });
    }
  }, [on, reload]);

  const add = (files: File[]) => {
    const fresh = files.map((file) => ({ key: `${(n.current += 1)}-${file.name}`, file }));
    waiting.current.push(...fresh);
    setSending((now) => [...now, ...fresh.map(({ key, file }) => ({ key, name: file.name }))]);
    next();
  };

  // One that couldn't be read before, and can be now, is read again on its own, once.
  const tried = useRef(new Set<number>());
  useEffect(() => {
    for (const f of read.data?.files ?? []) {
      if (!f.again || tried.current.has(f.id)) continue;
      tried.current.add(f.id);
      tool("drop_file", { id: f.id }).then(reload, () => undefined);
    }
  }, [read.data, reload]);

  // One still being read, as after a reload of the page, is asked about again until it's done. Those sent from here
  // say so themselves.
  const reading = (read.data?.files ?? []).some((f) => f.state === "reading") && sending.every((s) => s.problem);
  useEffect(() => {
    if (!reading) return;
    const every = window.setInterval(reload, 3000);
    return () => window.clearInterval(every);
  }, [reading, reload]);

  return { files: read.data?.files ?? [], mayDraft: read.data?.may_draft ?? false, sending, add, reload, forget: (key: string) => setSending((now) => now.filter((s) => s.key !== key)) };
}

export type Pdfs = ReturnType<typeof usePdfs>;

/** What names the record a file holds: the first record it's for, or its title. */
function about(f: DroppedFile): ReactNode {
  const filled = (f.fields ?? []).filter((x) => x.value !== null && x.value !== undefined);
  const one = filled.find((x) => x.type === "record") ?? filled.find((x) => x.type === "string");
  return one ? <Value value={one.title ?? one.value} /> : null;
}

/** What a file is, in a few words under its name. */
function said(f: DroppedFile): ReactNode {
  switch (f.state) {
    case "reading":
      return t("Reading…");
    case "ready": {
      const what = about(f);
      return <>{typeLabel(f.type ?? "")}{what ? <> · {what}</> : null}</>;
    }
    case "no_type":
      return t("Doesn't fit a type");
    case "no_text":
      return t("No text to read");
    case "not_read":
      return f.why === "not_cleared" ? t("Needs a model cleared for it") : f.why === "no_model" ? t("Needs a model") : t("It couldn't be read.");
  }
}

function Glyph({ f }: { f: DroppedFile }) {
  if (f.state === "reading") return <span className="glyph"><span className="spinner" aria-hidden="true" /></span>;
  if (f.state === "ready") return <span className="glyph brand"><IconFileText className="icon" aria-hidden="true" /></span>;
  return <span className="glyph">{f.state === "not_read" ? <IconLock className="icon" aria-hidden="true" /> : <IconFileUnknown className="icon" aria-hidden="true" />}</span>;
}

/** The dropped files on the page they were dropped on. Nothing shows while there are none. */
export function PdfQueue({ pdfs, me, onMade }: { pdfs: Pdfs; me: Me; onMade?: () => void }) {
  const { files, sending, reload } = pdfs;
  const [open, setOpen] = useState<number>();
  const [drafting, setDrafting] = useState<DroppedFile>();
  const [problem, setProblem] = useState<string>();
  // The files as they were when the review began, so its count holds still while it goes through them.
  const [through, setThrough] = useState<DroppedFile[]>([]);
  if (files.length === 0 && sending.length === 0) return null;
  const toReview = files.filter((f) => f.state === "ready" || f.state === "not_read" || f.state === "no_text");
  const ready = files.filter((f) => f.state === "ready");
  const review = (id: number) => {
    setThrough(toReview);
    setOpen(id);
  };
  const act = (work: Promise<unknown>) => {
    setProblem(undefined);
    work.then(
      () => {
        reload();
        onMade?.();
      },
      (error) => setProblem(describe(error)),
    );
  };
  // A file being sent is in the list as well once it's kept, until it's read.
  const shown = files.filter((f) => !(f.state === "reading" && sending.some((s) => !s.problem && s.name === f.name)));
  return (
    <section className="card rows pd-drop" aria-label={t("Dropped files")}>
      <div className="pd-drop-head">
        <span className="grow">
          <h2 className="h3">{plural(shown.length + sending.length, "PDF", t("PDFs"))}</h2>
          <span className="meta">{t("Nothing is made until you accept it.")}</span>
        </span>
        {ready.length ? <Button variant="ghost" onClick={() => act(tool("send_files", { ids: ready.map((f) => f.id) }))}>{ready.length === files.length ? t("Send to Decisions") : t("Send the rest to Decisions")}</Button> : null}
        {ready.length ? <Button variant="primary" onClick={() => review(ready[0].id)}>{t("Review")}</Button> : null}
      </div>
      {problem ? <p className="problem pd-problem" role="alert">{problem}</p> : null}
      {shown.map((f) => {
        const words = (
          <span className="grow">
            <span className="row-title truncate" title={f.name} data-said>{f.name}</span>
            <span className="row-sub">{said(f)}</span>
          </span>
        );
        const opens = toReview.includes(f);
        return (
          <div className="row" key={f.id} data-file={f.name} data-state={f.state}>
            {opens ? <button type="button" className="pd-open" onClick={() => review(f.id)}><Glyph f={f} />{words}<IconChevronRight size={16} className="pd-go" aria-hidden="true" /></button> : <><Glyph f={f} />{words}</>}
            {f.state === "no_type" && pdfs.mayDraft ? <Button variant="ghost" onClick={() => setDrafting(f)}>{t("Draft a type from it")}</Button> : null}
            {f.state === "reading" ? null : <Button variant="ghost" className="pd-off" icon={<IconX size={16} aria-hidden="true" />} label={t("Remove {name}", { name: f.name })} onClick={() => act(tool("remove_file", { id: f.id }))} />}
          </div>
        );
      })}
      {sending.map((s) => (
        <div className="row" key={s.key} data-file={s.name} data-state={s.problem ? "refused" : "reading"}>
          <span className="glyph">{s.problem ? <IconFileUnknown className="icon" aria-hidden="true" /> : <span className="spinner" aria-hidden="true" />}</span>
          <span className="grow">
            <span className="row-title truncate" title={s.name} data-said>{s.name}</span>
            <span className={s.problem ? "row-sub problem" : "row-sub"}>{s.problem ?? t("Reading…")}</span>
          </span>
          {s.problem ? <Button variant="ghost" className="pd-off" icon={<IconX size={16} aria-hidden="true" />} label={t("Remove {name}", { name: s.name })} onClick={() => pdfs.forget(s.key)} /> : null}
        </div>
      ))}
      {open !== undefined ? <PdfReview files={through} at={open} me={me} onAt={setOpen} onClose={() => setOpen(undefined)} onChanged={() => { reload(); onMade?.(); }} /> : null}
      {drafting ? <DraftFrom file={drafting} onClose={() => setDrafting(undefined)} onDone={reload} /> : null}
    </section>
  );
}

/** A type drafted from a file that fits none, to look over, publish, and read the file into. */
function DraftFrom({ file, onClose, onDone }: { file: DroppedFile; onClose: () => void; onDone: () => void }) {
  const read = useLoad<{ draft: Draft }>(() => tool("drop_file", { id: file.id, draft: true }), [file.id]);
  const [changed, setChanged] = useState<Draft>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const draft = changed ?? read.data?.draft;
  const create = async () => {
    if (!draft) return;
    setBusy(true);
    setProblem(undefined);
    try {
      const started = await manager.fromFile({ from_file: { type: draft.type, level: draft.level, meaning: draft.meaning, fields: fieldsOf(draft) } });
      await publishAndWait(started.name, (types) => types.some((x) => x.type === started.type));
      await tool("drop_file", { id: file.id, type: started.type });
      onDone();
      onClose();
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => (o || busy ? undefined : onClose())}
      className="sd"
      dataSheet="pdf-draft"
      title={t("A new type")}
      description={<span data-said>{file.name}</span>}
      footer={<Button variant="primary" disabled={busy || !draft?.type.trim()} onClick={create}>{t("Create {type}", { type: draft?.type.trim() || "…" })}</Button>}
    >
      <div className="sd-body">
        {draft ? <NewTypeFields draft={draft} onChange={setChanged} /> : read.problem ? <p className="problem" role="alert">{read.problem}</p> : <div className="skeleton tall" aria-label={t("Loading")} />}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
      </div>
    </Dialog>
  );
}

/** What a person changed in a field: the text its input holds, a currency beside an amount, and a record's name. */
type Edit = { text: string; currency: string; title?: string };

const amountOf = (v: unknown): { amount: unknown; currency: string } | undefined => (v && typeof v === "object" && "amount" in v ? (v as { amount: unknown; currency: string }) : undefined);

/** A field's value as its input holds it. */
function asText(f: FileField): Edit {
  const money = amountOf(f.value);
  if (money) return { text: String(money.amount), currency: money.currency };
  if (f.value === null || f.value === undefined) return { text: "", currency: "" };
  return { text: f.type === "timestamp" ? String(f.value).slice(0, 16) : String(f.value), currency: "" };
}

/** Choosing the record a field is for, by its name, among all those the person may read. */
function RecordPick({ of, value, title, onChange }: { of: string; value: string; title?: unknown; onChange: (object: string, title: string) => void }) {
  const [typed, setTyped] = useState("");
  const [text, setText] = useState("");
  useEffect(() => {
    const soon = window.setTimeout(() => setText(typed.trim()), 250);
    return () => window.clearTimeout(soon);
  }, [typed]);
  const listed = useLoad<{ records: { object: string; title: unknown }[] }>(() => tool("query", { type: of, limit: 50, ...(text ? { text } : {}) }), [of, text]);
  const words = (v: unknown): string => (v && typeof v === "object" && "untrusted_text" in v ? String((v as { untrusted_text: unknown }).untrusted_text) : String(v ?? ""));
  // Two of the same name are told apart by their ids.
  const found = (listed.data?.records ?? []).map((r) => ({ value: r.object, label: words(r.title) || r.object }));
  const options: { value: string; label: string; hint?: string }[] = found.map((o) => (found.some((x) => x !== o && x.label === o.label) ? { ...o, hint: o.value.slice(o.value.indexOf("/") + 1) } : o));
  if (value && !options.some((o) => o.value === value)) options.unshift({ value, label: words(title) || value });
  return <Combobox value={value} onChange={(object) => onChange(object, options.find((o) => o.value === object)?.label ?? object)} onSearch={setTyped} options={options} placeholder={t("Choose one")} aria-label={typeLabel(of)} />;
}

/** How a field was read, in a line under it once it's picked. */
function whyOf(f: FileField, edited: boolean, file: DroppedFile): string {
  if (edited) return t("Changed by you.");
  const sure = f.sure === null || f.sure === undefined ? "" : ` ${t("{n}% sure.", { n: Math.round(f.sure * 100) })}`;
  if (f.value === null || f.value === undefined) {
    if (f.matched && f.words) return t("“{words}” isn't the name of just one {type}. Choose it here.", { type: lower(typeLabel(f.of ?? "")), words: f.words });
    return file.why ? t("The page doesn't label it.") : t("Not on the file");
  }
  if (f.matched) return `${t("Matched to a {type} you have.", { type: lower(typeLabel(f.of ?? "")) })}${sure}`;
  if (f.by === "model" || f.check) return `${t("Worked out from “{words}”.", { words: f.words ?? "" })}${sure}`;
  return t("Read word for word.");
}

/** A page's text with the passages read from it marked. */
function Sheet({ page, text, fields, on, onPick }: { page: number; text: string; fields: FileField[]; on?: string; onPick: (name: string) => void }) {
  const chars = Array.from(text);
  const marks = fields
    .filter((f) => f.page === page && f.start !== null && f.start !== undefined && f.end !== null && f.end !== undefined)
    .sort((a, b) => a.start! - b.start! || b.end! - a.end!);
  const parts: ReactNode[] = [];
  let from = 0;
  for (const f of marks) {
    // Two fields read from the same words share the first one's mark.
    if (f.start! < from) continue;
    parts.push(chars.slice(from, f.start!).join(""));
    parts.push(<mark key={f.name} className={on === f.name ? "pd-q on" : "pd-q"} data-q={f.name} onClick={() => onPick(f.name)}>{chars.slice(f.start!, f.end!).join("")}</mark>);
    from = f.end!;
  }
  parts.push(chars.slice(from).join(""));
  return <article className="pd-sheet" aria-label={t("Page {n}", { n: page })} data-said>{parts}</article>;
}

/** One file beside its page: what was read of it, to change or accept, or why nothing was. */
export function PdfReview({ files, at, me, onAt, onClose, onChanged }: { files: DroppedFile[]; at: number; me: Me; onAt: (id: number) => void; onClose: () => void; onChanged: () => void }) {
  const place = files.findIndex((f) => f.id === at);
  const read = useLoad<DroppedFile>(() => tool("dropped_files", { id: at }), [at]);
  const [on, setOn] = useState<string>();
  // What was changed in each file, kept while the review is open, so skipping one and coming back loses nothing.
  const [changed, setChanged] = useState<Record<number, Record<string, Edit>>>({});
  const edits = changed[at] ?? {};
  const setEdit = (name: string, edit: Edit) => setChanged((all) => ({ ...all, [at]: { ...all[at], [name]: edit } }));
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const page = useRef<HTMLDivElement>(null);
  const toast = useToast();
  useEffect(() => {
    setOn(undefined);
    setProblem(undefined);
  }, [at]);

  const f = read.data?.id === at ? read.data : undefined;
  const known = f ?? files[place];
  const fields = f?.fields ?? [];
  const pick = (name: string) => {
    const now = on === name ? undefined : name;
    setOn(now);
    if (now) page.current?.querySelector(`[data-q="${CSS.escape(now)}"]`)?.scrollIntoView({ behavior: "smooth", block: "center" });
  };
  const next = () => {
    const after = files[place + 1];
    if (after) onAt(after.id);
    else onClose();
  };
  const missing = fields.filter((x) => x.required && !(edits[x.name] ?? asText(x)).text.trim());
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await work();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const make = () =>
    run(async () => {
      const params = Object.fromEntries(Object.entries(edits).map(([name, e]) => {
        const field = fields.find((x) => x.name === name)!;
        return [name, givenValue({ type: field.type }, e.text, e.currency) ?? null];
      }));
      const ran = (await tool("make_from_file", { id: at, params })) as { state: string };
      // Going on to the next file says this one was made, and a note would cover the buttons.
      if (ran.state === "waiting" || !files[place + 1]) toast({ text: ran.state === "waiting" ? t("Waiting for approval.") : t("{type} made", { type: typeLabel(f?.type ?? "") }) });
      onChanged();
      next();
    });
  const again = () =>
    run(async () => {
      await tool("drop_file", { id: at });
      read.reload();
      onChanged();
    });

  const type = known?.type ? lower(typeLabel(known.type)) : "";
  const ready = known?.state === "ready";
  return (
    <Dialog
      open
      onOpenChange={(o) => (o ? undefined : onClose())}
      className="pd-review"
      dataSheet="pdf-review"
      title={<span data-said>{known?.name}</span>}
      description={ready ? t("Read as {type}. {level}, like the file.", { type, level: levelName(known?.level) }) : t("{level}. Only people and models cleared for it may read it.", { level: levelName(known?.level) })}
      footer={
        <>
          <span className="meta grow">{files.length > 1 ? t("{n} of {all}", { n: formatNumber(place + 1), all: formatNumber(files.length) }) : null}</span>
          <Button onClick={next} disabled={busy}>{t("Skip")}</Button>
          {ready ? <Button variant="primary" disabled={busy || !f || missing.length > 0} onClick={make}>{t("Make {type}", { type })}</Button> : null}
        </>
      }
    >
      <div className="pd-doc" ref={page}>
        {(f?.pages ?? []).map((p) => <Sheet key={p.page} page={p.page} text={p.text} fields={fields} on={on} onPick={pick} />)}
        {f && !f.pages?.length ? <p className="small soft pd-empty">{t("There's no text on it, as on a scan or a photo.")}</p> : null}
      </div>
      <aside className="pd-side">
        {read.problem ? <p className="problem" role="alert">{read.problem}</p> : null}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
        {f && ready ? (
          <div className="pd-fields">
            {fields.map((x) => {
              const edit = edits[x.name];
              const shown = edit ?? asText(x);
              const empty = !shown.text.trim();
              const picked = on === x.name;
              const look = !edit && Boolean(x.check) && (!empty || Boolean(x.matched));
              return (
                <div key={x.name} className={picked ? "pd-field on" : "pd-field"} data-field={x.name} data-check={look ? "" : undefined}>
                  <button type="button" className="pd-pick" aria-expanded={picked} onClick={() => pick(x.name)}>
                    <span className="meta">{label(x.name)}</span>
                    {look ? <span className="pd-check">{t("Check this")}</span> : empty && x.required ? <span className="pd-check">{t("Needed")}</span> : null}
                    {picked ? null : (
                      <span className={empty ? "pd-value muted" : "pd-value"}>
                        {empty ? (x.matched && x.words ? t("Not matched") : f.why ? t("Not read") : t("Not on the file")) : edit ? (x.type === "record" ? <Value value={edit.title ?? edit.text} /> : <Value value={givenValue({ type: x.type }, edit.text, edit.currency)} />) : <Value value={x.title ?? x.value} />}
                      </span>
                    )}
                  </button>
                  {picked ? (
                    <div className="pd-edit">
                      {x.type === "record" && x.of ? (
                        <RecordPick of={x.of} value={shown.text} title={edit?.title ?? x.title} onChange={(text, title) => setEdit(x.name, { text, currency: "", title })} />
                      ) : (
                        <ParamInput param={{ name: x.name, type: x.type, meaning: "", required: x.required, values: x.values }} value={shown.text} currency={shown.currency} onChange={(text) => setEdit(x.name, { ...shown, text })} onCurrency={(currency) => setEdit(x.name, { ...shown, currency })} />
                      )}
                      <span className="meta">{whyOf(x, Boolean(edit), f)}</span>
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        ) : f ? (
          <Blocked f={f} me={me} busy={busy} onAgain={again} />
        ) : read.problem ? null : (
          <div className="skeleton tall" aria-label={t("Loading")} />
        )}
      </aside>
    </Dialog>
  );
}

/** Why nothing was read of a file, and the one thing to do about it. */
function Blocked({ f, me, busy, onAgain }: { f: DroppedFile; me: Me; busy: boolean; onAgain: () => void }) {
  const why =
    f.state === "no_text" ? t("Sepia reads a PDF's text, and this one has none.")
    : f.why === "not_cleared" && f.model?.missing?.length ? t("The documents model isn't cleared for {compartments}, so nothing was sent to it.", { compartments: f.model.missing.join(", ") })
    : f.why === "not_cleared" ? t("The documents model can read up to {level}, so nothing was sent to it.", { level: levelName(f.model?.level) })
    : f.why === "no_model" ? t("No model is set to read documents.")
    : t("The model didn't answer. Nothing was changed.");
  const settings = f.why === "not_cleared" || f.why === "no_model";
  return (
    <div className="pd-blocked" data-why={f.why ?? f.state}>
      <span className="glyph big">{f.why === "not_cleared" ? <IconLock className="icon" aria-hidden="true" /> : <IconFileUnknown className="icon" aria-hidden="true" />}</span>
      <h3 className="h3">{t("Not read")}</h3>
      <p className="small soft measure">{why}</p>
      {f.state === "no_text" ? null : settings ? (me.may_manage ? <Link className="btn" href={pathFor("ai")}>{t("Choose a model in Settings")}</Link> : null) : <Button disabled={busy} onClick={onAgain}>{t("Try again")}</Button>}
    </div>
  );
}

type Card = { card: number; on?: string | null; by: string; mine: boolean; files: DroppedFile[]; stayed: { id: number; name: string; state: string; why?: string | null }[] };

/** The first amount a file names, for its line. */
function amountIn(f: DroppedFile): ReactNode {
  const one = (f.fields ?? []).find((x) => x.type === "money" && x.value);
  return one ? <> · <Value value={one.value} /></> : null;
}

const LIVE_CARD: Live = { kinds: ["decisions"] };

/** Files sent to Decisions together: a line for each the reader may read, to accept as it is or open first. */
export function PdfCard({ card, me, onDecided, onChanged, onSignedOut }: { card: number; me: Me; onDecided: () => void; onChanged: () => void; onSignedOut: () => void }) {
  const read = useLoad<Card>(() => tool("dropped_files", { card }), [card], onSignedOut, { live: LIVE_CARD });
  const [open, setOpen] = useState<number>();
  const [through, setThrough] = useState<DroppedFile[]>([]);
  const [busy, setBusy] = useState<number>();
  const [problem, setProblem] = useState<string>();
  const left = useRef(0);
  const d = read.data;
  left.current = d?.files.length ?? 0;
  if (!d) return read.problem ? <p className="problem">{read.problem}</p> : <div className="skeleton tall" aria-label={t("Loading")} />;
  // The last one done, the queue goes on to its next choice.
  const done = () => {
    if (left.current <= 1) onDecided();
    else {
      read.reload();
      onChanged();
    }
  };
  const accept = (f: DroppedFile) => {
    setBusy(f.id);
    setProblem(undefined);
    tool("make_from_file", { id: f.id }).then(done, (error) => setProblem(describe(error))).finally(() => setBusy(undefined));
  };
  const marked = d.files.some((f) => f.checks);
  return (
    <article className="choice-detail" data-card={card}>
      <header className="choice-head">
        <div className="eyebrow">{t("Dropped on {place}", { place: placeOf(d.on) })}</div>
        <h2 className="title">{plural(d.files.length, t("record from a PDF"), t("records from PDFs"))}</h2>
        {marked ? <p className="small muted">{t("Check what's marked, then accept.")}</p> : null}
      </header>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="card rows pd-lines">
        {d.files.map((f) => (
          <div className="row" key={f.id} data-file={f.name}>
            <Glyph f={f} />
            <span className="grow">
              <span className="row-title truncate" title={f.name} data-said>{f.name}</span>
              <span className="row-sub">{said(f)}{amountIn(f)}</span>
            </span>
            {f.checks ? <span className="pd-check">{t("{n} to check", { n: formatNumber(f.checks) })}</span> : null}
            <Button variant="ghost" onClick={() => { setThrough(d.files); setOpen(f.id); }}>{t("Open")}</Button>
            {f.complete ? <Button disabled={busy !== undefined} onClick={() => accept(f)}>{t("Accept")}</Button> : null}
          </div>
        ))}
      </div>
      {d.stayed.length ? (
        <p className="meta" data-stayed>
          {t("Still on {place}: {files}.", { place: placeOf(d.on), files: d.stayed.map((f) => (f.state === "no_type" ? t("{name} needs a type", { name: f.name }) : f.state === "no_text" ? t("{name} has no text", { name: f.name }) : f.why === "not_cleared" ? t("{name} needs a model cleared for it", { name: f.name }) : t("{name} wasn't read", { name: f.name }))).join(", ") })}
        </p>
      ) : null}
      {open !== undefined ? <PdfReview files={through} at={open} me={me} onAt={setOpen} onClose={() => setOpen(undefined)} onChanged={done} /> : null}
    </article>
  );
}
