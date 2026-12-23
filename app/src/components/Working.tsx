// The sign in the frame that Sepia is working in the background: a soft pulsing mark by the account menu, with
// what's in progress in a few words, or how many things are. It opens a small list of each job, with how far it has
// got, which AI is on it, and where its result will be. A job that ends says Done for a moment, then the sign fades;
// one that stopped says so until it's looked at. It reads `working` again when a `work` notice comes, and only polls
// while the live updates are down and something is in progress.

import { useCallback, useEffect, useRef, useState } from "react";
import { IconAlertTriangle, IconCheck, IconSparkles } from "@tabler/icons-react";
import { tool } from "../api";
import { useIsLive, useLive } from "../events";
import { t } from "../i18n";
import { Link } from "../router";
import { Popover } from "../ui";
import { detail, frameLabel, isFailed, isRunning, percent, problem, what, where, type Job, type Working as Read } from "../working";

/** How long Done shows before the sign fades. */
const DONE_MS = 6000;
/** How often it reads again while the live updates are down and something is in progress. */
const POLL_MS = 5000;

/** How many jobs that ended the list shows, under what's in progress. */
const ENDED_SHOWN = 3;

const SEEN = (person: string) => `sepia.working.seen:${person}`;

/** The stopped jobs this person has looked at, on this browser, so each says it stopped until then. */
function loadSeen(person: string): string[] {
  try {
    const parsed = JSON.parse(window.localStorage.getItem(SEEN(person)) ?? "[]");
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === "string").slice(-50) : [];
  } catch {
    return [];
  }
}

function saveSeen(person: string, seen: string[]) {
  try {
    window.localStorage.setItem(SEEN(person), JSON.stringify(seen.slice(-50)));
  } catch {
    // A browser that keeps nothing says it again after a reload.
  }
}

function useWorking(): Job[] {
  const [jobs, setJobs] = useState<Job[]>([]);
  const live = useIsLive();
  const latest = useRef(0);
  const read = useCallback(() => {
    const asked = ++latest.current;
    tool("working", {}).then(
      (r) => {
        if (asked === latest.current) setJobs(((r as Read).jobs ?? []) as Job[]);
      },
      () => undefined,
    );
  }, []);
  useEffect(read, [read]);
  useLive({ kinds: ["work"] }, read);
  const busy = jobs.some(isRunning);
  useEffect(() => {
    if (live || !busy) return;
    const every = window.setInterval(read, POLL_MS);
    return () => window.clearInterval(every);
  }, [live, busy, read]);
  return jobs;
}

function JobRow({ job }: { job: Job }) {
  const p = percent(job);
  const go = where(job);
  const failed = isFailed(job);
  return (
    <li className={`work-job${failed ? " stopped" : ""}`} data-job={job.kind} data-state={isRunning(job) ? "working" : failed ? "stopped" : "done"}>
      <div className="work-job-head">
        <span className="work-job-what">{what(job)}</span>
        {failed ? <IconAlertTriangle size={14} className="work-job-alert" aria-hidden="true" /> : isRunning(job) ? null : <IconCheck size={14} className="work-job-ok" aria-hidden="true" />}
      </div>
      {job.title ? <div className="work-job-title" data-said>{job.title}</div> : null}
      {p !== undefined && isRunning(job) ? (
        <div className="work-bar" role="progressbar" aria-valuenow={p} aria-valuemin={0} aria-valuemax={100} aria-label={what(job)}>
          <span style={{ width: `${p}%` }} />
        </div>
      ) : null}
      <div className="work-job-meta">
        {job.model && isRunning(job) ? (
          <span className="work-job-model">
            <IconSparkles size={12} aria-hidden="true" />
            {t("AI model {model}", { model: job.model })}
          </span>
        ) : null}
        <span>{detail(job)}</span>
      </div>
      {failed && problem(job) ? <p className="work-job-problem">{problem(job)}</p> : null}
      {go ? (
        <Link href={go.href} className="work-job-link">
          {go.label}
        </Link>
      ) : null}
    </li>
  );
}

export function WorkingSign({ person }: { person: string }) {
  const jobs = useWorking();
  const [open, setOpen] = useState(false);
  const [seen, setSeen] = useState<string[]>(() => loadSeen(person));
  const [done, setDone] = useState<Job | undefined>();
  const wasRunning = useRef<Set<string>>(new Set());

  useEffect(() => setSeen(loadSeen(person)), [person]);

  // A job seen in progress that has now ended well says Done for a moment, with where its result is.
  useEffect(() => {
    const before = wasRunning.current;
    const ended = jobs.find((j) => before.has(j.id) && !isRunning(j) && j.ok && where(j));
    wasRunning.current = new Set(jobs.filter(isRunning).map((j) => j.id));
    if (!ended) return;
    setDone(ended);
    const timer = window.setTimeout(() => setDone(undefined), DONE_MS);
    return () => window.clearTimeout(timer);
  }, [jobs]);

  const running = jobs.filter(isRunning);
  const stopped = jobs.filter((j) => isFailed(j) && !seen.includes(j.id));
  const shown = running.length > 0 || stopped.length > 0 || done !== undefined;

  const look = (now: boolean) => {
    setOpen(now);
    if (now && stopped.length) {
      const next = [...seen, ...stopped.map((j) => j.id)];
      setSeen(next);
      saveSeen(person, next);
    }
  };

  if (!shown && !open) return null;

  // Done, with nothing else going on, is a link to the result. It says so for its moment even if another job stopped
  // before it: that one shows again after.
  const go = done ? where(done) : undefined;
  if (running.length === 0 && done && go && !open) {
    return (
      <Link href={go.href} className="frame-btn work-sign done" aria-live="polite" data-tip={go.label} data-tip-below>
        <IconCheck size={14} aria-hidden="true" />
        <span className="work-sign-label">{t("Done")}</span>
      </Link>
    );
  }

  const label = running.length ? frameLabel(running) : stopped.length ? t("Didn't finish") : t("Done");
  // The one job's progress stays in sight however long its name.
  const one = running.length === 1 ? running[0]! : undefined;
  const p = one ? percent(one) : undefined;
  const words = one ? what(one) : label;
  const mark = running.length ? <span className="work-pulse" aria-hidden="true" /> : stopped.length ? <IconAlertTriangle size={14} aria-hidden="true" /> : <IconCheck size={14} aria-hidden="true" />;
  const tone = running.length ? "" : stopped.length ? " stopped" : " done";
  // What's in progress, then the last few that ended.
  // A file read or drafted from well was answered where it was dropped, so it isn't listed once it's over.
  const ended = jobs.filter((j) => !isRunning(j) && (isFailed(j) || !(j.kind === "file_read" || j.kind === "file_draft" || j.kind === "pdf_read")));
  const list = [...running, ...ended.slice(0, ENDED_SHOWN)];
  return (
    <Popover
      open={open}
      onOpenChange={look}
      align="end"
      width={340}
      trigger={
        <button type="button" className={`frame-btn work-sign${tone}`} aria-label={label}>
          {mark}
          <span className="work-sign-label">{words}</span>
          {p !== undefined ? <span className="work-sign-pct num">{p}%</span> : null}
        </button>
      }
    >
      <div className="work-pop" aria-label={t("In the background")}>
        <div className="work-pop-head">{t("In the background")}</div>
        {list.length ? (
          <ul className="work-jobs">
            {list.map((job) => (
              <JobRow key={job.id} job={job} />
            ))}
          </ul>
        ) : (
          <p className="work-job-meta">{t("Nothing in progress.")}</p>
        )}
      </div>
    </Popover>
  );
}
