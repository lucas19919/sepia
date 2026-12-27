// A proposal: the model as it will be, with what changes in colour. A type opens beside it to be looked at and approved,
// and one button approves the rest and publishes. A part the reader can't read isn't shown or counted.

import { useEffect, useState } from "react";
import { IconAlertTriangle, IconSparkles } from "@tabler/icons-react";
import { manager, type Me } from "../api";
import { clearLoadCache, describe } from "../load";
import { navigate, replace, useSearch } from "../router";
import { andList } from "../format";
import { Button, Dialog, Field, Segmented, TextArea } from "../ui";
import { Restricted } from "../components/BuildTabs";
import { usePhone } from "../phone";
import { appsChanged } from "../apps";
import { t } from "../i18n";
import { type Change, type Part, TOOL_CACHE, useTool } from "./ChangeShared";
import { ChangeMap, PartCard } from "./ChangeParts";
import { ChangeTypeSheet } from "./ChangeSheet";
import { ToCheck, countChecks, mustApprove } from "./ChangeCheck";
import { ChangeDetails } from "./ChangeDetails";
import { DraftIt } from "./ChangeTouches";

type View = "model" | "types" | "check" | "details";

/** Tells every screen the live model changed, so what they read of it is read again. */
export function modelChanged() {
  clearLoadCache();
  TOOL_CACHE.clear();
  appsChanged();
  window.dispatchEvent(new Event("sepia:model-changed"));
}

