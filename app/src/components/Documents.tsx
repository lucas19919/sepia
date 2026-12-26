// Attached documents on a record's dossier, with a citation passage reader and in-document search, and the record's
// Files: a dropzone that puts a file on the record, a preview of pictures and PDFs, and a download, each through
// the guard. Reads through `attachments`, `read_document`, and `search_documents` under the reader's clearance.

import { useEffect, useRef, useState, type DragEvent, type FormEvent } from "react";
import { IconDownload, IconEye, IconFile, IconFileText, IconPhoto, IconSearch, IconUpload } from "@tabler/icons-react";
import { attachments, tool, type RecordFile } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp, plural } from "../format";
import { t } from "../i18n";
import { Button, Dialog, TextInput } from "../ui";

export type DocSummary = {
  id: string;
  filename: string;
  title: string;
  source: string;
  mime_type: string;
  page_count: number;
  chunk_count: number;
  created_at?: string;
  /** The records it's linked to that the reader may see. */
  links?: { object: string; type: string; id: string; role: string }[];
};

type DocChunk = {
  part: string;
  chunk_index: number;
  page: number;
  text: { untrusted_text?: string } | string;
};

type DocDetail = {
  id: string;
  filename: string;
  title: string;
  source: string;
  page_count: number;
  chunks: DocChunk[];
};

type SearchHit = {
  part: string;
  document_id: string;
  filename: string;
  page: number;
  text: { untrusted_text?: string } | string;
};

function chunkText(raw: DocChunk["text"]): string {
  if (typeof raw === "string") return raw;
  return raw?.untrusted_text ?? "";
}

/** What the reader opens a document from. */
export type DocToRead = Pick<DocSummary, "id" | "filename" | "title" | "source" | "page_count">;

/** A document's passages, and a search in it. With `asked`, it opens on what that finds in it. */
export function DocumentReader({ doc, asked = "", onClose }: { doc: DocToRead; asked?: string; onClose: () => void }) {
  const detail = useLoad<DocDetail>(() => tool("read_document", { id: doc.id, limit: 50 }) as Promise<DocDetail>, [doc.id]);
  const [query, setQuery] = useState(asked);
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [problem, setProblem] = useState<string>();

  const search = async () => {
    const q = query.trim();
    if (!q) {
      setHits(null);
      return;
    }
    setSearching(true);
    setProblem(undefined);
    try {
      const res = (await tool("search_documents", { query: q, document: doc.id, limit: 20 })) as { hits?: SearchHit[] };
      setHits(res.hits ?? []);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setSearching(false);
    }
  };
  // Opened from a search, it starts with what that finds here.
  useEffect(() => {
    if (asked) void search();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc.id]);

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={doc.title || doc.filename} wide footer={<Button onClick={onClose}>{t("Close")}</Button>}>
      <p className="meta mb-3">
        {doc.filename} · {doc.source} · {plural(doc.page_count, t("page"), t("pages"))}
      </p>
      <form
        className="btn-row mb-3"
        onSubmit={(event: FormEvent) => {
          event.preventDefault();
          void search();
        }}
      >
        <TextInput
          className="grow"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("Find text or reference number in this document")}
          aria-label={t("Search this document")}
        />
        <Button type="submit" size="s" icon={<IconSearch size={14} aria-hidden="true" />} disabled={searching}>
          {searching ? t("Searching…") : t("Find")}
        </Button>
        {hits !== null ? (
          <Button type="button" variant="ghost" size="s" onClick={() => { setQuery(""); setHits(null); }}>
            {t("Clear")}
          </Button>
        ) : null}
      </form>
      {problem ? <p className="problem mb-3" role="alert">{problem}</p> : null}
      {detail.problem ? <p className="problem mb-3" role="alert">{detail.problem}</p> : null}
      {!detail.data && !detail.problem ? <p className="meta">{t("Loading…")}</p> : null}
      {hits !== null ? (
        hits.length ? (
          <div className="card rows">
            {hits.map((h) => (
              <div key={h.part} className="row align-start">
                <div className="grow">
                  <div className="meta mb-1">
                    {t("Page {n}", { n: h.page })} · <span className="source">{h.part}</span>
                  </div>
                  <p className="small" data-said>{chunkText(h.text)}</p>
                </div>
              </div>
            ))}
          </div>
        ) : (
          <p className="soft small">{t("No matching passages in this document.")}</p>
        )
      ) : detail.data ? (
        <div className="card rows">
          {detail.data.chunks.length === 0 ? <div className="row soft">{t("No text extracted from this document.")}</div> : null}
          {detail.data.chunks.map((c) => (
            <div key={c.part} className="row align-start">
              <div className="grow">
                <div className="meta mb-1">
                  {t("Page {n}", { n: c.page })} · <span className="source">{c.part}</span>
                </div>
                <p className="small" data-said>{chunkText(c.text)}</p>
              </div>
            </div>
          ))}
        </div>
      ) : null}
    </Dialog>
  );
}

