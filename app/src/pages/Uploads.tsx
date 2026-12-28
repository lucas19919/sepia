// Uploads, in Build's Data: every file brought in by hand. PDFs being read or that couldn't be come first, then each spreadsheet
// and PDF that's in, newest first, with what it became. Files are chosen from Import or dropped anywhere on the page.
// Sources has the same Import, and brings what's chosen there here. The spreadsheets are for whoever looks after the
// data; the PDFs are the reader's own (`dropped_files`).

import { useEffect, useRef, useState } from "react";
import { IconChevronDown, IconFileSpreadsheet, IconFileText, IconFileTypePdf } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { Loading } from "../components/Loading";
import { useLoad } from "../load";
import { Link, navigate } from "../router";
import { ago, formatNumber, lower, recordPath, typeLabel, typePlural, typeOf } from "../format";
import { t } from "../i18n";
import { listHref } from "../listquery";
import { Button, Menu, Problem } from "../ui";
import { BuildShell, Restricted, viewPath } from "../components/BuildTabs";
import { useData } from "../components/DataNow";
import { SHEETS, SheetDrop, useSheetDrop } from "../components/SheetDrop";
import { PDFS, PdfQueue, sorted, usePdfs } from "../components/PdfDrop";

/** Files chosen on another page, on their way here. */
let handed: File[] = [];

/** Takes files to Uploads, which brings them in. */
export function toUploads(files: File[]) {
  handed = files;
  navigate(viewPath("data", "uploads"));
}

/** Import: a spreadsheet or PDFs, as many as there are. */
export function ImportMenu({ onFiles }: { onFiles: (files: File[]) => void }) {
  const sheets = useRef<HTMLInputElement>(null);
  const pdfs = useRef<HTMLInputElement>(null);
  const chooser = (ref: typeof sheets, accept: string, name: string) => (
    <input
      ref={ref}
      type="file"
      hidden
      multiple
      accept={accept}
      aria-label={name}
      onChange={(e) => {
        const files = Array.from(e.target.files ?? []);
        e.target.value = "";
        if (files.length) onFiles(files);
      }}
    />
  );
  return (
    <>
      <Menu
        label={t("Import")}
        trigger={<Button>{t("Import")}<IconChevronDown size={16} aria-hidden="true" /></Button>}
        items={[
          { label: t("Spreadsheet (CSV, Excel)"), icon: <IconFileSpreadsheet size={16} aria-hidden="true" />, onSelect: () => sheets.current?.click() },
          { label: t("PDFs"), icon: <IconFileTypePdf size={16} aria-hidden="true" />, onSelect: () => pdfs.current?.click() },
        ]}
      />
      {chooser(sheets, SHEETS, t("Spreadsheet (CSV, Excel)"))}
      {chooser(pdfs, PDFS, t("PDFs"))}
    </>
  );
}

type Gone = { id: number; name: string; at: string; object?: string | null; waits: boolean; run?: number | null };
type Upload = { key: string; name: string; at: string; pdf?: boolean; href?: string; became: string };

export function UploadsPage({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const data = useData(onSignedOut);
  const gone = useLoad<{ files: Gone[] }>(() => tool("dropped_files", { gone: true }), [], onSignedOut);
  const pdfs = usePdfs(undefined, me.kind === "person");
  const [sheets, setSheets] = useState<File[]>();
  const add = (files: File[]) => {
    const given = sorted(files);
    if (given.pdfs.length) pdfs.add(given.pdfs);
    if (given.sheets.length) setSheets(given.sheets);
  };
  const drop = useSheetDrop(add);
  // What was chosen on Sources, once.
  useEffect(() => {
    if (!handed.length) return;
    const files = handed;
    handed = [];
    add(files);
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
      pdf: true,
      href: f.object ? recordPath(f.object) : f.waits ? (f.run ? "/decisions" : `/decisions?choice=file:${f.id}`) : undefined,
      became: f.object ? typeLabel(typeOf(f.object)) : f.waits ? t("In Decisions") : "",
    })),
  ].sort((a, b) => new Date(b.at).getTime() - new Date(a.at).getTime());
  const loaded = Boolean(data.found && gone.data) || Boolean(data.problem ?? gone.problem);
  const none = loaded && !uploads.length && !pdfs.files.length && !pdfs.sending.length;

  return (
    <BuildShell at="data" view="uploads" actions={<ImportMenu onFiles={add} />} loaded={loaded}>
      {data.problem ?? gone.problem ? <Problem className="mt-4">{data.problem ?? gone.problem}</Problem> : null}
      <div className={`uploads${drop.over ? " import-over" : ""}`} {...drop.props} data-uploads={uploads.length}>
        <PdfQueue pdfs={pdfs} me={me} lists onChanged={reload} />
        {loaded ? null : <Loading as="lines" n={4} card />}
        {uploads.length ? (
          <section className="card rows" aria-label={t("Uploads")}>
            {uploads.map((u) => {
              const Icon = u.pdf ? IconFileText : IconFileSpreadsheet;
              const inside = (
                <>
                  <Icon size={16} className="icon" aria-hidden="true" />
                  <span className="grow row-title truncate" data-said>{u.name}</span>
                  <span className="meta truncate">{u.became}</span>
                  <span className="meta upload-when">{ago(u.at)}</span>
                </>
              );
              return u.href ? <Link key={u.key} className="row data-row" href={u.href} data-file={u.name}>{inside}</Link> : <div key={u.key} className="row data-row" data-file={u.name}>{inside}</div>;
            })}
          </section>
        ) : null}
        {none ? <p className="dropzone uploads-none">{t("Drop spreadsheets or PDFs here.")}</p> : null}
      </div>
      {sheets ? <SheetDrop files={sheets} onClose={() => { setSheets(undefined); reload(); }} /> : null}
    </BuildShell>
  );
}
