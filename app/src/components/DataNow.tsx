// What data Sepia holds and how fresh it is, for whoever looks after it: each connected source with when it was last
// read, the last few files brought in, and Sync now, for Home's Data tile.

import { useEffect, useState, type ReactNode } from "react";
import { IconFileSpreadsheet, IconRefresh } from "@tabler/icons-react";
import { manager, Refused, tool } from "../api";
import { describe, useLoad, type Read } from "../load";
import { Link } from "../router";
import { ago, formatNumber, label, lower, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { listHref } from "../listquery";
import { Button } from "../ui";
import type { Sources } from "./Sources";

type Pipeline = { runs: { kind: string; finished_at?: string | null }[] };

const sourcesOf = (data: Sources | { restricted: true } | undefined) => (data && !("restricted" in data) ? data : undefined);

/** What Build and Home read of the sources, shared with `ahead.ts`. Someone who may not see them is told so. */
export const sourcesRead: Read<Sources | { restricted: true } | undefined> = {
  key: "sources",
  load: async () => {
    try {
      return (await tool("sources", {})) as Sources;
    } catch (error) {
      if (error instanceof Refused && (error.code === "not_a_data_manager" || error.code === "people_only")) return { restricted: true as const };
      throw error;
    }
  },
};
const noSources: typeof sourcesRead = { key: "no sources", load: () => Promise.resolve(undefined) };

/** The sources and how each is doing, read only when `on`. */
export function useSources(onSignedOut?: () => void, on = true) {
  const read = useLoad(on ? sourcesRead : noSources, [on], onSignedOut);
  return { found: sourcesOf(read.data), restricted: Boolean(read.data && "restricted" in read.data), problem: read.problem, known: !on || read.data !== undefined || Boolean(read.problem), reload: read.reload };
}

/** The sources and the files brought in, read again every few seconds while a sync runs, and what starts one. */
export function useData(onSignedOut?: () => void) {
  const read = useSources(onSignedOut);
  const pipeline = useLoad<Pipeline | null>({ key: "pipeline", load: () => (manager.pipeline() as Promise<Pipeline>).catch(() => null) }, [], onSignedOut);
  const [asked, setAsked] = useState(false);
  const [problem, setProblem] = useState<string>();
  const syncing = asked || (pipeline.data?.runs.some((r) => r.kind === "sync" && !r.finished_at) ?? false);
  const reload = () => {
    read.reload();
    pipeline.reload();
  };
  useEffect(() => {
    if (!syncing) return;
    const tick = window.setInterval(reload, 3000);
    return () => window.clearInterval(tick);
    // While a sync runs, both are read again until it's done.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [syncing]);
  const sync = async () => {
    setAsked(true);
    setProblem(undefined);
    try {
      await manager.sync();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setAsked(false);
      reload();
    }
  };
  return { found: read.found, restricted: read.restricted, problem: problem ?? read.problem, syncing, sync, reload };
}

/** Reads every source again. Only there once something is connected, since a file is never read twice. */
export function SyncNow({ syncing, onSync, variant }: { syncing: boolean; onSync: () => void; variant?: "ghost" }) {
  return (
    <Button size="s" variant={variant} disabled={syncing} icon={<IconRefresh size={14} aria-hidden="true" className={syncing ? "turning" : undefined} />} onClick={onSync} data-sync>
      {syncing ? t("Syncing…") : t("Sync now")}
    </Button>
  );
}

/** How many files the list shows: the rest are on Uploads. */
const FILES = 3;

/** Each source with how it's doing, then the last few files brought in, newest first. */
export function DataList({ found, empty }: { found: Sources; empty?: ReactNode }) {
  const files = found.imports ?? [];
  if (!found.sources.length && !files.length) return <>{empty ?? null}</>;
  const system = (connector: string) => found.systems?.find((s) => s.connector === connector || s.id === connector)?.name;
  return (
    <>
      {found.sources.map((s) => {
        const bad = s.state === "failed" || s.state === "no_login";
        return (
          <Link key={s.name} className="row data-row" href="/build/data" data-source={s.name}>
            <span className={`dot ${bad ? "alert" : s.last_read ? "data" : ""}`} aria-hidden="true" />
            <div className="grow row-title">{system(s.connector) && found.sources.filter((x) => x.connector === s.connector).length === 1 ? system(s.connector) : label(s.name)}</div>
            <span className="meta">{s.state === "failed" ? t("Sync failed") : s.state === "no_login" ? t("No login") : s.last_read ? ago(s.last_read) : t("Not synced yet")}</span>
          </Link>
        );
      })}
      {files.slice(0, FILES).map((f) => (
        <Link key={`${f.file} ${f.type}`} className="row data-row" href={listHref(f.type, {})} data-file={f.file}>
          <IconFileSpreadsheet size={16} className="icon" aria-hidden="true" />
          <div className="grow row-title">{f.file}</div>
          <span className="meta">{`${formatNumber(f.records)} ${lower(f.records === 1 ? typeLabel(f.type) : typePlural(f.type))} · ${ago(f.at)}`}</span>
        </Link>
      ))}
      {files.length > FILES ? <Link className="row data-row" href="/build/data?view=uploads"><span className="grow">{t("All uploads")}</span></Link> : null}
    </>
  );
}