/** The most a file put on a record may weigh, as Sepia keeps it. */
const MOST_BYTES = 25 * 1024 * 1024;

/** A file's size, as people read it. */
export function fileSize(bytes: number): string {
  if (bytes < 1024) return t("{n} bytes", { n: bytes });
  if (bytes < 1024 * 1024) return t("{n} KB", { n: Math.round(bytes / 1024) });
  return t("{n} MB", { n: (bytes / (1024 * 1024)).toFixed(1) });
}

/** Pictures and PDFs are shown in the page; anything else is only downloaded. */
const shownInline = (kind: string) => ["application/pdf", "image/png", "image/jpeg", "image/gif", "image/webp"].includes(kind);

function kindIcon(kind: string) {
  if (kind.startsWith("image/")) return <IconPhoto size={16} className="meta" aria-hidden="true" />;
  if (kind === "application/pdf" || kind.startsWith("text/")) return <IconFileText size={16} className="meta" aria-hidden="true" />;
  return <IconFile size={16} className="meta" aria-hidden="true" />;
}

/** Where filing a file into the firm's file store stands, in a few words. */
function filingLine(filing: RecordFile["filing"]): string | null {
  if (!filing) return null;
  // The folder is named from the record's title, so it's withheld from a reader who can't read that.
  const shown = (v: unknown) => (typeof v === "string" ? v : null);
  const folder = shown(filing.folder) ?? t("withheld");
  if (filing.state === "filed") return t("Filed in {folder}", { folder: shown(filing.path) ?? folder });
  if (filing.state === "failed") return t("Couldn't be filed in {folder}", { folder });
  if (filing.attempts > 0) return t("Filing in {folder}, tried again at {at}", { folder, at: formatStamp(filing.next_attempt) });
  return t("Filing in {folder}", { folder });
}

/** Reads a file the browser was given as base64. */
function asBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const raw = typeof reader.result === "string" ? reader.result : "";
      resolve(raw.slice(raw.indexOf(",") + 1));
    };
    reader.onerror = () => reject(new Error(t("That file couldn't be read.")));
    reader.readAsDataURL(file);
  });
}

/** A picture or PDF on the record, shown through the guard, never from anywhere else. */
function FilePreview({ object, file, onClose }: { object: string; file: RecordFile; onClose: () => void }) {
  const href = attachments.href(object, file.id, true);
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={file.filename}
      wide
      footer={
        <>
          <a className="btn" href={attachments.href(object, file.id)} download={file.filename}>
            <IconDownload size={16} aria-hidden="true" />
            {t("Download")}
          </a>
          <Button onClick={onClose}>{t("Close")}</Button>
        </>
      }
    >
      {file.mime_type.startsWith("image/") ? (
        <img className="file-preview" src={href} alt={file.filename} data-preview={file.id} />
      ) : (
        <iframe className="file-preview" src={href} title={file.filename} data-preview={file.id} />
      )}
    </Dialog>
  );
}

/** A record's files: everything linked to it that the person may read, and a dropzone that puts a file on it at the
 * record's clearance. Each file is previewed, read or downloaded only through the guard. */
