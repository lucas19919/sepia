// A problem with the data, as a choice in the data manager's Decisions: a sync that stopped, a source left out, or
// a type's rows waiting in quarantine, each with its fix already drafted. A change to the model that fixes it opens in
// Build to review, and a problem no change fixes, such as a source that can't be reached, says what to check and syncs
// again. Only whoever may manage and has Build on their rail is ever given one, so what a source said shows as it is.

import { useEffect, useState, type ReactNode } from "react";
import { IconArrowRight, IconRefresh, IconSparkles } from "@tabler/icons-react";
import { manager } from "../api";
import { describe } from "../load";
import { Link, navigate } from "../router";
import { openCopilot } from "../copilot";
import { ago, plural } from "../format";
import { t } from "../i18n";
import { Button } from "../ui";
import { Value } from "./Value";
import { Sentence } from "./DecisionView";

type Said = { code?: string | null; at?: string | null; source?: string | null; message?: unknown; fix?: string | null };

export type DataFix =
  | {
      by: "model";
      change: string | null;
      state?: string;
      step?: { kind: string; working: boolean; ok?: boolean | null; said?: unknown };
      from?: { run: number } | { type: string };
      waiting_for?: "a_model" | "the_next_minute";
    }
  | { by: "source"; check: { source: string; env: string; login_set: boolean }[] };

export type DataChoice = {
  key: string;
  problem: "sync_failed" | "source_left_out" | "quarantined" | "transform_held";
  /** For a held transform: its name, and why it was held. */
  step?: string;
  why?: string;
  title?: unknown;
  source?: string;
  type?: string;
  rows?: number;
  run?: number | null;
  /** How many syncs in a row stopped. */
  stopped?: number;
  last_read?: string | null;
  said?: Said[];
  reasons?: { reason: unknown; rows: number }[];
  fix?: DataFix;
  since: string;
};

/** Where a problem is seen in full in Build: the fix to review once it's drafted, or the data itself. */
export function dataPath(choice: DataChoice): string {
  const fix = choice.fix;
  if (fix?.by === "model" && fix.change) return `/build/changes/${encodeURIComponent(fix.change)}`;
  if (choice.problem === "quarantined" && choice.type) return `/build/data/quarantine/${encodeURIComponent(choice.type)}`;
  return "/build/data";
}

/** What the problem means for the records, in a sentence. */
function meaning(choice: DataChoice): string {
  switch (choice.problem) {
    case "sync_failed":
      return `${t("Sync failed; existing records unchanged.")}${choice.stopped && choice.stopped > 1 ? ` ${t("{n} consecutive failures.", { n: choice.stopped })}` : ""}`;
    case "source_left_out":
      return choice.last_read ? t("Source skipped (last synced {ago}). Other sources synced.", { ago: ago(choice.last_read) }) : t("Source skipped. Other sources synced.");
    case "quarantined":
      return t("Rows failed validation and were quarantined.");
    case "transform_held":
      return t("A staged transform was held. The types it fills kept their last good rows, and everything else synced.");
  }
}

/** How far a drafted fix has got, in a few words. */
function fixState(fix: Extract<DataFix, { by: "model" }>): string {
  if (fix.step?.ok === false) return fix.step.kind === "profile" ? t("Source inspection failed") : t("Drafting failed");
  switch (fix.state) {
    case "connected":
    case "profiled":
    case "drafting":
      return t("Drafting");
    case "drafted":
      return t("Ready for review");
    case "changes_requested":
      return t("Changes requested");
    case "published":
      return t("Published (active next sync)");
    case "abandoned":
      return t("Abandoned");
    default:
      return fix.state ?? "";
  }
}

