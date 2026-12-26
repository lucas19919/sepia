// Filing on Build's Systems: where files put on a record, and documents Sepia
// makes, are filed in the firm's connected file store, and the ones that couldn't be filed, each with why and a way to
// try again. And whether the store's own files are read, so search finds what they say. Only whoever may manage sees it, since `filings` refuses anyone else, and then this shows nothing.

import { useEffect, useState } from "react";
import { IconFolder } from "@tabler/icons-react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { formatStamp, plural } from "../format";
import { t } from "../i18n";
import { Button, Switch, TextInput } from "../ui";

type Filing = { id: number; object: string; folder: string; name: string; state: string; attempts: number; problem?: string | null; next_attempt: string; path?: string | null };
type Reading = { on: boolean; read: number; waiting: number; failed: number; no_text: number };
type Filings = { store: string | null; reading?: Reading | null; folder?: string | null; types: Record<string, string>; filings: Filing[] };

/** How far reading the files has got, leaving out what there's none of. */
function readingWords(r: Reading): string {
  const said = [t("Read: {n}", { n: r.read })];
  if (r.on && r.waiting) said.push(t("still to read: {n}", { n: r.waiting }));
  if (r.no_text) said.push(t("no text found: {n}", { n: r.no_text }));
  if (r.failed) said.push(t("couldn't be read: {n}", { n: r.failed }));
  return said.join(" · ");
}

export function FilingSection({ onSignedOut }: { onSignedOut: () => void }) {
  const found = useLoad<Filings | null>(() => (tool("filings", {}) as Promise<Filings>).catch(() => null), [], onSignedOut);
  const [folder, setFolder] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const data = found.data;
  useEffect(() => setFolder(data?.folder ?? ""), [data?.folder]);

  // Nobody who may manage, or no file store and nothing ever filed: nothing to say.
  if (!data || (!data.store && !data.filings.length)) return null;
  const failed = data.filings.filter((f) => f.state === "failed");
  const waiting = data.filings.filter((f) => f.state === "waiting" || f.state === "sending");

  const act = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await fn();
      found.reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="section" aria-label={t("Filing")} data-section="filing">
      <div className="section-head">
        <h2 className="section-title">{t("Filing")}</h2>
        {failed.length ? <span className="count">{failed.length}</span> : null}
      </div>
      <div className="card rows">
        {data.reading ? (
          <div className="row" data-reading={data.reading.on ? "on" : "off"}>
            <span className="grow">
              <Switch checked={data.reading.on} disabled={busy} onChange={(on) => void act(() => tool("set_reading", { on }))} label={t("Search inside files")} />
              <span className="row-sub block">{readingWords(data.reading)}</span>
            </span>
          </div>
        ) : null}
        <form
          className="row"
          onSubmit={(e) => {
            e.preventDefault();
            void act(() => tool("set_filing", { folder, types: data.types }));
          }}
        >
          <IconFolder size={16} className="meta" aria-hidden="true" />
          <span className="grow">
            <span className="row-title">{t("Folder for each record's files")}</span>
            <span className="row-sub block">
              {t("Placeholders:")} <code>{"{title}"}</code> <code>{"{type}"}</code> <code>{"{id}"}</code>. {t("Leave empty to keep files in Sepia only.")}
            </span>
          </span>
          <TextInput className="settings-compact-select" value={folder} onChange={(e) => setFolder(e.target.value)} placeholder={"{type}/{title}"} aria-label={t("Folder for each record's files")} />
          <Button type="submit" size="s" disabled={busy || folder === (data.folder ?? "")}>{t("Save")}</Button>
        </form>
        {waiting.length ? (
          <div className="row">
            <span className="grow meta">{t("Waiting to be filed: {n}", { n: waiting.length })}</span>
          </div>
        ) : null}
        {failed.map((f) => (
          <div key={f.id} className="row align-start" data-filing={f.id}>
            <span className="grow">
              <span className="row-title" data-said>{f.name}</span>
              <span className="row-sub block">
                {t("Couldn't be filed in {folder}", { folder: f.folder })} · {plural(f.attempts, t("try"), t("tries"))}
              </span>
              {f.problem ? <span className="row-sub block problem">{f.problem}</span> : null}
            </span>
            <span className="meta">{formatStamp(f.next_attempt)}</span>
            <Button size="s" disabled={busy} onClick={() => act(() => tool("retry_filing", { id: f.id }))}>{t("Try again")}</Button>
          </div>
        ))}
      </div>
      {problem ? <p className="problem mt-2" role="alert">{problem}</p> : null}
    </section>
  );
}