export function RecordFiles({ object, canAdd }: { object: string; canAdd: boolean }) {
  const listed = useLoad(() => attachments.list(object), [object]);
  const [reading, setReading] = useState<RecordFile | null>(null);
  const [showing, setShowing] = useState<RecordFile | null>(null);
  const [over, setOver] = useState(false);
  const [busy, setBusy] = useState<string>();
  const [problem, setProblem] = useState<string>();
  const picker = useRef<HTMLInputElement>(null);
  const files = listed.data?.files ?? [];

  const add = async (chosen: File[]) => {
    setProblem(undefined);
    for (const file of chosen) {
      if (file.size > MOST_BYTES) {
        setProblem(t("{name} is larger than 25 MB, which is the most a record keeps.", { name: file.name }));
        continue;
      }
      setBusy(file.name);
      try {
        await attachments.add(object, { name: file.name, mime_type: file.type, content_base64: await asBase64(file) });
      } catch (error) {
        setProblem(describe(error));
      }
    }
    setBusy(undefined);
    listed.reload();
  };
  const dropped = (event: DragEvent) => {
    event.preventDefault();
    setOver(false);
    if (canAdd && !busy) void add(Array.from(event.dataTransfer.files));
  };

  // Nothing to show and nothing to add: the record's dossier stays as it was.
  if (!canAdd && !files.length) return null;
  return (
    <section aria-label={t("Files")} data-files>
      <div className="section-head">
        <h2 className="h2">{t("Files")}</h2>
        {files.length ? <span className="count">{files.length}</span> : null}
      </div>
      {canAdd ? (
        <div
          className={over ? "dropzone over" : "dropzone"}
          data-dropzone
          onDragOver={(e) => {
            e.preventDefault();
            setOver(true);
          }}
          onDragLeave={() => setOver(false)}
          onDrop={dropped}
        >
          <IconUpload size={20} className="meta" aria-hidden="true" />
          <span className="small">{busy ? t("Adding {name}…", { name: busy }) : t("Drop files here")}</span>
          <input
            ref={picker}
            type="file"
            multiple
            hidden
            aria-label={t("Choose files")}
            onChange={(e) => {
              const chosen = Array.from(e.target.files ?? []);
              e.target.value = "";
              if (chosen.length) void add(chosen);
            }}
          />
          <Button size="s" disabled={!!busy} onClick={() => picker.current?.click()}>{t("Choose files")}</Button>
          <span className="meta">{t("Up to 25 MB each, kept at this record's clearance.")}</span>
        </div>
      ) : null}
      {problem ? <p className="problem mt-2" role="alert">{problem}</p> : null}
      {listed.problem ? <p className="problem mt-2" role="alert">{listed.problem}</p> : null}
      {files.length ? (
        <div className="card rows mt-2">
          {files.map((f) => {
            const filing = filingLine(f.filing);
            return (
              <div key={f.id} className="row" data-file={f.id}>
                {kindIcon(f.mime_type)}
                <span className="grow truncate">
                  <span className="row-title" data-said>{f.filename}</span>
                  <span className="row-sub block">
                    {[fileSize(f.byte_size), f.chunk_count ? plural(f.page_count, t("page"), t("pages")) : null].filter(Boolean).join(" · ")}
                  </span>
                  {filing ? (
                    <span className={f.filing?.state === "failed" ? "row-sub block problem" : "row-sub block"} data-filing={f.filing?.state}>
                      {filing}
                    </span>
                  ) : null}
                </span>
                {f.file && shownInline(f.mime_type) ? (
                  <Button variant="ghost" size="s" icon={<IconEye size={16} aria-hidden="true" />} label={t("Preview {name}", { name: f.filename })} onClick={() => setShowing(f)} />
                ) : null}
                {f.chunk_count ? <Button variant="ghost" size="s" onClick={() => setReading(f)}>{t("Read")}</Button> : null}
                {f.file ? (
                  <a className="btn ghost square" href={attachments.href(object, f.id)} download={f.filename} aria-label={t("Download {name}", { name: f.filename })} title={t("Download {name}", { name: f.filename })}>
                    <IconDownload size={16} aria-hidden="true" />
                  </a>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : null}
      {reading ? <DocumentReader doc={reading} onClose={() => setReading(null)} /> : null}
      {showing ? <FilePreview object={object} file={showing} onClose={() => setShowing(null)} /> : null}
    </section>
  );
}
