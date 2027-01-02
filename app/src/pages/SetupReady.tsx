// What setup was given, read in through Build's own calls: each file and system ticked off as it goes, then what the firm
// has now, with what didn't come in and a way to fix it. Going on publishes the model drafted from its systems.

import { useEffect, useRef, useState } from "react";
import { IconCheck, IconFileSpreadsheet } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import { SignedOut, manager, setup as setupApi, tool, type SetupMade } from "../api";
import { describe } from "../load";
import { formatNumber, plural, typePlural } from "../format";
import { t } from "../i18n";
import { defaultJoins } from "./Apps";
import { SheetDrop, bringIn, planned, readiness, type Outcome } from "../components/SheetDrop";
import type { Change } from "./ChangeShared";
import { approveAndPublish, modelChanged } from "./Change";
import { mustApprove } from "./ChangeCheck";
import { LinkButton, Problem } from "../ui";
import { LONGEST_WAIT_MS, type Plan, Line, Panel, useCountUp } from "./SetupFrame";
import { asBase64 } from "../files";

/** A type found: its name, how many records it has, where they came from, and whether it waits in Build. */
type Found = { key: string; name: string; records?: number | null; from: { name: string; logo?: string | null; sheet?: boolean }[] };

/** Something left to do: a file to look at again here, or where else it's done. `fine` when nothing went wrong. */
type Left = { id: string; text: string; href: string; file?: File; fine?: boolean };

/** Something being read: a file, a system, or all the documents, and how much of it there was. */
type Reading = { key: string; name: string; logo?: string; state: "waiting" | "now" | "done" | "bad"; note?: string };

/** What reading it all made: the draft waiting in Build, and what's left. */
type Built = { change?: string; left: Left[] };

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
/** How often the draft is read, and how many reads with nothing running mean no draft follows (no model to draft). */
const EVERY_MS = 2000;
const IDLE_READS = 4;
/** How long a type takes to appear after the one before, so each is seen arriving. */
const ARRIVING_MS = 450;

/** The source a field of a drafted type is read from, as the change says it: "erp · clients.name". */
const sourceOf = (from?: string | null) => (from && from.includes(" · ") ? from.split(" · ")[0] : undefined);

/** An app as Build's Apps lists it, as far as installing it goes. */
type StoreApp = Parameters<typeof defaultJoins>[0] & { app: string; name?: string | null; needs?: string[]; installed?: unknown };

/** The apps that read what was signed in to, each after the ones it needs. */
function inOrder(wanted: string[], store: StoreApp[]): StoreApp[] {
  const ordered: StoreApp[] = [];
  const visit = (id: string, seen: string[]) => {
    const a = store.find((x) => x.app === id);
    if (!a || a.installed || ordered.includes(a) || seen.includes(id)) return;
    for (const need of a.needs ?? []) visit(need, [...seen, id]);
    ordered.push(a);
  };
  for (const id of wanted) visit(id, []);
  return ordered;
}

/** Reading what was given, each thing ticked off, then what the firm has now. `onNext` goes on with setup once what was
 * drafted is live, and `onOpen` leaves it for the page that changes something. */
