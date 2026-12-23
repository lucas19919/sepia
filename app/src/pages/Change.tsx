// Change requests: onboarding, growing and fixing the model as one flow, ending in one review in plain words. A
// change is described in words, started from a problem in the data manager's Decisions, or started by adding a
// source. Sepia drafts it from the live model, it's tried on the real data, and it's shown part by part as a plain
// diff, as written, and on the map. It's reviewed part by part, published as a new version, and can be rolled back to
// the version before, and the store follows.
//
// Everything here comes from the `changes` and `change` tools, read at the reader's own clearance: a part they can't
// read isn't shown or counted, and a change all of whose parts are above them isn't listed. The steps go through the
// manager, which approves only parts the person may read.

import { useEffect, useState, type FormEvent } from "react";
import { IconMessage, IconAlertTriangle } from "@tabler/icons-react";
import { manager, type Me } from "../api";
import { clearLoadCache, describe } from "../load";
import { Link, navigate } from "../router";
import { formatNumber, formatStamp, levelName, plural, typePlural } from "../format";
import { Button, Dialog, Field, Segmented, TextArea } from "../ui";
import { Restricted } from "../components/BuildTabs";
import { appsChanged } from "../apps";
import { t } from "../i18n";
import { type Part, type Change, TOOL_CACHE, useTool, who, Capital } from "./ChangeShared";
import { startedBy, WritesToReview, Steps, PartCard, ChangeMap } from "./ChangeParts";
import { formatGuess, WhatItTouches, DraftIt } from "./ChangeTouches";