/** Approves everything in a change the reader may still approve, then publishes it. */
export async function approveAndPublish(c: Change): Promise<{ sync?: { started?: boolean } }> {
  const waiting = c.parts.filter((p) => p.change !== "unchanged" && p.change !== "removed" && p.review.state !== "approved").map((p) => p.part);
  if (waiting.length) await manager.step(c.name, { do: "approve", parts: waiting });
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
  const phone = usePhone();
  const [written, setWritten] = useState<"plain" | "language">("plain");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [said, setSaid] = useState<string>();
  const [asking, setAsking] = useState(false);
  const [notes, setNotes] = useState("");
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
  const approve = (parts: Part[]) => act({ do: "approve", parts: parts.map((p) => p.part) });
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

  // An action is on its type's card when the type changes too.
  const changedTypes = new Set(changed.filter((p) => p.kind === "type").map((p) => p.part));
  const own = changed.filter((p) => !(p.kind === "action" && p.type && changedTypes.has(p.type)));
  const nested = (p: Part) => (p.kind === "type" ? changed.filter((a) => a.kind === "action" && a.type === p.part) : []);

  const views: { value: View; label: string; n?: number }[] = [
    ...(c.map.types.length ? [{ value: "model" as const, label: t("Model") }] : []),
    ...(own.length ? [{ value: "types" as const, label: changedTypes.size ? t("Types") : t("Changes"), n: changedTypes.size || own.length }] : []),
    ...(checks ? [{ value: "check" as const, label: t("To check"), n: checks }] : []),
    { value: "details", label: t("Details") },
  ];
  const wanted = search.get("view");
  const view = views.find((v) => v.value === wanted)?.value ?? views[0].value;
  const open = search.get("type") ?? undefined;
  const address = (v: View, type?: string) => {
    const at = new URLSearchParams();
    if (v !== views[0].value) at.set("view", v);
    if (type) at.set("type", type);
    const query = at.toString();
    return `/build/changes/${encodeURIComponent(name)}${query ? `?${query}` : ""}`;
  };
  const openType = (type?: string) => type && (open ? replace(address(view, type)) : navigate(address(view, type)));

  return (
    <div className="page change-page" data-loaded>
      <div className="change-head">
        <h1 className="title">{c.title}</h1>
        <span className={`kind${drafted ? " decide" : c.published?.live ? " ok" : ""}`}>{stateOf(c)}</span>
        <span className="grow" />
        <div className="btn-row">
          {drafted && drafts ? <Button icon={<IconSparkles size={16} aria-hidden="true" />} disabled={busy} onClick={() => setAsking(true)}>{t("Prompt a change")}</Button> : null}
          {drafted && !above ? (
            first ? (
              <Button variant="primary" disabled={busy} onClick={() => navigate(address("check"))}>{t("Check {n} first", { n: first })}</Button>
            ) : (
              <Button variant="primary" disabled={busy} onClick={publish}>{busy ? t("Publishing…") : unreviewed.length ? t("Approve and publish") : t("Publish")}</Button>
            )
          ) : null}
          {c.roll_back && !c.rollback_waiting && !c.rolled_back ? <Button disabled={busy} onClick={() => setRolling(true)}>{c.kind === "rollback" ? t("Republish v{n}", { n: c.roll_back.to }) : t("Roll back to v{n}", { n: c.roll_back.to })}</Button> : null}
        </div>
      </div>

      {working && c.working ? (
        <div className="decision neutral change-notice" role="status">
          <span className="spinner" aria-hidden="true" />
          <span>{c.working.step === "draft" ? t("Drafting the model") : reading.length ? t("Reading {names}", { names: andList(reading) }) : t("Reading the sources")}</span>
        </div>
      ) : null}
      {c.failed && !working ? (
        <div className="decision unknown change-notice" role="alert">
          <IconAlertTriangle size={16} aria-hidden="true" color="var(--alert)" />
          <div className="grow">
            {c.failed.step === "profile" ? t("Source inspection failed.") : t("Drafting failed.")}
            {c.failed.said?.map((s, i) => <p key={i} className="meta">{s.message}{s.fix ? ` ${s.fix}` : ""}</p>)}
            {!c.published && c.state !== "abandoned" && (c.failed.step === "profile" || joining.length) ? (
              <div className="btn-row mt-2">
                <Button disabled={busy} onClick={() => act({ do: "again" })}>{t("Try again")}</Button>
                {joining.length ? <Button variant="ghost" disabled={busy} onClick={() => act({ do: "leave_out" })}>{t("Leave out {names}", { names: andList(joining) })}</Button> : null}
              </div>
            ) : null}
          </div>
        </div>
      ) : null}
      {above ? <p className="signal change-notice" data-breaks-above>{t("Breaks something above your clearance. Needs someone cleared for it.")}</p> : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {said ? <p className="soft" role="status">{said}</p> : null}
      {canDraft ? <DraftIt c={c} busy={busy} act={act} /> : null}
      {c.compiles === false && !working ? <p className="problem" role="alert">{t("Draft has validation errors. Redraft or request changes.")}</p> : null}

      {views.length > 1 ? (
        <div className="connect-filter">
          <Segmented
            views
            aria-label={t("Proposal")}
            value={view}
            onChange={(v) => replace(address(v))}
            options={views.map((v) => ({ value: v.value, label: v.n ? <span>{v.label} <span className="quiet">{v.n}</span></span> : v.label }))}
          />
          <span className="grow" />
          {view === "types" ? <Segmented aria-label={t("View mode")} value={written} onChange={setWritten} options={[{ value: "plain", label: t("Summary") }, { value: "language", label: t("Code") }]} size="s" /> : null}
        </div>
      ) : null}

      {view === "model" ? <ChangeMap me={me} c={c} selected={open} onSelect={openType} height={phone ? 420 : 520} /> : null}
      {view === "types" ? (
        <div className="change-parts">
          {own.map((p) => <PartCard key={p.part} me={me} part={p} nestedActions={nested(p)} language={written === "language"} can={drafted} busy={busy} onApprove={(target) => approve([target])} />)}
        </div>
      ) : null}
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
      {view === "details" ? <ChangeDetails me={me} c={c} busy={busy} onAbandon={() => act({ do: "abandon" }, t("Change abandoned."))} /> : null}

      {open && c.map.types.some((ty) => ty.name === open) ? (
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
    </div>
  );
}
