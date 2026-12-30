// What Sepia found in a system that was just connected, in the same card: the types it drafted, with their records, and
// one button that adds them. A change that needs a closer look first is reviewed on its own page.

import { useEffect, useReducer, useState } from "react";
import { IconAlertTriangle, IconChevronRight } from "@tabler/icons-react";
import { ai, manager, SignedOut, tool, type Me } from "../api";
import { describe, useTry } from "../load";
import { Link } from "../router";
import { formatNumber, plural } from "../format";
import { Button, None, Problem, useToast } from "../ui";
import { useTypeGlyphs } from "../components/TypeIcon";
import { t } from "../i18n";
import { approveAndPublish, modelChanged } from "./Change";
import { countChecks, mustApprove } from "./ChangeCheck";
import { doneTo } from "./ChangeParts";
import { type Change, ownParts, type Part } from "./ChangeShared";
import { BREAKS_ABOVE } from "./ChangeTouches";

/** How often the change is read while it's drafted, and how many reads with nothing running mean no draft follows,
 * because no model is set to draft it. */
const EVERY_MS = 1500;
const IDLE_READS = 4;

const settled = (c: Change) => !c.working && Boolean(c.failed || c.published || c.state === "abandoned" || c.state === "drafted");

/** A change, read again until it's drafted, fails, or stops with nothing left running. */
function useDraft(name: string, onSignedOut: () => void) {
  const [c, setC] = useState<Change>();
  const [stopped, setStopped] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [round, next] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    let live = true;
    let idle = 0;
    let misses = 0;
    let timer = 0;
    const look = async () => {
      try {
        const now = (await tool("change", { name })) as Change;
        if (!live) return;
        misses = 0;
        idle = now.working ? 0 : idle + 1;
        setC(now);
        if (settled(now) || idle >= IDLE_READS) return setStopped(true);
      } catch (error) {
        if (!live) return;
        if (error instanceof SignedOut) return onSignedOut();
        if ((misses += 1) >= 3) {
          setProblem(describe(error));
          return setStopped(true);
        }
      }
      timer = window.setTimeout(() => void look(), EVERY_MS);
    };
    void look();
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
    // Followed anew when it's started again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [name, round]);
  const follow = () => {
    setStopped(false);
    setProblem(undefined);
    next();
  };
  return { c, stopped, problem, follow };
}

/** Whether a model is set to draft changes, asked once a change has stopped without a draft. */
function useDrafter(ask: boolean): boolean | undefined {
  const [set, setSet] = useState<boolean>();
  useEffect(() => {
    if (!ask) return;
    ai.endpoints().then(
      (r: { endpoints: { jobs?: string[] }[] }) => setSet(r.endpoints.some((e) => e.jobs?.includes("modelling"))),
      () => setSet(true),
    );
  }, [ask]);
  return set;
}

/** That it's being read, or drafted from what was read. */
export function Reading({ system, drafting }: { system: string; drafting?: boolean }) {
  return (
    <div className="decision neutral" role="status">
      <span className="spinner" aria-hidden="true" />
      <span>{drafting ? t("Drafting the model") : t("Reading {names}", { names: system })}</span>
    </div>
  );
}

