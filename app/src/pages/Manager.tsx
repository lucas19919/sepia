// A type's rows held in quarantine, for data managers: each row as it was read, and why it was held, with a way to draft
// a fix as a change. Decisions links here for a type's data problems. Sources (Connect.tsx) is where the sources are.

import { Fragment, useState, type ReactNode } from "react";
import { manager, type Me } from "../api";
import { describe, useLoad } from "../load";
import { Link, navigate } from "../router";
import { plural, recordPath, typeLabel, typePlural } from "../format";
import { Button, PageHead } from "../ui";
import { isRestricted, Restricted } from "../components/BuildTabs";
import { t } from "../i18n";

/** A read that failed: Build refusing this person is the same page as on every tab, and anything else is a problem. */
function NotLoaded({ problem, restricted }: { problem: string; restricted?: boolean }) {
  if (restricted) return <Restricted needs="data" />;
  return (
    <div className="page">
      <p className="problem" role="alert">{problem}</p>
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

export function QuarantinePage({ typeName, onSignedOut }: { me: Me; typeName: string; onSignedOut: () => void }) {
  type Rows = { rows: { id: string; reasons: string[]; row?: Record<string, unknown> | null; first_sync: number; last_sync: number }[] };
  const found = useLoad<Rows | { restricted: string }>(refusing(() => manager.quarantine(typeName) as Promise<Rows>), [typeName], onSignedOut);
  const fromLive = useFromLive();
  if (found.data && "restricted" in found.data) return <NotLoaded problem={found.data.restricted} restricted />;
  if (found.problem) return <NotLoaded problem={found.problem} />;
  const rows = found.data?.rows;
  return (
    <div className="page" data-loaded={rows ? true : undefined}>
      <PageHead
        eyebrow={<><Link href="/build">{t("Build")}</Link> <span aria-hidden="true">/</span> <Link href="/build/data">{t("Sources")}</Link></>}
        title={`${typePlural(typeName)} · ${t("Quarantine")}`}
        actions={rows && rows.length > 0 ? <Button disabled={fromLive.busy} onClick={() => fromLive.start({ fix: { type: typeName } })}>{t("Draft fix")}</Button> : undefined}
      />
      {fromLive.problem ? <p className="problem" role="alert">{fromLive.problem}</p> : null}
      {!rows ? <p className="meta">{t("Loading…")}</p> : null}
      {rows && rows.length === 0 ? <p className="soft small">{t("No quarantined rows.")}</p> : null}
      <div className="quarantine-rows">
        {rows?.map((r) => (
          <div key={r.id} className="card quarantine-card">
            <div className="quarantine-head mb-2">
              <span className="mono strong">{typeLabel(typeName)} {r.id}</span>
              {r.id.startsWith("no key") ? null : <Link className="small" href={recordPath(`${typeName}/${r.id}`)}>{t("Current record")}</Link>}
              <span className="meta push">{r.first_sync === r.last_sync ? t("Sync {n}", { n: r.first_sync }) : t("Syncs {from}–{to}", { from: r.first_sync, to: r.last_sync })}</span>
            </div>
            <ul className="problems mb-2">{r.reasons.map((reason, i) => <li key={i}><Ticked text={reason} /></li>)}</ul>
            {r.row ? (
              <div className="pairs small">
                {Object.entries(r.row).map(([k, v]) => (
                  <Fragment key={k}>
                    <div className="label mono">{k}</div>
                    <div className="mono" data-said>{rowValue(v)}</div>
                  </Fragment>
                ))}
              </div>
            ) : null}
          </div>
        ))}
      </div>
    </div>
  );
}
