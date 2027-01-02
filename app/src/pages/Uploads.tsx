// Uploads, in Build's Data: every file brought in by hand, those that need a look first, with what each became. The
// spreadsheets are for whoever looks after the data, and the documents are the reader's own (`dropped_files`).

import { useEffect, useRef, useState } from "react";
import { IconFileSpreadsheet, IconFileText } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { Loading } from "../components/Loading";
import { useLoad } from "../load";
import { Link, navigate } from "../router";
import { ago, formatNumber, lower, recordPath, typeLabel, typePlural, typeOf } from "../format";
import { t } from "../i18n";
import { listHref } from "../listquery";
import { EmptyState, Button, Problem } from "../ui";
import { BuildShell, Restricted, viewPath } from "../components/BuildTabs";
import { useData } from "../components/DataNow";
import { SheetDrop, useSheetDrop } from "../components/SheetDrop";
import { PdfQueue, usePdfs } from "../components/PdfDrop";
import { sorted } from "../files";
import { RowsTable, type Col } from "../components/RowsTable";

/** Files chosen on another page, on their way here. */
let handed: File[] = [];

/** Takes files to Uploads, which brings them in. */
export function toUploads(files: File[]) {
  handed = files;
  navigate(viewPath("data", "uploads"));
}

/** Import: any files, as many as there are. */
export function ImportButton({ onFiles }: { onFiles: (files: File[]) => void }) {
  const chooser = useRef<HTMLInputElement>(null);
  return (
    <>
      <Button variant="primary" onClick={() => chooser.current?.click()}>{t("Import")}</Button>
      <input
        ref={chooser}
        type="file"
        hidden
        multiple
        aria-label={t("Choose files")}
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          if (files.length) onFiles(files);
        }}
      />
    </>
  );
}

type Gone = { id: number; name: string; at: string; object?: string | null; waits: boolean; run?: number | null };
type Upload = { key: string; name: string; at: string; document?: boolean; href?: string; became: string };

export function UploadsPage({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const data = useData(onSignedOut);
  const gone = useLoad<{ files: Gone[] }>(() => tool("dropped_files", { gone: true }), [], onSignedOut);
  const pdfs = usePdfs(undefined, me.kind === "person");
  const [sheets, setSheets] = useState<File[]>();
  const add = async (files: File[]) => {
    const given = await sorted(files);
    if (given.documents.length) pdfs.add(given.documents);
    if (given.sheets.length) setSheets(given.sheets);
  };
  const drop = useSheetDrop((files) => void add(files));
  // What was chosen on Sources, once.
  useEffect(() => {
    if (!handed.length) return;
    const files = handed;
    handed = [];
    void add(files);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const reload = () => {
    data.reload();
    gone.reload();
  };
  // One that's just been read is listed below, waiting in Decisions.
  const ready = pdfs.files.filter((f) => f.state === "ready").length;
  useEffect(() => {
    if (ready) gone.reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready]);

  if (data.restricted) return <Restricted needs="data" />;
  const uploads: Upload[] = [
    ...(data.found?.imports ?? []).map((f) => ({
      key: `${f.file} ${f.type}`,
      name: f.file,
      at: f.at,
      href: listHref(f.type, {}),
      became: `${formatNumber(f.records)} ${lower(f.records === 1 ? typeLabel(f.type) : typePlural(f.type))}`,
    })),
    ...(gone.data?.files ?? []).map((f) => ({
      key: `pdf ${f.id}`,
      name: f.name,
      at: f.at,
      document: true,
      href: f.object ? recordPath(f.object) : f.waits ? (f.run ? "/decisions" : `/decisions?choice=file:${f.id}`) : undefined,
      became: f.object ? typeLabel(typeOf(f.object)) : f.waits ? t("In Decisions") : "",
    })),
  ].sort((a, b) => new Date(b.at).getTime() - new Date(a.at).getTime());
  const loaded = Boolean(data.found && gone.data) || Boolean(data.problem ?? gone.problem);
  const none = loaded && !uploads.length && !pdfs.files.length && !pdfs.sending.length;

  const cols: Col<Upload>[] = [
    {
      key: "name",
      label: t("File"),
      by: (u) => u.name,
      cell: (u) => {
        const Icon = u.document ? IconFileText : IconFileSpreadsheet;
        return <><Icon size={14} aria-hidden="true" />{u.href ? <Link href={u.href} data-said>{u.name}</Link> : <span data-said>{u.name}</span>}</>;
      },
    },
    { key: "became", label: t("Became"), cell: (u) => u.became },
    { key: "at", label: t("Added"), by: (u) => u.at, cell: (u) => ago(u.at) },
  ];
  return (
    <BuildShell at="data" view="uploads" actions={<ImportButton onFiles={(files) => void add(files)} />} loaded={loaded}>
      <Problem className="mt-4">{drop.problem ?? data.problem ?? gone.problem}</Problem>
      <div className={`uploads${drop.over ? " import-over" : ""}`} {...drop.props} data-uploads={uploads.length}>
        <PdfQueue pdfs={pdfs} me={me} lists onChanged={reload} />
        {loaded ? null : <Loading as="table" n={4} />}
        {uploads.length ? <RowsTable label={t("Uploads")} fill rows={uploads} cols={cols} rowKey={(u) => u.key} rowName={(u) => u.name} attr="data-file" onOpen={(u) => { if (u.href) navigate(u.href); }} empty={null} /> : null}
        {none ? <EmptyState>{t("Drop files here.")}</EmptyState> : null}
      </div>
      {sheets ? <SheetDrop files={sheets} onClose={() => { setSheets(undefined); reload(); }} /> : null}
    </BuildShell>
  );
}
