// What's known about a change, beside what it changes, and what has been done to it so far.

import type { Me } from "../api";
import { formatNumber, formatStamp, lower, plural, typePlural } from "../format";
import { t } from "../i18n";
import { Block, FactLine } from "../components/RecordParts";
import { type Change, who, Capital } from "./ChangeShared";
import { startedBy } from "./ChangeParts";

/** Where a change came from and who started it. */
export function originOf(me: Me, c: Change): string {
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

const rows = (n?: number | null) => (n != null ? plural(n, t("row"), t("rows")) : t("Rows"));

/** The problem in the data that a fix was started for. */
function problemOf(c: Change): string | undefined {
  if (c.kind !== "fix" || !c.problem) return undefined;
  if (c.problem.sync_stopped) return t("Last sync failed.");
  return c.problem.type
    ? t("{rows} of {types} didn't fit.", { rows: rows(c.problem.rows), types: lower(typePlural(c.problem.type)) })
    : t("{rows} didn't fit.", { rows: rows(c.problem.rows) });
}

const changePath = (name: string) => `/build/changes/${encodeURIComponent(name)}`;

export function ChangeFacts({ me, c }: { me: Me; c: Change }) {
  const sampled = c.kind === "new" || c.kind === "grow" || c.kind === "fix";
  // The first thing asked for is mostly the title already.
  const asked = c.described?.split("\n").filter((line) => line !== c.title).join("\n");
  const problem = problemOf(c);
  const tried = c.tried && !c.tried.loaded_when_live ? c.tried : undefined;
  return (
    <Block title={t("Details")} data-said data-details="">
      {asked ? <p className="block-text change-said">{asked}</p> : null}
      {c.drafted.summary ? <p className="block-text">{c.drafted.summary}</p> : c.drafted.for_everything ? <p className="block-text soft">{t("Only someone who can see everything can read the summary.")}</p> : null}
      {problem ? <FactLine name={t("Problem")} href={c.how === "problem" ? "/decisions/check/data" : undefined}>{problem}</FactLine> : null}
      {c.problem?.reasons?.map((why) => <FactLine key={why.reason} name={rows(why.rows)}>{why.reason}</FactLine>)}
      {c.kind === "rollback" ? <FactLine name={t("Restores")}>v{c.rolls_back_to}</FactLine> : null}
      {c.reason ? <FactLine name={t("Reason")}>{c.reason}</FactLine> : null}
      {c.kind !== "rollback" && c.starts_from.number ? <FactLine name={t("Based on")}>v{c.starts_from.number}</FactLine> : null}
      {c.drafted.at ? <FactLine name={t("Drafted")}>{formatStamp(c.drafted.at)}</FactLine> : null}
      {sampled && c.drafted.at ? (
        <FactLine name={t("The AI saw")}>
          {c.drafted.values_allowed_by ? t("Sample values, allowed by {who}", { who: who(me, c.drafted.values_allowed_by) }) : c.drafted.saw_values ? t("Sample values") : t("Names only, no values")}
        </FactLine>
      ) : null}
      {tried?.quarantine_total ? <FactLine name={t("Left out")}>{rows(tried.quarantine_total)}</FactLine> : null}
      {c.to_review && !c.published ? <FactLine name={t("Approved")}>{t("{n} of {all}", { n: formatNumber(c.reviewed), all: formatNumber(c.to_review) })}</FactLine> : null}
      {c.published ? <FactLine name={t("Published")}>v{c.published.number} · {formatStamp(c.published.at)}</FactLine> : null}
      {c.rollback_waiting ? <FactLine name={t("Rollback")} href={changePath(c.rollback_waiting)}>{t("Waiting for review")}</FactLine> : null}
      {c.rolled_back?.change ? <FactLine name={t("Rollback")} href={changePath(c.rolled_back.change)}>v{c.rolled_back.number}</FactLine> : null}
    </Block>
  );
}

/** What has been done to it, newest first, as a record's activity is. */
export function ChangeHistory({ me, c }: { me: Me; c: Change }) {
  // Parts approved in one go are one line of it.
  const lines: { at: string; who?: string | null; what: string; approved?: number }[] = [];
  for (const h of [...c.history].reverse().sort((a, b) => b.at.localeCompare(a.at))) {
    const before = lines.at(-1);
    const approved = h.what.startsWith("approved ") ? 1 : undefined;
    if (approved && before?.approved && before.who === h.who && before.at.slice(0, 16) === h.at.slice(0, 16)) before.approved += 1;
    else lines.push({ ...h, approved });
  }
  if (!lines.length) return null;
  return (
    <Block title={t("History")} className="record-activity">
      <ul className="activity">
        {lines.map((h) => (
          <li key={`${h.at} ${h.what}`}>
            <span className={`dot ${h.who === "sepia" || !h.who ? "agent" : "person"}`} aria-hidden="true" />
            <span className="activity-what"><Capital text={`${h.who === me.id ? t("You") : who(me, h.who)} ${(h.approved ?? 0) > 1 ? t("approved {n} parts", { n: h.approved! }) : h.what}.`} /></span>
            <span className="when">{formatStamp(h.at)}</span>
          </li>
        ))}
      </ul>
    </Block>
  );
}