export function BuildingStep({ plan, onNext, onOpen }: { plan: Plan; onNext: () => void; onOpen: (to: string) => void }) {
  const [found, setFound] = useState<Found[]>([]);
  const [reading, setReading] = useState<Reading[]>(() => [
    ...plan.connected.map((c) => ({ key: c.name, name: c.system, logo: c.logo, state: "waiting" as const })),
    ...plan.sheets.map((s) => ({ key: s.key, name: s.file.name, state: "waiting" as const })),
    ...(plan.papers.length ? [{ key: "papers", name: plan.papers.length === 1 ? plan.papers[0].name : plural(plan.papers.length, t("document"), t("documents")), state: "waiting" as const }] : []),
  ]);
  const [waiting, setWaiting] = useState(false);
  const [built, setBuilt] = useState<Built>();
  const [looking, setLooking] = useState<Left>();
  // The model as it was drafted, until it's published.
  const [drafted, setDrafted] = useState<Change>();
  const [publishing, setPublishing] = useState(false);
  const [problem, setProblem] = useState<string>();
  const connected = useRef<SetupMade[]>([]);
  const ran = useRef(false);
  const stop = useRef(false);
  const shown = useRef<Found[]>([]);

  useEffect(() => {
    if (ran.current) return;
    ran.current = true;
    const left: Left[] = [];
    const data = connected.current;
    const mark = (key: string, state: Reading["state"], note?: string) => setReading((now) => now.map((r) => (r.key === key ? { ...r, state, note } : r)));
    // Types arrive one after another, however many a read found at once.
    let queue = Promise.resolve();
    const arrive = (f: Found) => {
      queue = queue.then(async () => {
        if (shown.current.some((x) => x.key === f.key)) {
          shown.current = shown.current.map((x) => (x.key === f.key ? f : x));
        } else {
          shown.current = [...shown.current, f];
          await wait(ARRIVING_MS);
        }
        setFound(shown.current);
      });
    };
    const run = async () => {
      // The apps that read what was signed in to go first, then files, and the draft last, so it starts from all of them.
      let installed = 0;
      const byApp = plan.connected.filter((c) => c.app);
      if (byApp.length) {
        for (const c of byApp) mark(c.name, "now");
        const failed = new Set<string>();
        try {
          const store = ((await manager.apps()) as { apps: StoreApp[] }).apps;
          for (const a of inOrder(byApp.map((c) => c.app!), store)) {
            const name = a.name ?? a.app;
            try {
              // Read fresh, since an app installed just before may now hold one of its types' names.
              const fresh = ((await manager.apps()) as { apps: StoreApp[] }).apps.find((s) => s.app === a.app);
              const result = await manager.appChange({ install_app: a.app, joins: fresh ? defaultJoins(fresh) : undefined, publish: true });
              if (result.published && !result.published.error) installed += 1;
              else {
                failed.add(a.app);
                left.push({ id: `app:${a.app}`, text: t("{app} waits in Build", { app: name }), href: result.name ? `/build/changes/${encodeURIComponent(result.name)}` : "/build/changes" });
              }
            } catch (error) {
              failed.add(a.app);
              left.push({ id: `app:${a.app}`, text: `${name}: ${describe(error)}`, href: "/build/apps" });
            }
          }
        } catch (error) {
          for (const c of byApp) failed.add(c.app!);
          left.push({ id: "apps", text: describe(error), href: "/build/apps" });
        }
        for (const c of byApp) {
          mark(c.name, failed.has(c.app!) ? "bad" : "done");
          data.push({ what: "connect", names: [c.system], state: "live" });
        }
      }

      // Spreadsheets go in as Build's drop planned them, each counted in as its type. One that needs a look, or that
      // Sepia couldn't take, is left for Uploads.
      const created = new Set<string>();
      for (const item of plan.sheets) {
        mark(item.key, "now");
        let now = item.state === "reading" ? { ...item, ...(await planned(item)) } : item;
        if (readiness(now) === "ready") {
          // It was planned before the apps were picked, so one may have brought the type it belongs in.
          now = await bringIn(now, created, installed > 0);
        }
        if (now.state === "done" && now.outcome) {
          mark(item.key, "done", plural(now.outcome.done, t("row"), t("rows")));
          arrive({ key: `sheet:${now.key}`, name: typePlural(now.outcome.type), records: now.outcome.done, from: [{ name: now.file.name, sheet: true }] });
          data.push({ what: "import", names: [now.file.name], count: now.outcome.done, state: "live" });
          if (now.outcome.left.length) left.push({ id: `sheet:${now.key}`, text: t("{file}: {n} rows weren't made", { file: now.file.name, n: now.outcome.left.length }), href: "/build/data?view=uploads" });
        } else {
          mark(item.key, readiness(now) === "nothing" ? "done" : "bad");
          if (readiness(now) !== "nothing" || !now.checked) left.push({ id: `sheet:${now.key}`, text: now.problem ? `${now.file.name}: ${now.problem}` : t("{file} needs a look", { file: now.file.name }), href: "/build/data?view=uploads", file: now.file });
        }
      }

      // Documents, now that the types they may be of are in. Each is kept and read, and waits in Uploads for a person to accept.
      const papers = [...plan.papers];
      if (papers.length) mark("papers", "now");
      let kept = 0;
      const readPapers = async () => {
        for (let file = papers.shift(); file; file = papers.shift()) {
          const name = file.name;
          try {
            await tool("drop_file", { name, content_base64: await asBase64(file) });
            kept += 1;
            if (plan.papers.length > 1) mark("papers", "now", t("{n} of {all}", { n: kept, all: plan.papers.length }));
          } catch (error) {
            left.push({ id: `pdf:${name}`, text: `${name}: ${describe(error)}`, href: "/build/data?view=uploads" });
          }
        }
      };
      await Promise.all([readPapers(), readPapers()]);
      if (plan.papers.length) mark("papers", kept ? "done" : "bad");
      if (kept) left.push({ id: "pdfs", text: t("{documents} to review", { documents: plural(kept, t("document"), t("documents")) }), href: "/build/data?view=uploads", fine: true });

      // The model, drafted from every system Sepia reads, as one change, which waits in Build.
      const read = plan.connected.filter((c) => !c.app);
      let change: string | undefined;
      if (read.length) {
        const names = read.map((c) => c.name).join(", ");
        for (const c of read) mark(c.name, "now", t("Reading"));
        const say = (state: Reading["state"], note?: string) => read.forEach((c) => mark(c.name, state, note));
        try {
          const started = (await manager.fromLive({
            grow: `Model what ${names} hold${read.length === 1 ? "s" : ""}.`,
            sources: read.map((c) => ({ name: c.name, connector: c.connector, ...(c.preset ? { preset: c.preset } : {}), every_minutes: 60 })),
          })) as { name: string };
          change = started.name;
          data.push({ what: "connect", names: read.map((c) => c.name), state: "waiting" });
          setWaiting(true);
          const began = Date.now();
          let idle = 0;
          let misses = 0;
          while (!stop.current && Date.now() - began < LONGEST_WAIT_MS) {
            await wait(EVERY_MS);
            let c: Change;
            try {
              c = (await tool("change", { name: change })) as Change;
              misses = 0;
            } catch (error) {
              if (error instanceof SignedOut || (misses += 1) >= 3) throw error;
              continue;
            }
            for (const p of c.parts.filter((p) => p.kind === "type" && (p.change === "new" || p.change === "changed"))) {
              const sources = [...new Set(p.lines.map((l) => sourceOf(l.from)).filter((s): s is string => Boolean(s)))];
              const from = sources.map((s) => {
                const its = read.find((r) => r.name === s);
                return { name: s, logo: its?.logo };
              });
              arrive({ key: `type:${p.part}`, name: typePlural(p.part), records: p.tried?.records, from: from.length ? from : read.length === 1 ? [{ name: read[0].name, logo: read[0].logo }] : [] });
            }
            if (c.failed) {
              left.push({ id: "draft", text: t("Drafting your model stopped. See why in Build."), href: `/build/changes/${encodeURIComponent(change)}` });
              break;
            }
            if (c.working) {
              idle = 0;
              say("now", c.working.step === "profile" ? t("Reading") : t("Working out what it holds"));
            } else if (c.drafted.at) {
              setDrafted(c);
              say("done");
              break;
            } else if ((idle += 1) >= IDLE_READS) {
              // Read, with no model to draft from it: it waits in Build to be drafted.
              break;
            }
          }
        } catch (error) {
          left.push({ id: "draft", text: `${t("Your model")}: ${describe(error)}`, href: change ? `/build/changes/${encodeURIComponent(change)}` : "/build/data" });
        }
        setReading((now) => now.map((r) => (r.state === "now" ? { ...r, state: "bad", note: undefined } : r)));
        setWaiting(false);
      }
      await queue;

      if (data.length) await setupApi.change({ do: "data", made: data }).catch((error) => left.push({ id: "setup", text: describe(error), href: "/" }));
      setBuilt({ change, left });
    };
    void run();
    // Once, as Building opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // A file that needed a look, brought in here: it joins the rest, and Home no longer lists the data as left.
  const fixed = (item: Left, outcome: Outcome) => {
    setBuilt((now) => (now ? { ...now, left: now.left.filter((l) => l.id !== item.id) } : now));
    setFound((now) => [...now.filter((f) => f.key !== item.id), { key: item.id, name: typePlural(outcome.type), records: outcome.done, from: [{ name: item.file!.name, sheet: true }] }]);
    void setupApi.change({ do: "data", made: [{ what: "import", names: [item.file!.name], count: outcome.done, state: "live" }] }).catch(() => undefined);
  };

  const ready = drafted && drafted.state === "drafted" && !mustApprove(drafted) && !drafted.touches?.above;
  // Going on takes what's shown as it is: the draft is approved and published, which starts reading its records.
  const start = async () => {
    if (!ready) return onNext();
    setPublishing(true);
    setProblem(undefined);
    try {
      await approveAndPublish(drafted);
      const live = connected.current.map((m) => (m.what === "connect" ? { ...m, state: "live" as const } : m));
      await setupApi.change({ do: "data", made: live }).catch(() => undefined);
      modelChanged();
      onNext();
    } catch (error) {
      setProblem(describe(error));
      // Somebody may have to look at it again, so it's read as it is now.
      tool("change", { name: drafted.name }).then((c) => setDrafted(c as Change), () => undefined);
    } finally {
      setPublishing(false);
    }
  };

  const all = found.reduce((n, f) => n + (f.records ?? 0), 0);
  const line = found.length
    ? [plural(found.length, t("type"), t("types")), all ? plural(all, t("record"), t("records")) : undefined].filter(Boolean).join(" · ")
    : built?.left.some((l) => l.fine) ? t("Your files are in") : t("Some of it needs a look");
  return (
    <Panel
      at="data"
      title={t("Your business")}
      line={line}
      busy={built ? publishing && t("Starting…") : t("Reading your data")}
      mark="done"
      onGo={() => void start()}
      onLater={waiting ? () => { stop.current = true; } : undefined}
    >
      {built ? null : (
        <ul className="wizard-queue" aria-label={t("Your data")}>
          {reading.map((r) => (
            <li key={r.key} className={r.state} data-reading={r.state}>
              <span>
                <span className="st">{r.state === "done" ? <IconCheck size={12} aria-label={t("Done")} /> : null}</span>
                {r.logo ? <Logo name={r.logo} /> : null}
                <span className="grow">{r.name}</span>
                <span className="meta">{r.state === "bad" ? t("Needs a look") : r.note}</span>
              </span>
            </li>
          ))}
        </ul>
      )}
      {built && found.length ? (
        <div className="wizard-found" data-found={found.length}>
          {found.map((f) => <TypeCard key={f.key} found={f} />)}
        </div>
      ) : null}
      {built?.left.length ? (
        <div className="wizard-left">
          {built.left.map((l) => (
            <Line key={l.id} bad={!l.fine} data={l.id}>
              <a href={l.href} onClick={(e) => { e.preventDefault(); if (l.file) setLooking(l); else onOpen(l.href); }}>{l.text}</a>
            </Line>
          ))}
        </div>
      ) : null}
      <Problem>{problem}</Problem>
      {looking?.file ? <SheetDrop files={[looking.file]} onClose={() => setLooking(undefined)} onImported={(_, outcome) => fixed(looking, outcome)} /> : null}
      {built && found.length ? (
        <p className="ui-hint"><LinkButton onClick={() => onOpen(built.change ? `/build/changes/${encodeURIComponent(built.change)}` : "/build/model")}>{t("Change something")}</LinkButton></p>
      ) : null}
    </Panel>
  );
}

/** A type as it's found: its name, its count counting up to what the engine said, and where it came from. */
function TypeCard({ found }: { found: Found }) {
  const to = found.records ?? undefined;
  const n = useCountUp(to, 1100);
  return (
    <div className="wizard-type" data-type={found.key}>
      <b>{found.name}</b>
      {to !== undefined ? <span className="n">{formatNumber(n)}</span> : null}
      {found.from.length ? (
        <span className="from meta">
          {found.from.map((f) => (f.sheet ? <IconFileSpreadsheet key={f.name} size={14} aria-hidden="true" /> : f.logo ? <Logo key={f.name} name={f.logo} /> : null))}
          {found.from.map((f) => f.name).join(", ")}
        </span>
      ) : null}
    </div>
  );
}
