// Everything else about a change: what was asked for, the draft's own words, its trial, what it touches and its history.

import type { Me } from "../api";
import { formatNumber, formatStamp, lower, plural, typePlural } from "../format";
import { Link } from "../router";
import { Button } from "../ui";
import { t } from "../i18n";
import { type Change, who, Capital } from "./ChangeShared";
import { startedBy, Steps } from "./ChangeParts";
import { WhatItTouches } from "./ChangeTouches";

function originOf(me: Me, c: Change): string {
  const by = startedBy(me, c);
  if (c.how === "words") return t("Described by {who}", { who: by });
  if (c.how === "gap") {
    const reports = c.gaps?.reports ? plural(c.gaps.reports, t("gap report"), t("gap reports")) : t("Gaps");
    return c.gaps?.reporters.length
      ? t("{reports} from {reporters}, started by {who}", { reports, reporters: c.gaps.reporters.join(", "), who: by })
      : t("{reports}, started by {who}", { reports, who: by });
  }
  if (c.how === "problem") return t("Data issue");
  if (c.how === "rollback") return t("Rollback by {who}", { who: by });
  if (c.how === "watch") return t("Watch by {who}", { who: by });
  if (c.how === "types") return t("Types Sepia keeps, by {who}", { who: by });
  if (c.how === "app") return t("From Build's Apps, by {who}", { who: by });
  return t("Added {sources}", { sources: c.added_sources.length ? c.added_sources.map((s) => `${s.name} (${s.connector})`).join(", ") : t("source") });
}

export function ChangeDetails({ me, c, busy, onAbandon }: { me: Me; c: Change; busy: boolean; onAbandon: () => void }) {
  const changed = c.parts.filter((p) => p.change !== "unchanged");
  const sampled = c.kind === "new" || c.kind === "grow" || c.kind === "fix";
  const rows = (n?: number | null) => (n != null ? plural(n, t("row"), t("rows")) : t("Rows"));
  return (
    <div className="change-details" data-details>
      <Steps me={me} c={c} />

      <section className="section" aria-label={t("Origin")}>
        <div className="section-head"><h2 className="section-title">{t("Origin")}</h2></div>
        {c.described ? <p className="said change-said">{c.described}</p> : null}
        {c.kind === "fix" && c.problem ? (
          <p className="said">
            {c.problem.sync_stopped
              ? t("Last sync failed.")
              : c.problem.type
                ? t("{rows} of {types} quarantined.", { rows: rows(c.problem.rows), types: lower(typePlural(c.problem.type)) })
                : t("{rows} quarantined.", { rows: rows(c.problem.rows) })}
          </p>
        ) : null}
        {c.problem?.reasons?.length ? <ul className="bullets guesses">{c.problem.reasons.map((r, i) => <li key={i}>{r.reason} · {rows(r.rows)}</li>)}</ul> : null}
        {c.kind === "rollback" ? <p className="said">{t("Restores v{n}", { n: c.rolls_back_to ?? "" })}.{c.reason ? ` “${c.reason}”` : ""}</p> : null}
        <p className="meta">
          {originOf(me, c)}
          {c.kind === "rollback" || !c.starts_from.number ? "." : ` · ${t("based on v{n}.", { n: c.starts_from.number })}`}
        </p>
        {c.how === "problem" ? <p className="meta"><Link href="/decisions/check/data">{t("Open in Decisions")}</Link></p> : null}
      </section>

      {c.drafted.summary || c.drafted.for_everything ? (
        <section className="section" aria-label={t("Draft summary")}>
          <div className="section-head">
            <h2 className="section-title">{t("Draft summary")}</h2>
            <span className="grow" />
            {sampled ? (
              <span className="kind">
                {c.drafted.values_allowed_by ? t("Sample values allowed by {who}", { who: who(me, c.drafted.values_allowed_by) }) : c.drafted.saw_values ? t("Sample values allowed") : t("Metadata only")}
              </span>
            ) : null}
          </div>
          {c.drafted.summary ? <p className="said">{c.drafted.summary}</p> : <p className="soft">{t("Summary withheld (requires full clearance).")}</p>}
        </section>
      ) : null}

      {c.tried && !c.tried.loaded_when_live ? (
        <section className="section" aria-label={t("Trial sync")}>
          <div className="section-head"><h2 className="section-title">{t("Trial sync")}</h2></div>
          <dl className="pairs">
            {changed.filter((p) => p.tried?.records != null).map((p) => (
              <div key={p.part} className="contents">
                <dt>{p.name}</dt>
                <dd><b className="num">{formatNumber(p.tried?.records ?? 0)}</b>{p.tried?.quarantined ? <span className="meta"> · {t("{n} quarantined", { n: formatNumber(p.tried.quarantined) })}</span> : null}</dd>
              </div>
            ))}
            {c.tried.quarantine_total != null ? (
              <>
                <dt>{t("Quarantined")}</dt>
                <dd><b className="num">{formatNumber(c.tried.quarantine_total)}</b></dd>
              </>
            ) : null}
          </dl>
          {c.tried.at ? <p className="meta">{t("Tested {when}.", { when: formatStamp(c.tried.at) })}</p> : null}
        </section>
      ) : null}

      <WhatItTouches me={me} c={c} />

      <section className="section" aria-label={t("History")}>
        <div className="section-head"><h2 className="section-title">{t("History")}</h2></div>
        <ol className="timeline">
          {c.history.map((h, i) => (
            <li key={i}>
              <span className={`dot ${h.who === "sepia" || !h.who ? "agent" : "person"}`} />
              <span><Capital text={`${who(me, h.who)} ${h.what}.`} /></span>
              <span className="when">{formatStamp(h.at)}</span>
            </li>
          ))}
        </ol>
        {c.rollback_waiting ? <p className="meta">{t("Rollback pending:")} <Link href={`/build/changes/${encodeURIComponent(c.rollback_waiting)}`}>{t("Open")}</Link></p> : null}
        {c.rolled_back?.change ? <p className="meta"><Link href={`/build/changes/${encodeURIComponent(c.rolled_back.change)}`}>{t("View rollback")}</Link></p> : null}
      </section>
      {!c.published && c.state !== "abandoned" && !c.working ? <div className="btn-row mt-6"><Button variant="ghost" disabled={busy} onClick={onAbandon}>{t("Abandon")}</Button></div> : null}
    </div>
  );
}
