// A change to the model, on a page like any record's: what it changes, what to check, the model as it will be and what it
// touches, over its history and beside what's known about it. A part opens beside the page to be looked at and approved,
// and one button approves the rest and publishes. A part the reader can't read isn't shown or counted.

import { useState } from "react";
import { IconAffiliate, IconAlertTriangle, IconDots, IconTrash } from "@tabler/icons-react";
import { manager, type Me } from "../api";
import { clearLoadCache, describe, useEvery } from "../load";
import { navigate, replace, useSearch } from "../router";
import { ago, andList, formatNumber, levelName, plural } from "../format";
import { Button, Dialog, Field, Menu, Problem, TextArea } from "../ui";
import { Restricted } from "../components/BuildTabs";
import { RecordFrame, TabCard, type CardTab } from "../components/RecordParts";
import { RowsTable, type Col } from "../components/RowsTable";
import { useTypeGlyphs } from "../components/TypeIcon";
import { appsChanged } from "../apps";
import { t } from "../i18n";
import { type Change, ownParts, type Part, useTool } from "./ChangeShared";
import { ChangeMap, doneTo } from "./ChangeParts";
import { OntologyDiff } from "../components/OntologyDiff";
import { ChangeTypeSheet } from "./ChangeSheet";
import { ToCheck, countChecks, mustApprove } from "./ChangeCheck";
import { ChangeFacts, ChangeHistory, originOf } from "./ChangeDetails";
import { BREAKS_ABOVE, DraftIt, TouchedTable, touchedBy } from "./ChangeTouches";
import { LoadingRecord } from "../components/Loading";

/** Tells every screen the live model changed, so what they read of it is read again. */
export function modelChanged() {
  clearLoadCache();
  appsChanged();
  window.dispatchEvent(new Event("sepia:model-changed"));
}

/** The approval of parts as they were shown, which is refused if one has changed since. */
const approvalOf = (parts: Part[]) => ({ do: "approve", parts: parts.map((p) => p.part), hashes: Object.fromEntries(parts.map((p) => [p.part, p.hash])) });

/** Approves everything in a change the reader may still approve, as it was read, then publishes it. */
export async function approveAndPublish(c: Change): Promise<{ sync?: { started?: boolean } }> {
  const waiting = c.parts.filter((p) => p.change !== "unchanged" && p.change !== "removed" && p.review.state !== "approved");
  if (waiting.length) await manager.step(c.name, approvalOf(waiting));
  return (await manager.step(c.name, { do: "publish" })) as { sync?: { started?: boolean } };
}

function stateOf(c: Change): string {
  if (c.published) {
    if (c.rolled_back) return t("Rolled back (v{n})", { n: c.rolled_back.number });
    return c.published.live ? t("Live (v{n})", { n: c.published.number }) : t("Published (v{n}, pending sync)", { n: c.published.number });
  }
  if (c.state === "abandoned") return t("Abandoned");
  if (c.working) return c.working.step === "profile" ? t("Reading") : t("Drafting");
  if (c.state === "drafted") return t("In review");
  return c.state === "changes_requested" ? t("Changes requested") : t("Not drafted");
}