function Fix({ choice, onChanged }: { choice: DataChoice; onChanged: () => void }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const fix = choice.fix;
  const attempt = async (call: () => Promise<unknown>, after?: (reply: any) => void) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const reply = await call();
      after?.(reply);
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const propose = (from: { run: number } | { type: string }) =>
    attempt(() => manager.fromLive({ fix: from }), (started: { name: string }) => navigate(`/build/changes/${started.name}`));
  const sync = <Button variant="secondary" disabled={busy} onClick={() => attempt(() => manager.sync())} icon={<IconRefresh size={16} aria-hidden="true" />}>{t("Sync now")}</Button>;
  if (!fix) return null;

  let words: ReactNode;
  let actions: ReactNode = null;
  if (fix.by === "source") {
    words = fix.check.length ? (
      <>
        {fix.check.map((c, i) => (
          <span key={c.source}>
            {i ? " " : ""}
            <Sentence text={c.login_set ? t("Check {source} connection and {env}.", { source: c.source }) : t("Set {env} for {source}.", { source: c.source })} parts={{ env: <span className="mono">{c.env}</span> }} />
          </span>
        ))}{" "}
        {t("Then try syncing again.")}
      </>
    ) : (
      t("Check source connectivity and try syncing again.")
    );
    actions = sync;
  } else if (fix.change) {
    words = (
      <>
        {fixState(fix)}: <b>{fix.change}</b>
        {fix.step?.ok === false && fix.step.said ? <span className="soft small block mt-1"><Value value={fix.step.said} /></span> : null}
      </>
    );
    actions =
      fix.state === "abandoned" ? (
        fix.from ? <Button variant="primary" disabled={busy} onClick={() => propose(fix.from!)}>{t("Draft another fix")}</Button> : null
      ) : fix.state === "published" ? (
        sync
      ) : (
        <Button variant="primary" onClick={() => navigate(dataPath(choice))} data-tip="Enter" data-tip-below>
          {fix.state === "drafted" ? t("Review fix") : t("Open fix")}
          <IconArrowRight size={16} aria-hidden="true" />
        </Button>
      );
  } else {
    words =
      fix.waiting_for === "a_model" ? (
        <Sentence text={t("Needs a model change. Set up an AI model in {settings} to draft it.")} parts={{ settings: <Link href="/settings?tab=ai">{t("Settings")}</Link> }} />
      ) : (
        t("Drafting model fix…")
      );
    actions = fix.from && fix.waiting_for !== "the_next_minute"
      ? <Button variant="primary" disabled={busy} onClick={() => propose(fix.from!)}>{t("Draft fix")}</Button>
      : null;
  }
  const toQuarantine = choice.problem === "quarantined" && Boolean(choice.type);
  return (
    <>
      <h2 className="h2 mt-6 mb-2">{t("Fix")}</h2>
      <p className="small" data-fix={fix.by === "model" ? (fix.change ? fix.state : "not_started") : "check_source"}>{words}</p>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="btn-row mt-4">
        {actions}
        <Link className="btn ghost" href={toQuarantine ? `/build/data/quarantine/${encodeURIComponent(choice.type!)}` : "/build/data"}>
          {toQuarantine ? t("View quarantine") : t("View in Data")}
        </Link>
      </div>
    </>
  );
}

/** A problem with the data, opened beside the queue, with its fix. */
export function DataProblem({ choice, eyebrow, onChanged }: { choice: DataChoice; eyebrow: ReactNode; onChanged: () => void }) {
  // While a fix is being drafted, the queue is read again now and then, so this follows it.
  const working = choice.fix?.by === "model" && (choice.fix.step?.working || (!choice.fix.change && choice.fix.waiting_for === "the_next_minute"));
  useEffect(() => {
    if (!working) return;
    const tick = window.setInterval(onChanged, 5000);
    return () => window.clearInterval(tick);
  }, [working, onChanged]);
  const said = choice.said ?? [];
  const reasons = choice.reasons ?? [];
  return (
    <div className="detail-inner" data-problem={choice.problem}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">{typeof choice.title === "string" ? choice.title : <Value value={choice.title} />}</h1>
      <p className="lead">{meaning(choice)}</p>
      {said.length ? (
        <>
          <h2 className="h2 mt-6 mb-2">{t("Errors")}</h2>
          <ul className="problems">
            {said.map((s, i) => (
              <li key={i}>
                <Value value={s.message} />
                {s.at ? <span className="meta"> ({s.at})</span> : null}
                {s.fix ? <span className="soft small block">{s.fix}</span> : null}
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {reasons.length ? (
        <>
          <h2 className="h2 mt-6 mb-2">{t("Validation errors")}</h2>
          <ul className="problems">
            {reasons.map((r, i) => (
              <li key={i}>
                <Value value={r.reason} /> <span className="meta">· {plural(r.rows, t("row"), t("rows"))}</span>
              </li>
            ))}
          </ul>
        </>
      ) : null}
      <Fix choice={choice} onChanged={onChanged} />
      {choice.problem === "transform_held" ? (
        <>
          <h2 className="h2 mt-6 mb-2">{t("Fix")}</h2>
          <p className="small">{t("Fix the data in its source, or change transforms.yaml through Changes. The next sync runs it again.")}</p>
          <div className="btn-row mt-4">
            <Button
              variant="primary"
              icon={<IconSparkles size={14} aria-hidden="true" />}
              onClick={() => openCopilot({ about: null, fresh: true, draft: choice.step ? t("Why is the {step} transform held, and what does it feed?", { step: choice.step }) : t("Why is this transform held, and what does it feed?") })}
            >
              {t("Ask why")}
            </Button>
          </div>
        </>
      ) : null}
    </div>
  );
}
