// A type's rows held in quarantine, for data managers: each row as it was read, and why it was held, with a way to draft
// a fix as a change. Decisions links here for a type's data problems. Sources (Connect.tsx) is where the sources are.

import { useState, type ReactNode } from "react";
import { isRestricted, manager } from "../api";
import { describe, useLoad } from "../load";
import { Link, navigate } from "../router";
import { plural, recordPath, typeLabel, typePlural } from "../format";
import { Button, PageHead, Problem } from "../ui";
import { Restricted } from "../components/BuildTabs";
import { t } from "../i18n";
import { Loading } from "../components/Loading";
import { FactLine } from "../components/RecordParts";
import { RowsTable, type Col } from "../components/RowsTable";
import { SideSheet } from "../components/SideSheet";

/** A read that failed: Build refusing this person is the same page as on every tab, and anything else is a problem. */
function NotLoaded({ problem, restricted }: { problem: string; restricted?: boolean }) {
  if (restricted) return <Restricted needs="data" />;
  return (
    <div className="page">
      <Problem>{problem}</Problem>
    </div>
  );
}

/** A manager read that remembers whether Build refused the person. */
function refusing<T>(load: () => Promise<T>): () => Promise<T | { restricted: string }> {
  return () => load().catch((error) => {
    if (isRestricted(error)) return { restricted: describe(error) };
    throw error;
  });
}

/** Text Sepia wrote, with the names it quotes in `backticks` set as code. */
function Ticked({ text }: { text: string }) {
  return <>{text.split(/(`[^`]+`)/).map((piece, i) => (piece.startsWith("`") && piece.endsWith("`") && piece.length > 1 ? <code key={i}>{piece.slice(1, -1)}</code> : piece))}</>;
}

type FromLive = Parameters<typeof manager.fromLive>[0];

/** Starts a draft from the live model and goes to it. */
function useFromLive() {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const start = async (body: FromLive) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const started = (await manager.fromLive(body)) as { name: string };
      navigate(`/build/changes/${started.name}`);
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
    }
  };
  return { start, busy, problem };
}

/** Safe, readable display for a quarantined row's field value (no raw JSON dumps or [object Object]). */
function rowValue(v: unknown): ReactNode {
  if (v === null || v === undefined) return <span className="meta">{t("empty")}</span>;
  if (typeof v === "string") return v === "" ? <span className="meta">{t("empty")}</span> : v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  if (Array.isArray(v)) {
    if (v.length === 0) return <span className="meta">{t("empty")}</span>;
    if (v.every((item) => item === null || typeof item !== "object")) {
      return v.map((item) => (item === null ? t("empty") : String(item))).join(", ");
    }
    return plural(v.length, t("item"), t("items"));
  }
  if (typeof v === "object") {
    const obj = v as Record<string, unknown>;
    if ("untrusted_text" in obj) return rowValue(obj.untrusted_text);
    if ("amount" in obj && "currency" in obj) return `${obj.amount} ${obj.currency}`;
    const entries = Object.entries(obj);
    if (entries.length === 0) return <span className="meta">{t("empty")}</span>;
    const shown = entries
      .slice(0, 4)
      .map(([k, val]) => `${k}: ${val === null || val === undefined ? t("empty") : typeof val === "object" ? "…" : String(val)}`)
      .join(", ");
    return entries.length > 4 ? `${shown}, ${t("+{n} more", { n: entries.length - 4 })}` : shown;
  }
  return String(v);
}

type Held = { id: string; reasons: string[]; row?: Record<string, unknown> | null; first_sync: number; last_sync: number };

export function QuarantinePage({ typeName, onSignedOut }: { typeName: string; onSignedOut: () => void }) {
  type Rows = { rows: Held[] };
  const found = useLoad<Rows | { restricted: string }>(refusing(() => manager.quarantine(typeName) as Promise<Rows>), [typeName], onSignedOut);
  const fromLive = useFromLive();
  const [at, setAt] = useState<string>();
  if (found.data && "restricted" in found.data) return <NotLoaded problem={found.data.restricted} restricted />;
  if (found.problem) return <NotLoaded problem={found.problem} />;
  const rows = found.data?.rows;
  const open = rows?.find((r) => r.id === at);
  const syncs = (r: Held) => (r.first_sync === r.last_sync ? t("Sync {n}", { n: r.first_sync }) : t("Syncs {from}–{to}", { from: r.first_sync, to: r.last_sync }));
  const cols: Col<Held>[] = [
    { key: "id", label: typeLabel(typeName), by: (r) => r.id, cell: (r) => <span data-said>{r.id}</span> },
    { key: "why", label: t("Problem"), said: true, cell: (r) => <span title={r.reasons.join("\n")}><Ticked text={r.reasons[0] ?? ""} />{r.reasons.length > 1 ? ` · ${t("+{n} more", { n: r.reasons.length - 1 })}` : null}</span> },
    { key: "sync", label: t("Held since"), by: (r) => r.first_sync, cell: syncs },
  ];
  return (
    <div className="page list-page" data-loaded={rows ? true : undefined}>
      <PageHead
        title={`${typePlural(typeName)} · ${t("Rows that didn't fit")}`}
        actions={rows && rows.length > 0 ? <Button disabled={fromLive.busy} onClick={() => fromLive.start({ fix: { type: typeName } })}>{t("Draft fix")}</Button> : undefined}
      />
      <Problem>{fromLive.problem}</Problem>
      {rows ? <RowsTable label={t("Rows that didn't fit")} fill rows={rows} cols={cols} rowKey={(r) => r.id} rowName={(r) => r.id} attr="data-held" open={at} onOpen={(r) => setAt(r.id)} empty={t("Every row fits.")} /> : <Loading as="table" />}
      {open ? (
        <SideSheet
          title={`${typeLabel(typeName)} ${open.id}`}
          sub={syncs(open)}
          onClose={() => setAt(undefined)}
          foot={open.id.startsWith("no key") ? undefined : <Link className="btn" href={recordPath(`${typeName}/${open.id}`)}>{t("Current record")}</Link>}
        >
          <ul className="bullets problems mb-4">{open.reasons.map((reason) => <li key={reason}><Ticked text={reason} /></li>)}</ul>
          {open.row ? <div className="card facts">{Object.entries(open.row).map(([name, v]) => <FactLine key={name} name={name}><span data-said>{rowValue(v)}</span></FactLine>)}</div> : null}
        </SideSheet>
      ) : null}
    </div>
  );
}
