// What Sepia is working on in the background, as the engine's `working` read lists it, and how the frame
// says it: a short label for the sign by the account menu, and for each job what it is, how far it has got when that's
// known, which AI is on it, and where its result will be. Only the reader's own jobs, and those they may see, come back.

import { ago, formatNumber, typePlural } from "./format";
import { t } from "./i18n";

export type JobKind = "file_read" | "pdf_read" | "file_draft" | "import" | "draft" | "read" | "sync";

export type Job = {
  id: string;
  kind: JobKind;
  /** The spreadsheet or PDF, for the person's own. */
  file?: string;
  /** The type an import fills. */
  type?: string | null;
  /** The change a draft or a read is for, and what it's called. */
  change?: string;
  title?: string;
  /** The AI model working on it, when one is. */
  model?: string | null;
  /** Real progress only: rows of the file an import has got through. */
  progress?: { done: number; of: number } | null;
  /** Milliseconds since 1970. */
  started: number;
  finished?: number | null;
  ok?: boolean | null;
  outcome?: { made?: number; waiting?: number; refused?: number; problem?: { message?: string; fix?: string | null } } | null;
};

export type Working = { jobs: Job[]; running: number };

export const isRunning = (job: Job) => job.finished == null;
export const isFailed = (job: Job) => job.finished != null && job.ok === false;

/** How far along it is, in whole percent, when that's known. */
export function percent(job: Job): number | undefined {
  const p = job.progress;
  if (!p || p.of <= 0) return undefined;
  return Math.min(100, Math.floor((p.done / p.of) * 100));
}

/** What it is, in a few words: "Importing 665 leads", "Drafting from leads.csv", or once it's done, "Imported 665 leads". */
export function what(job: Job): string {
  if (job.finished != null && job.ok) return whatWasDone(job);
  switch (job.kind) {
    case "file_read":
    case "pdf_read":
      return t("Reading {file}", { file: job.file ?? "" });
    case "file_draft":
      return t("Drafting from {file}", { file: job.file ?? "" });
    case "import":
      return job.type && job.progress?.of
        ? t("Importing {n} {types}", { n: formatNumber(job.progress.of), types: typePlural(job.type).toLowerCase() })
        : t("Importing {file}", { file: job.file ?? "" });
    case "draft":
      return t("Drafting a change");
    case "read":
      return t("Reading sources for a change");
    case "sync":
      return t("Syncing sources");
  }
}

function whatWasDone(job: Job): string {
  switch (job.kind) {
    case "file_read":
    case "pdf_read":
      return t("Read {file}", { file: job.file ?? "" });
    case "file_draft":
      return t("Drafted from {file}", { file: job.file ?? "" });
    case "import":
      return job.type && job.progress?.of
        ? t("Imported {n} {types}", { n: formatNumber(job.progress.of), types: typePlural(job.type).toLowerCase() })
        : t("Imported {file}", { file: job.file ?? "" });
    case "draft":
      return t("Drafted a change");
    case "read":
      return t("Read sources for a change");
    case "sync":
      return t("Synced sources");
  }
}

/** The frame's label for what's in progress: the one job, with its progress, or how many. */
export function frameLabel(running: Job[]): string {
  if (running.length === 1) {
    const job = running[0]!;
    const p = percent(job);
    return p === undefined ? what(job) : `${what(job)} · ${p}%`;
  }
  return t("{n} things in progress", { n: running.length });
}

/** Where its result will be, or where to fix it, if anywhere: the type's list, the change, Sources. A spreadsheet
 * read or drafted from is answered in the dialog it was dropped on. */
export function where(job: Job): { href: string; label: string } | undefined {
  switch (job.kind) {
    case "import":
      if (job.outcome?.waiting && !job.outcome.made) return { href: "/decisions", label: t("Open Decisions") };
      return job.type ? { href: `/explore/${encodeURIComponent(job.type)}`, label: t("Open {types}", { types: typePlural(job.type).toLowerCase() }) } : undefined;
    case "draft":
    case "read":
      return job.change ? { href: `/build/changes/${encodeURIComponent(job.change)}`, label: t("Open the change") } : undefined;
    case "sync":
      return { href: "/build/data", label: t("Open sources") };
    default:
      return undefined;
  }
}

/** One line under a job: how far, or how it ended, and when. */
export function detail(job: Job, now = Date.now()): string {
  const at = (ms: number) => ago(new Date(ms).toISOString(), now);
  if (isRunning(job)) {
    const p = percent(job);
    const started = t("Started {ago}", { ago: at(job.started) });
    return p === undefined ? started : `${p}% · ${started}`;
  }
  if (isFailed(job)) return t("Stopped {ago}", { ago: at(job.finished!) });
  const parts: string[] = [];
  if (job.kind === "import" && job.outcome) {
    if (job.outcome.made) parts.push(t("{n} made", { n: formatNumber(job.outcome.made) }));
    if (job.outcome.waiting) parts.push(t("{n} wait for a decision", { n: formatNumber(job.outcome.waiting) }));
  }
  parts.push(t("Done {ago}", { ago: at(job.finished!) }));
  return parts.join(" · ");
}

/** What a job that stopped says went wrong, in Sepia's words, when it says more than that it stopped: an import's own
 * refusal. A change's or a sync's reason is where its link goes. */
export function problem(job: Job): string | undefined {
  const said = job.outcome?.problem;
  if (said?.message) return said.fix ? `${said.message} ${said.fix}` : said.message;
  return undefined;
}
