// PDFs dropped where spreadsheets are. One that's read waits in Decisions as the record it would make, and one that
// can't be stays here, with why.

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { IconChevronRight, IconFileText, IconFileUnknown, IconX } from "@tabler/icons-react";
import { manager, tool, type Me } from "../api";
import { describe, useLoad, useTry } from "../load";
import { Link } from "../router";
import { levelName, plural } from "../format";
import { t } from "../i18n";
import { Button, Dialog } from "../ui";
import { NewTypeFields, fieldsOf, publishAndWait, type Draft } from "./SheetDrop";
import { pathFor } from "./SetupSpecs";
import { asBase64 } from "../files";

/** What the PDF chooser takes. */
export const PDFS = ".pdf,application/pdf";

/** The most a file may be, as the engine takes it. */
const MOST_BYTES = 25 * 1024 * 1024;

/** How many files are sent to be read at once. */
const AT_ONCE = 2;

/** One input of the type's create action, as it was read. */
export type FileField = {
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
  /** Whether the reader dropped it. */
  mine: boolean;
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

type Pdfs = ReturnType<typeof usePdfs>;

/** What's in the way of a file nothing was made of, and nothing when it's being read. */
function whyNot(f: DroppedFile): string {
  if (f.state === "no_type") return t("Doesn't fit a type");
  if (f.state === "no_text") return t("Sepia reads a PDF's text, and this one has none.");
  if (f.state !== "not_read") return t("Reading…");
  if (f.why === "no_model") return t("No model is set to read documents.");
  if (f.why !== "not_cleared") return t("The model didn't answer. Nothing was changed.");
  return f.model?.missing?.length
    ? t("The documents model isn't cleared for {compartments}, so nothing was sent to it.", { compartments: f.model.missing.join(", ") })
    : t("The documents model can read up to {level}, so nothing was sent to it.", { level: levelName(f.model?.level) });
}

/** The dropped files on the page they were dropped on: those being read, those that couldn't be with what to do, and how
 * many wait in Decisions, unless the page `lists` those itself. Nothing shows while there are none. */
export function PdfQueue({ pdfs, me, lists = false, onChanged }: { pdfs: Pdfs; me: Me; lists?: boolean; onChanged?: () => void }) {
  const { files, sending, reload } = pdfs;
  const [drafting, setDrafting] = useState<DroppedFile>();
  const { busy, problem, attempt } = useTry();
  const ready = files.filter((f) => f.state === "ready");
  // A file being sent is in the list as well once it's kept, until it's read.
  const rest = files.filter((f) => f.state !== "ready" && !(f.state === "reading" && sending.some((s) => !s.problem && s.name === f.name)));
  if (rest.length + sending.length + (lists ? 0 : ready.length) === 0) return null;
  const act = (name: string, id: number) =>
    void attempt(async () => {
      await tool(name, { id });
      reload();
      onChanged?.();
    });
  const line = (key: string | number, name: string, state: string, words: string, acts: ReactNode) => (
    <div className="row" key={key} data-file={name} data-state={state}>
      <span className="glyph">{state === "reading" ? <span className="spinner" aria-hidden="true" /> : <IconFileUnknown className="icon" aria-hidden="true" />}</span>
      <span className="grow">
        <span className="row-title truncate" title={name} data-said>{name}</span>
        <span className={state === "refused" ? "row-sub problem" : "row-sub"}>{words}</span>
      </span>
      {acts}
    </div>
  );
  const off = (name: string, run: () => void) => <Button variant="ghost" className="pd-off" icon={<IconX size={16} aria-hidden="true" />} label={t("Remove {name}", { name })} disabled={busy} onClick={run} />;
  return (
    <section className="card rows pd-drop" aria-label={t("Dropped files")}>
      {problem ? <p className="problem pd-problem" role="alert">{problem}</p> : null}
      {ready.length && !lists ? (
        <Link className="row" href={ready.length === 1 ? `/decisions?choice=file:${ready[0].id}` : "/decisions?kind=files"} data-ready={ready.length}>
          <span className="glyph brand"><IconFileText className="icon" aria-hidden="true" /></span>
          <span className="grow row-title">{plural(ready.length, t("record from a PDF"), t("records from PDFs"))}</span>
          <span className="meta">{t("In Decisions")}</span>
          <IconChevronRight size={16} className="pd-go" aria-hidden="true" />
        </Link>
      ) : null}
      {rest.map((f) =>
        line(f.id, f.name, f.state, whyNot(f), f.state === "reading" ? null : (
          <>
            {f.state === "no_type" && pdfs.mayDraft ? <Button variant="ghost" onClick={() => setDrafting(f)}>{t("Draft a type from it")}</Button> : null}
            {f.state === "not_read" ? (
              f.why !== "no_model" && f.why !== "not_cleared" ? <Button variant="ghost" disabled={busy} onClick={() => act("drop_file", f.id)}>{t("Try again")}</Button>
              : me.may_manage ? <Link className="btn ghost" href={pathFor("ai")}>{t("Choose a model")}</Link>
              : null
            ) : null}
            {off(f.name, () => act("remove_file", f.id))}
          </>
        )),
      )}
      {sending.map((s) => line(s.key, s.name, s.problem ? "refused" : "reading", s.problem ?? t("Reading…"), s.problem ? off(s.name, () => pdfs.forget(s.key)) : null))}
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
      <div className="stack-5">
        {draft ? <NewTypeFields draft={draft} onChange={setChanged} /> : read.problem ? <p className="problem" role="alert">{read.problem}</p> : <div className="skeleton tall" aria-label={t("Loading")} />}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
      </div>
    </Dialog>
  );
}
