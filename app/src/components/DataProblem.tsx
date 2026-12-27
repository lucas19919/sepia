// A problem with the data, as a choice in the data manager's Decisions: a sync that stopped, a source left out, or
// a type's rows waiting in quarantine, each with its fix already drafted. A change to the model that fixes it opens in
// Build to review, and a problem no change fixes, such as a source that can't be reached, says what to check and syncs
// again. Only whoever may manage and has Build on their rail is ever given one, so what a source said shows as it is.

import { useEffect, type ReactNode } from "react";
import { IconArrowRight, IconRefresh, IconSparkles } from "@tabler/icons-react";
import { manager } from "../api";
import { useTry } from "../load";
import { Link, navigate } from "../router";
import { openCopilot } from "../copilot";
import { ago, plural } from "../format";
import { t, fill } from "../i18n";
import { Decision, type Move } from "./Decision";
import { Value } from "./Value";

type Said = { code?: string | null; at?: string | null; source?: string | null; message?: unknown; fix?: string | null };

type DataFix =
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
function dataPath(choice: DataChoice): string {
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

/** What to do about a problem: the one move that fixes it, and the words that say how. */
function useFix(choice: DataChoice, onChanged: () => void): { yes?: Move; words: ReactNode; busy: boolean; problem?: string } {
  const { busy, problem, attempt } = useTry();
  const { fix } = choice;
  const act = (call: () => Promise<unknown>, after?: (reply: any) => void) =>
    void attempt(async () => {
      const reply = await call();
      after?.(reply);
      onChanged();
    });
  const sync: Move = { label: t("Sync now"), icon: <IconRefresh size={16} aria-hidden="true" />, run: () => act(() => manager.sync()) };
  const draft = (label: string): Move | undefined =>
    fix?.by === "model" && fix.from ? { label, icon: <IconSparkles size={16} aria-hidden="true" />, run: () => act(() => manager.fromLive({ fix: fix.from! }), (started: { name: string }) => navigate(`/build/changes/${started.name}`)) } : undefined;
  if (choice.problem === "transform_held") {
    const asked = choice.step ? t("Why is the {step} transform held, and what does it feed?", { step: choice.step }) : t("Why is this transform held, and what does it feed?");
    return {
      yes: { label: t("Ask why"), icon: <IconSparkles size={16} aria-hidden="true" />, run: () => openCopilot({ about: null, fresh: true, draft: asked }) },
      words: t("Fix the data in its source, or change transforms.yaml through Changes. The next sync runs it again."),
      busy,
      problem,
    };
  }
  if (!fix) return { words: null, busy, problem };
  if (fix.by === "source") {
    const words = fix.check.length ? (
      <>
        {fix.check.map((c, i) => (
          <span key={c.source}>
            {i ? " " : ""}
            {fill(c.login_set ? t("Check {source} connection and {env}.", { source: c.source }) : t("Set {env} for {source}.", { source: c.source }), { env: <span className="mono">{c.env}</span> })}
          </span>
        ))}{" "}
        {t("Then try syncing again.")}
      </>
    ) : (
      t("Check source connectivity and try syncing again.")
    );
    return { yes: sync, words, busy, problem };
  }
  if (fix.change) {
    const words = (
      <>
        {fixState(fix)}: <b>{fix.change}</b>
        {fix.step?.ok === false && fix.step.said ? <span className="block mt-1"><Value value={fix.step.said} /></span> : null}
      </>
    );
    const open: Move = { label: fix.state === "drafted" ? t("Review fix") : t("Open fix"), icon: <IconArrowRight size={16} aria-hidden="true" />, run: () => navigate(dataPath(choice)) };
    return { yes: fix.state === "abandoned" ? draft(t("Draft another fix")) : fix.state === "published" ? sync : open, words, busy, problem };
  }
  const words = fix.waiting_for === "a_model" ? fill(t("Needs a model change. Set up an AI model in {settings} to draft it."), { settings: <Link href="/build/agents?view=models">{t("Agents")}</Link> }) : t("Drafting model fix…");
  return { yes: fix.waiting_for === "the_next_minute" ? undefined : draft(t("Draft fix")), words, busy, problem };
}

/** A problem with the data, with its fix. */
export function DataProblem({ choice, eyebrow, onChanged }: { choice: DataChoice; eyebrow: ReactNode; onChanged: () => void }) {
  // While a fix is being drafted, the queue is read again now and then, so this follows it.
  const working = choice.fix?.by === "model" && (choice.fix.step?.working || (!choice.fix.change && choice.fix.waiting_for === "the_next_minute"));
  useEffect(() => {
    if (!working) return;
    const tick = window.setInterval(onChanged, 5000);
    return () => window.clearInterval(tick);
  }, [working, onChanged]);
  const { yes, words, busy, problem } = useFix(choice, onChanged);
  const said = choice.said ?? [];
  const reasons = choice.reasons ?? [];
  const quarantine = choice.problem === "quarantined" && choice.type;
  return (
    <Decision
      data-problem={choice.problem}
      title={typeof choice.title === "string" ? choice.title : <Value value={choice.title} />}
      from={eyebrow}
      yes={yes}
      others={
        <Link className="btn" href={quarantine ? `/build/data/quarantine/${encodeURIComponent(choice.type!)}` : "/build/data"}>
          {quarantine ? t("View quarantine") : t("View in Data")}
        </Link>
      }
      note={words}
      busy={busy}
      problem={problem}
    >
      <p className="lead">{meaning(choice)}</p>
      {said.length || reasons.length ? (
        <ul className="bullets problems">
          {said.map((s, i) => (
            <li key={`said-${i}`}>
              <Value value={s.message} />
              {s.at ? <span className="meta"> ({s.at})</span> : null}
              {s.fix ? <span className="soft small block">{s.fix}</span> : null}
            </li>
          ))}
          {reasons.map((r, i) => (
            <li key={`reason-${i}`}>
              <Value value={r.reason} /> <span className="meta">· {plural(r.rows, t("row"), t("rows"))}</span>
            </li>
          ))}
        </ul>
      ) : null}
    </Decision>
  );
}