export function Found({ me, change, system, onAdded, onSignedOut }: { me: Me; change: string; system: string; onAdded: () => void; onSignedOut: () => void }) {
  const { c, stopped, problem: lost, follow } = useDraft(change, onSignedOut);
  const { busy, problem, attempt } = useTry(onSignedOut);
  const toast = useToast();
  const undrafted = Boolean(stopped && c && !settled(c));
  const drafter = useDrafter(undrafted);
  const page = `/build/changes/${encodeURIComponent(change)}`;
  const review = (primary?: boolean) => <Link className={`btn wide${primary ? " primary" : ""}`} href={page}>{t("Review the change")}</Link>;

  if (!stopped || (undrafted && drafter === undefined)) {
    return <Reading system={system} drafting={c?.working?.step === "draft"} />;
  }
  const step = (body: Record<string, unknown>) => attempt(async () => {
    await manager.step(change, body);
    follow();
  });
  if (!c || c.failed || undrafted) {
    const profiling = c?.failed?.step === "profile";
    return (
      <>
        {c?.failed ? (
          <div className="decision unknown" role="alert">
            <IconAlertTriangle size={16} aria-hidden="true" color="var(--alert)" />
            <div className="grow">
              {profiling ? t("Source inspection failed.") : t("Drafting failed.")}
              {c.failed.said?.map((s) => <p key={s.message} className="meta">{s.message}{s.fix ? ` ${s.fix}` : ""}</p>)}
            </div>
          </div>
        ) : null}
        {undrafted && !drafter ? <p className="soft">{t("An AI model drafts its types, and none is set for that yet.")}</p> : null}
        <Problem>{problem ?? lost}</Problem>
        <div className="sheet-foot">
          {undrafted && !drafter ? <Link className="btn primary wide" href="/build/agents?view=models">{t("Connect a model")}</Link> : null}
          {undrafted && drafter ? <Button variant="primary" className="wide" disabled={busy} onClick={() => void step({ do: "draft" })}>{t("Draft it")}</Button> : null}
          {profiling ? <Button variant="primary" className="wide" disabled={busy} onClick={() => void step({ do: "again" })}>{t("Try again")}</Button> : null}
          {review()}
        </div>
      </>
    );
  }

  const parts = ownParts(c);
  const types = parts.filter((p) => p.kind === "type" && p.change === "new").length;
  const checks = countChecks(c);
  const first = mustApprove(c);
  const open = c.state === "drafted" && !c.published;
  const add = () => attempt(async () => {
    const answer = await approveAndPublish(c);
    modelChanged();
    toast({ text: answer.sync?.started ? t("Published. Its records are being read now.") : t("Published. Applies on next sync.") });
    onAdded();
    // Somebody may have changed or published it meanwhile, so it's read as it is now.
  }, follow);
  return (
    <>
      {parts.length ? (
        <div className="card rows" data-found={parts.length}>
          {parts.map((p) => <FoundRow key={p.part} me={me} part={p} />)}
        </div>
      ) : <None>{t("Nothing here")}</None>}
      {c.joined.length ? <p className="meta">{t("With what else was waiting in this change.")}</p> : null}
      {open && checks && !first ? (
        <div className="card rows">
          <Link className="row" href={`${page}?view=check`}>
            <span className="grow row-title">{t("To check")}</span>
            <span className="num soft">{formatNumber(checks)}</span>
            <IconChevronRight size={16} className="chevron" aria-hidden="true" />
          </Link>
        </div>
      ) : null}
      {c.touches?.above ? <p className="signal">{t(BREAKS_ABOVE)}</p> : null}
      {c.compiles === false ? <Problem>{t("Draft has validation errors. Redraft or request changes.")}</Problem> : null}
      <Problem>{problem}</Problem>
      <div className="sheet-foot">
        {!open || !parts.length || c.touches?.above || c.compiles === false ? review(true) : first ? (
          <Link className="btn primary wide" href={`${page}?view=check`}>{t("Check {n} first", { n: first })}</Link>
        ) : (
          <>
            <Button variant="primary" className="wide" disabled={busy} onClick={() => void add()}>{busy ? t("Publishing…") : types ? t("Add {types}", { types: plural(types, t("type"), t("types")) }) : t("Approve and publish")}</Button>
            {review()}
          </>
        )}
      </div>
    </>
  );
}

/** One thing the button adds: a type with its fields and records, or an action or anything else drafted with it. */
function FoundRow({ me, part }: { me: Me; part: Part }) {
  const Glyph = useTypeGlyphs(me)(part.type ?? part.part);
  const fields = part.lines.filter((l) => l.field).length;
  return (
    <div className="row" data-part={part.part}>
      <Glyph size={16} aria-hidden="true" />
      <span className="grow">
        <span className="row-title block">{part.name}</span>
        <span className="row-sub block">{part.change === "new" && fields ? plural(fields, t("property"), t("properties")) : doneTo(part)}</span>
      </span>
      {part.tried?.records == null ? null : <span className="num soft">{formatNumber(part.tried.records)}</span>}
    </div>
  );
}