export function ChangePage({ me, name, onSignedOut }: { me: Me; name: string; onSignedOut: () => void }) {
  const found = useTool<Change>("change", { name }, name, onSignedOut);
  const [language, setLanguage] = useState<"plain" | "language">("plain");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [said, setSaid] = useState<string>();
  const [notes, setNotes] = useState("");
  const [asking, setAsking] = useState(false);
  const [rolling, setRolling] = useState(false);
  const [why, setWhy] = useState("");
  const c = found.data;
  const working = Boolean(c?.working);
  useEffect(() => {
    if (!working) return;
    const tick = window.setInterval(found.reload, 3000);
    return () => window.clearInterval(tick);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [working]);
  if (found.refused === "not_a_model_manager") return <Restricted needs="model" />;
  if (!c) return <div className="page">{found.problem ? <p className="problem" role="alert">{found.problem}</p> : <p className="soft" aria-busy="true">{t("Loading…")}</p>}</div>;

  const approveWrites = async (pack: string, operations: string[]) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await manager.reviewWrites(pack, operations);
      setSaid(t("Its writes are approved."));
      found.reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const act = async (body: Record<string, unknown>, done?: string) => {
    setBusy(true);
    setProblem(undefined);
    setSaid(undefined);
    try {
      await manager.step(name, body);
      if (done) setSaid(done);
      if (body.do === "publish") {
        clearLoadCache();
        TOOL_CACHE.clear();
        appsChanged();
        window.dispatchEvent(new Event("sepia:model-changed"));
      } else if (c.kind === "app") {
        appsChanged();
      }
      found.reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const rollBack = async () => {
    if (!c.roll_back) return;
    setBusy(true);
    setProblem(undefined);
    try {
      const started = (await manager.fromLive({ roll_back: c.roll_back.to, reason: why.trim() || undefined })) as { name: string; published?: { release?: number; error?: string } | null };
      setRolling(false);
      if (started.published && !started.published.error) {
        clearLoadCache();
        TOOL_CACHE.clear();
        appsChanged();
        window.dispatchEvent(new Event("sepia:model-changed"));
        setSaid(t("Rolled back to v{to} (published as v{release}).", { to: c.roll_back.to, release: String(started.published.release) }));
        found.reload();
      } else {
        navigate(`/build/changes/${encodeURIComponent(started.name)}`);
      }
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  const changed = c.parts.filter((p) => p.change !== "unchanged");
  const kept = c.parts.filter((p) => p.change === "unchanged");
  const unreviewed = changed.filter((p) => p.change !== "removed" && p.review.state !== "approved");
  const widening = unreviewed.filter((p) => p.widens);
  const drafted = c.state === "drafted" && !c.published;
  const immediate = c.kind === "add" || c.kind === "app" || c.kind === "watch";
  const showSampleBadge = !immediate && c.kind !== "rollback";
  // Group action parts under their parent type card when that type is also in `changed`.
  const changedTypeNames = new Set(changed.filter((p) => p.kind === "type" && p.type).map((p) => p.type!));
  const actionsByType = new Map<string, Part[]>();
  const topLevelParts: Part[] = [];
  for (const p of changed) {
    if (p.kind === "action" && p.type && changedTypeNames.has(p.type)) {
      const list = actionsByType.get(p.type) ?? [];
      list.push(p);
      actionsByType.set(p.type, list);
    } else {
      topLevelParts.push(p);
    }
  }
  const countKinds = (kind: "type" | "action", change: Part["change"]) => changed.filter((p) => p.kind === kind && p.change === change).length;
  const impactBadges: { mark: string; cls: string; text: string }[] = [];
  const pushImpact = (n: number, mark: string, cls: string, one: string, many: string) => {
    if (n > 0) impactBadges.push({ mark, cls, text: plural(n, one, many) });
  };
  pushImpact(countKinds("type", "new"), "+", "add", t("type added"), t("types added"));
  pushImpact(countKinds("type", "changed"), "~", "chg", t("type changed"), t("types changed"));
  pushImpact(countKinds("type", "removed"), "−", "del", t("type removed"), t("types removed"));
  pushImpact(countKinds("action", "new"), "+", "add", t("action added"), t("actions added"));
  pushImpact(countKinds("action", "changed"), "~", "chg", t("action changed"), t("actions changed"));
  pushImpact(countKinds("action", "removed"), "−", "del", t("action removed"), t("actions removed"));
  const canDraft = !working && !c.published && c.kind !== "rollback" && c.kind !== "watch" && c.kind !== "add" && c.kind !== "app" && ["profiled", "changes_requested"].includes(c.state);
  const by = startedBy(me, c);
  const gapReports = c.gaps?.reports ? plural(c.gaps.reports, t("gap report"), t("gap reports")) : t("Gaps");
  const origin =
    c.how === "words"
      ? t("Described by {who}", { who: by })
      : c.how === "gap"
        ? c.gaps?.reporters.length
          ? t("{reports} from {reporters}, started by {who}", { reports: gapReports, reporters: c.gaps.reporters.join(", "), who: by })
          : t("{reports}, started by {who}", { reports: gapReports, who: by })
        : c.how === "problem"
          ? t("Data issue")
          : c.how === "rollback"
            ? t("Rollback by {who}", { who: by })
            : c.how === "watch"
              ? t("Watch by {who}", { who: by })
              : c.how === "types"
                ? t("Types Sepia keeps, by {who}", { who: by })
                : c.how === "app"
                  ? t("From Build's Apps, by {who}", { who: by })
                : t("Added {sources}", { sources: c.added_sources.length ? c.added_sources.map((s) => `${s.name} (${s.connector})`).join(", ") : t("source") });
  const reviewState = c.published ? (c.rolled_back ? t("Rolled back (v{n})", { n: c.rolled_back.number }) : c.published.live ? t("Live (v{n})", { n: c.published.number }) : t("Published (v{n}, pending sync)", { n: c.published.number })) : c.state === "abandoned" ? t("Abandoned") : drafted ? t("In review") : c.working?.step === "profile" ? t("Inspecting sources") : working ? t("Drafting") : c.state === "changes_requested" ? t("Changes requested") : t("Not drafted");

  return (
    <div className="page" data-loaded>
      <div className="eyebrow">
        <Link href="/build">{t("Build")}</Link>
        <span aria-hidden="true">/</span>
        <Link href="/build/changes">{t("Changes")}</Link>
      </div>
      <div className="change-head">
        <h1 className="title">{c.title}</h1>
        <span className={`kind${drafted ? " decide" : ""}`}>{reviewState}</span>
      </div>
      {c.described && c.described !== c.title ? <p className="lead said change-said">{c.described.startsWith(`${c.title}\n`) ? c.described.slice(c.title.length).trim() : c.described}</p> : null}
      {c.kind === "fix" && c.problem ? (
        <p className="lead said">
          {c.problem.sync_stopped
            ? t("Last sync failed.")
            : c.problem.type
              ? t("{rows} of {types} quarantined.", { rows: c.problem.rows != null ? plural(c.problem.rows, t("row"), t("rows")) : t("Rows"), types: typePlural(c.problem.type).toLowerCase() })
              : t("{rows} quarantined.", { rows: c.problem.rows != null ? plural(c.problem.rows, t("row"), t("rows")) : t("Rows") })}
        </p>
      ) : null}
      {c.kind === "rollback" ? <p className="lead said">{t("Restores v{n}", { n: c.rolls_back_to ?? "" })}.{c.reason ? ` “${c.reason}”` : ""}</p> : null}
      <Steps me={me} c={c} />

      {working && c.working ? (
        <div className="decision neutral change-notice" role="status">
          <span className="spinner" aria-hidden="true" />
          <span>{c.working.step === "profile" ? t("Inspecting sources…") : t("Drafting from live model…")}</span>
        </div>
      ) : null}
      {c.failed ? (
        <div className="decision unknown change-notice" role="alert">
          <IconAlertTriangle size={16} aria-hidden="true" color="var(--alert)" />
          <div>
            {c.failed.step === "profile" ? t("Source inspection failed.") : t("Drafting failed.")}
            {c.failed.said?.map((s, i) => <p key={i} className="meta">{s.message}{s.fix ? ` ${s.fix}` : ""}</p>)}
          </div>
        </div>
      ) : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {said ? <p className="soft" role="status">{said}</p> : null}

      <div className="fold-box">
        <div className="with-aside mt-6">
          <div>
            {c.drafted.summary || c.drafted.for_everything ? (
              <section className="section" aria-label={t("Draft summary")}>
                <div className="section-head">
                  <h2 className="section-title">{t("Draft summary")}</h2>
                  <span className="count">{c.starts_from.number ? t("from v{n}", { n: c.starts_from.number }) : t("from live model")}</span>
                  <span className="grow" />
                  {showSampleBadge ? (
                    <span className="kind">
                      {c.drafted.values_allowed_by ? t("Sample values allowed by {who}", { who: who(me, c.drafted.values_allowed_by) }) : c.drafted.saw_values ? t("Sample values allowed") : t("Metadata only")}
                    </span>
                  ) : null}
                </div>
                {c.drafted.summary ? <p className="said">{c.drafted.summary}</p> : <p className="soft">{t("Summary withheld (requires full clearance).")}</p>}
                {c.drafted.guesses && c.drafted.guesses.length > 0 ? (
                  <>
                    <h3 className="h3">{t("Assumptions")}</h3>
                    <ul className="guesses">{c.drafted.guesses.map((g, i) => <li key={i}>{formatGuess(g)}</li>)}</ul>
                  </>
                ) : null}
              </section>
            ) : null}
  
            {canDraft ? <DraftIt c={c} busy={busy} act={act} /> : null}
            {c.compiles === false && !working ? <p className="problem" role="alert">{t("Draft has validation errors. Redraft or request changes.")}</p> : null}
  
            {changed.length > 0 ? (
              <section className="section" aria-label={t("Model changes")}>
                <div className="section-head">
                  <h2 className="section-title">{t("Model changes")}</h2>
                  {c.to_review > 0 ? <span className="count">{t("{done}/{total} reviewed", { done: c.reviewed, total: c.to_review })}</span> : null}
                  <span className="grow" />
                  <Segmented aria-label={t("View mode")} value={language} onChange={setLanguage} options={[{ value: "plain", label: t("Summary") }, { value: "language", label: t("Code") }]} size="s" />
                </div>
                {impactBadges.length > 0 ? (
                  <div className="change-impact" aria-label={t("Change summary")}>
                    {impactBadges.map((b, i) => (
                      <span key={i} className={`change-impact-pill ${b.cls}`}>
                        <span className="mono">{b.mark}</span>
                        <span>{b.text}</span>
                      </span>
                    ))}
                  </div>
                ) : null}
                <div className="change-parts">
                  {topLevelParts.map((p) => (
                    <PartCard
                      key={p.part}
                      me={me}
                      part={p}
                      nestedActions={p.kind === "type" && p.type ? (actionsByType.get(p.type) ?? []) : []}
                      language={language === "language"}
                      can={drafted}
                      busy={busy}
                      onApprove={(target) => act({ do: "approve", parts: [target.part] }, t("Approved {name}.", { name: target.name.toLowerCase() }))}
                    />
                  ))}
                </div>
                {kept.length > 0 ? <p className="meta">{t("Unchanged: {names}.", { names: kept.map((p) => p.name.toLowerCase()).join(", ") })}</p> : null}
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
                {c.tried.quarantine && c.tried.quarantine.length > 0 ? (
                  <ul className="guesses">{c.tried.quarantine.slice(0, 8).map((q, i) => <li key={i}>{typePlural(q.type)}: {q.reason} · {plural(q.rows, t("row"), t("rows"))}</li>)}</ul>
                ) : null}
                {c.tried.at ? <p className="meta">{t("Tested {when}.", { when: formatStamp(c.tried.at) })}</p> : null}
              </section>
            ) : null}
  
            <WhatItTouches me={me} c={c} />
  
            <ChangeMap me={me} c={c} />
  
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
            </section>
          </div>
  
          <aside className="change-side">
            {drafted ? (
              <div className="card change-box" data-box="review">
                <div className="box-title">{c.touches?.above ? t("Blocked by clearance") : unreviewed.length === 0 ? t("Ready to publish") : widening.length > 0 ? t("Review access changes") : t("Pending review")}</div>
                <p className="meta">
                  {c.to_review === 0
                    ? t("No new or widened parts require approval.")
                    : unreviewed.length === 0
                      ? t("All {total} parts approved.", { total: c.to_review })
                      : widening.length > 0
                        ? t("{done}/{total} reviewed. Parts widening access require review before publishing.", { done: c.reviewed, total: c.to_review })
                        : t("{done}/{total} reviewed. Unreviewed parts publish at {level}.", { done: c.reviewed, total: c.to_review, level: levelName(c.top) })}{" "}
                  {immediate ? t("Takes effect immediately when published.") : t("Applies on next sync.")}
                </p>
                {c.installs_pack && c.writes_to_review?.length ? (
                  <WritesToReview pack={c.installs_pack} writes={c.writes_to_review} busy={busy} onApprove={() => void approveWrites(c.installs_pack!, c.writes_to_review!)} />
                ) : null}
                <div className="btn-row">
                  {unreviewed.length > 0 && !c.touches?.above ? (
                    <Button disabled={busy} onClick={() => act({ do: "approve" }, t("Approved all parts."))}>
                      {t("Approve all ({n})", { n: unreviewed.length })}
                    </Button>
                  ) : null}
                  <Button variant="primary" disabled={busy || widening.length > 0 || Boolean(c.touches?.above) || Boolean(c.writes_to_review?.length)} onClick={() => act({ do: "publish" }, immediate ? t("Published. Its types are ready to use now.") : t("Published. Applies on next sync."))}>{t("Publish")}</Button>
                  {c.kind !== "rollback" && c.kind !== "watch" && c.kind !== "add" && c.kind !== "app" ? <Button disabled={busy} icon={<IconMessage size={14} aria-hidden="true" />} onClick={() => setAsking(true)}>{t("Request changes")}</Button> : null}
                </div>
                {asking ? (
                  <form className="ui-form" onSubmit={(e: FormEvent) => { e.preventDefault(); act({ do: "request_changes", notes }, t("Changes requested.")); setAsking(false); }}>
                    <Field label={t("Requested changes")}>
                      <TextArea rows={3} value={notes} onChange={(e) => setNotes(e.target.value)} />
                    </Field>
                    <div className="btn-row">
                      <Button type="button" onClick={() => setAsking(false)}>{t("Cancel")}</Button>
                      <Button type="submit" variant="primary" disabled={busy || !notes.trim()}>{t("Submit")}</Button>
                    </div>
                  </form>
                ) : null}
              </div>
            ) : null}
            {c.published && !c.rolled_back ? (
              <div className="card change-box" data-box="live">
                <div className="box-title">{c.published.live ? t("Live · v{n}", { n: c.published.number }) : t("Published · v{n}", { n: c.published.number })}</div>
                <p className="meta">
                  {t("By {who}", { who: who(me, c.published.by) })} · {formatStamp(c.published.at)}.{" "}
                  {c.published.store_followed_at ? t("Synced {when}.", { when: formatStamp(c.published.store_followed_at) }) : t("Applies on next sync.")}
                </p>
                {c.roll_back ? (
                  c.rollback_waiting ? (
                    <p className="meta">{t("Rollback pending:")} <Link href={`/build/changes/${encodeURIComponent(c.rollback_waiting)}`}>{t("Open")}</Link>.</p>
                  ) : (
                    <div className="btn-row"><Button disabled={busy} onClick={() => setRolling(true)}>{c.kind === "rollback" ? t("Republish v{n}", { n: c.roll_back.to }) : t("Roll back to v{n}", { n: c.roll_back.to })}</Button></div>
                  )
                ) : null}
              </div>
            ) : null}
            {c.rolled_back ? (
              <div className="card change-box" data-box="back">
                <div className="box-title">{t("Rolled back")}</div>
                <p className="meta">
                  {t("v{number} restores v{to} ({when}).", { number: c.rolled_back.number, to: c.rolled_back.to, when: formatStamp(c.rolled_back.at) })}{" "}
                  {c.rolled_back.store_followed_at ? t("Synced {when}.", { when: formatStamp(c.rolled_back.store_followed_at) }) : t("Applies on next sync.")}
                </p>
                {c.rolled_back.change ? <p className="meta"><Link href={`/build/changes/${encodeURIComponent(c.rolled_back.change)}`}>{t("View rollback")}</Link></p> : null}
              </div>
            ) : null}
            <div className="card change-box">
              <div className="box-title">{t("Origin")}</div>
              <p className="meta">
                {origin}
                {c.kind === "rollback" || !c.starts_from.number ? "." : ` · ${t("based on v{n}.", { n: c.starts_from.number })}`}
              </p>
              {c.problem?.reasons && c.problem.reasons.length > 0 ? <ul className="guesses">{c.problem.reasons.map((r, i) => <li key={i}>{r.reason} · {plural(r.rows, t("row"), t("rows"))}</li>)}</ul> : null}
              {c.how === "problem" ? <p className="meta"><Link href="/decisions?kind=data">{t("Open in Decisions")}</Link></p> : null}
              {!c.published && c.state !== "abandoned" && !working ? (
                <div className="btn-row"><Button variant="ghost" size="s" disabled={busy} onClick={() => act({ do: "abandon" }, t("Change abandoned."))}>{t("Abandon")}</Button></div>
              ) : null}
            </div>
          </aside>
        </div>
      </div>

      <Dialog
        open={rolling}
        onOpenChange={setRolling}
        title={t("Roll back to v{n}?", { n: c.roll_back?.to ?? "" })}
        description={t("Publishes v{n} as a new version. Applies on next sync.", { n: c.roll_back?.to ?? "" })}
        footer={<><Button onClick={() => setRolling(false)}>{t("Cancel")}</Button><Button variant="primary" disabled={busy} onClick={rollBack}>{t("Roll back")}</Button></>}
      >
        <Field label={t("Reason")}>
          <TextArea rows={3} value={why} onChange={(e) => setWhy(e.target.value)} />
        </Field>
      </Dialog>
    </div>
  );
}