export function ChangePage({ me, name, onSignedOut }: { me: Me; name: string; onSignedOut: () => void }) {
  const found = useTool<Change>("change", { name }, name, onSignedOut);
  const search = useSearch();
  const glyphOf = useTypeGlyphs(me);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [said, setSaid] = useState<string>();
  const [asking, setAsking] = useState(false);
  const [notes, setNotes] = useState("");
  const [rolling, setRolling] = useState(false);
  const [why, setWhy] = useState("");
  const c = found.data;
  const working = Boolean(c?.working);
  useEvery(3000, working, found.refresh);
  if (found.refused === "not_a_model_manager") return <Restricted needs="model" />;
  if (!c) return found.problem ? <div className="page"><Problem>{found.problem}</Problem></div> : <LoadingRecord />;

  const run = async (call: () => Promise<string | undefined | void>) => {
    setBusy(true);
    setProblem(undefined);
    setSaid(undefined);
    try {
      const done = await call();
      if (done) setSaid(done);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      // A refusal can change it too, such as when somebody else published meanwhile.
      found.reload();
      setBusy(false);
    }
  };
  const act = (body: Record<string, unknown>, done?: string) => run(async () => {
    await manager.step(name, body);
    if (c.kind === "app") appsChanged();
    return done;
  });
  const approve = (parts: Part[]) => act(approvalOf(parts));
  const publish = () => run(async () => {
    const answer = await approveAndPublish(c);
    modelChanged();
    return answer.sync?.started ? t("Published. Its records are being read now.") : immediate ? t("Published. Its types are ready to use now.") : t("Published. Applies on next sync.");
  });
  const rollBack = () => run(async () => {
    const to = c.roll_back!.to;
    const started = (await manager.fromLive({ roll_back: to, reason: why.trim() || undefined })) as { name: string; published?: { release?: number; error?: string } | null };
    setRolling(false);
    if (!started.published || started.published.error) {
      navigate(`/build/changes/${encodeURIComponent(started.name)}`);
      return;
    }
    modelChanged();
    return t("Rolled back to v{to} (published as v{release}).", { to, release: String(started.published.release) });
  });
  /** Says in words what should be different, and has it drafted again with that. */
  const ask = () => run(async () => {
    setAsking(false);
    await manager.step(name, { do: "request_changes", notes: notes.trim() });
    setNotes("");
    await manager.step(name, { do: "draft" });
  });

  const changed = c.parts.filter((p) => p.change !== "unchanged");
  const drafted = c.state === "drafted" && !c.published && !working;
  const immediate = c.kind === "add" || c.kind === "app" || c.kind === "watch";
  const drafts = c.kind === "new" || c.kind === "grow" || c.kind === "fix";
  const above = Boolean(c.touches?.above);
  const unreviewed = changed.filter((p) => p.change !== "removed" && p.review.state !== "approved");
  const first = drafted ? mustApprove(c) : 0;
  const checks = drafted ? countChecks(c) : 0;
  // A failed draft leaves it as it was being drafted, so it can be drafted again from there.
  const canDraft = !working && !c.published && drafts && (["profiled", "changes_requested"].includes(c.state) || (c.state === "drafting" && Boolean(c.failed)));
  const joining = c.joined.filter((j) => j.open).flatMap((j) => j.sources.map((s) => s.name));
  const reading = joining.length ? joining : c.added_sources.map((s) => s.name);

  const own = ownParts(c);
  const touched = c.touches ? touchedBy(me, c.touches) : [];

  const diffCount = c.diff ? c.diff.types.length + c.diff.documents.length + c.diff.compartments.length : 0;

  const tabs: CardTab[] = [
    ...(own.length ? [{ id: "changes", name: t("Changes"), count: own.length }] : []),
    ...(c.diff && diffCount > 0 ? [{ id: "diff", name: t("Diff"), count: diffCount }] : []),
    ...(checks ? [{ id: "check", name: t("To check"), count: checks }] : []),
    ...(c.map.types.length ? [{ id: "map", name: <><IconAffiliate size={16} aria-hidden="true" /> {t("Map")}</> }] : []),
    ...(touched.length ? [{ id: "impact", name: t("Impact"), count: touched.length }] : []),
  ];
  const wanted = search.get("view");
  const view = tabs.find((v) => v.id === wanted)?.id ?? tabs[0]?.id;
  const open = search.get("type") ?? undefined;
  const address = (v?: string, type?: string) => {
    const at = new URLSearchParams();
    if (v && v !== tabs[0]?.id) at.set("view", v);
    if (type) at.set("type", type);
    const query = at.toString();
    return `/build/changes/${encodeURIComponent(name)}${query ? `?${query}` : ""}`;
  };
  const openType = (type?: string) => type && (open ? replace(address(view, type)) : navigate(address(view, type)));

  const what = (p: Part) => {
    const its = p.kind === "type" ? changed.filter((x) => x.kind === "action" && x.type === p.part) : [];
    return p.change === "changed" && !p.lines.length && its.length ? plural(its.length, t("action"), t("actions")) : [doneTo(p), its.length && p.change === "changed" ? plural(its.length, t("action"), t("actions")) : ""].filter(Boolean).join(", ");
  };
  const cols: Col<Part>[] = [
    { key: "name", label: t("Name"), said: true, by: (p) => p.name, cell: (p) => { const Glyph = p.type ? glyphOf(p.type) : undefined; return <>{Glyph ? <Glyph size={14} aria-hidden="true" /> : null}{p.name}</>; } },
    { key: "what", label: t("Change"), cell: what },
    { key: "needs", label: t("Who can read"), cell: (p) => <>{levelName(p.needs)}{p.widens ? <span className="kind decide ml-2">{t("Widens access")}</span> : null}</> },
    ...(own.some((p) => p.tried?.records != null) ? [{ key: "records", label: t("Records"), number: true, by: (p: Part) => p.tried?.records ?? undefined, cell: (p: Part) => (p.tried?.records == null ? null : formatNumber(p.tried.records)) }] : []),
    ...(c.published || c.state === "abandoned" ? [] : [{ key: "review", label: t("Review"), cell: (p: Part) => (p.change === "removed" ? null : p.review.state === "approved" ? t("Approved") : <span className="kind decide">{p.review.state === "changed_since_approval" ? t("Needs re-review") : t("Unreviewed")}</span>) }]),
  ];

  return (
    <RecordFrame
      data-loaded
      title={c.title}
      tags={<span className={`kind${drafted ? " decide" : c.published?.live ? " ok" : ""}`}>{stateOf(c)}</span>}
      sub={`${originOf(me, c)} · ${ago(c.started.at)}`}
      moves={
        <>
          {drafted && drafts ? <Button disabled={busy} onClick={() => setAsking(true)}>{t("Prompt a change")}</Button> : null}
          {drafted && !above ? (
            first ? (
              <Button variant="primary" disabled={busy} onClick={() => navigate(address("check"))}>{t("Check {n} first", { n: first })}</Button>
            ) : (
              <Button variant="primary" disabled={busy} onClick={publish}>{busy ? t("Publishing…") : unreviewed.length ? t("Approve and publish") : t("Publish")}</Button>
            )
          ) : null}
          {c.roll_back && !c.rollback_waiting && !c.rolled_back ? <Button disabled={busy} onClick={() => setRolling(true)}>{c.kind === "rollback" ? t("Republish v{n}", { n: c.roll_back.to }) : t("Roll back to v{n}", { n: c.roll_back.to })}</Button> : null}
          {!c.published && c.state !== "abandoned" && !working ? (
            <Menu
              label={t("More")}
              items={[{ label: t("Abandon"), icon: <IconTrash size={15} />, disabled: busy, onSelect: () => void act({ do: "abandon" }, t("Change abandoned.")) }]}
              trigger={<Button icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} />}
            />
          ) : null}
        </>
      }
      above={
        <>
          <Problem>{problem}</Problem>
          {said ? <p className="soft" role="status">{said}</p> : null}
          {working && c.working ? (
            <div className="decision neutral" role="status">
              <span className="spinner" aria-hidden="true" />
              <span>{c.working.step === "draft" ? t("Drafting the model") : reading.length ? t("Reading {names}", { names: andList(reading) }) : t("Reading the sources")}</span>
            </div>
          ) : null}
          {c.failed && !working ? (
            <div className="decision unknown" role="alert">
              <IconAlertTriangle size={16} aria-hidden="true" color="var(--alert)" />
              <div className="grow">
                {c.failed.step === "profile" ? t("Source inspection failed.") : t("Drafting failed.")}
                {c.failed.said?.map((s) => <p key={s.message} className="meta">{s.message}{s.fix ? ` ${s.fix}` : ""}</p>)}
                {!c.published && c.state !== "abandoned" && (c.failed.step === "profile" || joining.length) ? (
                  <div className="btn-row mt-2">
                    <Button disabled={busy} onClick={() => act({ do: "again" })}>{t("Try again")}</Button>
                    {joining.length ? <Button variant="ghost" disabled={busy} onClick={() => act({ do: "leave_out" })}>{t("Leave out {names}", { names: andList(joining) })}</Button> : null}
                  </div>
                ) : null}
              </div>
            </div>
          ) : null}
          {above ? <p className="signal" data-breaks-above>{t(BREAKS_ABOVE)}</p> : null}
          {c.compiles === false && !working ? <Problem>{t("Draft has validation errors. Redraft or request changes.")}</Problem> : null}
        </>
      }
      main={
        <>
          {canDraft ? <DraftIt c={c} busy={busy} act={act} /> : null}
          {view ? (
            <TabCard label={t("What it changes")} at={view} tabs={tabs} onPick={(id) => replace(address(id))}>
              <div className="tab-panel" key={view}>
                {view === "changes" ? <RowsTable label={t("Changes")} rows={own} cols={cols} rowKey={(p) => p.part} rowName={(p) => p.name} attr="data-part" open={open} onOpen={(p) => openType(p.part)} empty={t("Nothing here")} /> : null}
                {view === "diff" && c.diff ? <OntologyDiff me={me} diff={c.diff} onOpenType={openType} /> : null}
                {view === "check" ? (
                  <ToCheck
                    c={c}
                    can={drafted}
                    busy={busy}
                    onApprove={approve}
                    onWrites={() => run(async () => { await manager.reviewWrites(c.installs_pack!, c.writes_to_review!); return t("Its writes are approved."); })}
                    onOpen={openType}
                  />
                ) : null}
                {view === "map" ? <ChangeMap me={me} c={c} selected={open} onSelect={openType} height={420} /> : null}
                {view === "impact" ? <TouchedTable touched={touched} /> : null}
              </div>
            </TabCard>
          ) : null}
          <ChangeHistory me={me} c={c} />
        </>
      }
      side={<ChangeFacts me={me} c={c} />}
    >
      {open && (c.map.types.some((ty) => ty.name === open) || c.parts.some((p) => p.part === open)) ? (
        <ChangeTypeSheet key={open} me={me} c={c} name={open} can={drafted} busy={busy} onApprove={approve} onClose={() => replace(address(view))} />
      ) : null}

      <Dialog
        open={asking}
        onOpenChange={setAsking}
        title={t("Prompt a change")}
        footer={<><Button onClick={() => setAsking(false)}>{t("Cancel")}</Button><Button variant="primary" disabled={busy || !notes.trim()} onClick={ask}>{t("Draft it")}</Button></>}
      >
        <TextArea rows={4} aria-label={t("The change, in words")} placeholder={t("Split contracts into customer and supplier contracts")} value={notes} onChange={(e) => setNotes(e.target.value)} autoFocus />
      </Dialog>
      <Dialog
        open={rolling}
        onOpenChange={setRolling}
        title={t("Roll back to v{n}?", { n: c.roll_back?.to ?? "" })}
        description={t("Publishes v{n} as a new version.", { n: c.roll_back?.to ?? "" })}
        footer={<><Button onClick={() => setRolling(false)}>{t("Cancel")}</Button><Button variant="primary" disabled={busy} onClick={rollBack}>{t("Roll back")}</Button></>}
      >
        <Field label={t("Reason")}>
          <TextArea rows={3} value={why} onChange={(e) => setWhy(e.target.value)} />
        </Field>
      </Dialog>
    </RecordFrame>
  );
}
