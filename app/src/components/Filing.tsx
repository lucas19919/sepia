// Filing on Build's Systems: where files put on a record, and documents Sepia
// makes, are filed in the firm's connected file store, and the ones that couldn't be filed, each with why and a way to
// try again. And whether the store's own files are read, so search finds what they say. Only whoever may manage sees it, since `filings` refuses anyone else, and then this shows nothing.

import { tool } from "../api";
import { useLoad } from "../load";
import { formatStamp, plural } from "../format";
import { t } from "../i18n";
import { Button } from "../ui";
import { SettingRows, useSaving, type Setting } from "./SettingTable";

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
  const saving = useSaving();
  const data = found.data;

  // Nobody who may manage, or no file store and nothing ever filed: nothing to say.
  if (!data || (!data.store && !data.filings.length)) return null;
  const waiting = data.filings.filter((f) => f.state === "waiting" || f.state === "sending").length;
  const act = async (change: () => Promise<unknown>) => {
    const why = await saving(change);
    found.reload();
    return why;
  };
  const rows: Setting[] = [
    ...(data.reading ? [{
      id: "reading",
      part: t("Filing"),
      name: t("Search inside files"),
      note: readingWords(data.reading),
      picked: {
        value: data.reading.on ? "on" : "off",
        options: [{ value: "on", label: t("On") }, { value: "off", label: t("Off") }],
        pick: (on: string) => void act(() => tool("set_reading", { on: on === "on" })),
      },
    }] : []),
    {
      id: "folder",
      part: t("Filing"),
      name: t("Folder for each record's files"),
      note: waiting ? t("Waiting to be filed: {n}", { n: waiting }) : t("Empty keeps them in Sepia only"),
      typed: [{ value: data.folder ?? "", placeholder: "{type}/{title}", save: (folder) => act(() => tool("set_filing", { folder, types: data.types })) }],
    },
    ...data.filings.filter((f) => f.state === "failed").map((f): Setting => ({
      id: `filing:${f.id}`,
      part: t("Not filed"),
      name: f.name,
      said: <span title={f.problem ?? undefined}>{f.problem ?? t("Couldn't be filed in {folder}", { folder: f.folder })}</span>,
      note: `${plural(f.attempts, t("try"), t("tries"))} · ${formatStamp(f.next_attempt)}`,
      end: <Button size="s" variant="ghost" onClick={() => void act(() => tool("retry_filing", { id: f.id }))}>{t("Try again")}</Button>,
    })),
  ];
  return (
    <section className="ui-section" aria-label={t("Filing")} data-section="filing">
      <SettingRows label={t("Filing")} settings={rows} note={t("State")} />
    </section>
  );
}
