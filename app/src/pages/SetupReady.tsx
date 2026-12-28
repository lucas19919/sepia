// Setup's end: what was picked goes live through Build's own calls, each type shown as the engine says it's in, and what
// didn't come in with a way to fix it. The model drafted from it is drawn, and publishing it is the last step.

import { useEffect, useRef, useState } from "react";
import { IconFileSpreadsheet } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import { SignedOut, mailServer, manager, managed, setup as setupApi, tool, type Me, type SetupMade } from "../api";
import { describe } from "../load";
import { formatNumber, plural, typePlural } from "../format";
import { t } from "../i18n";
import { defaultJoins } from "./Apps";
import { SheetDrop, bringIn, planned, readiness, type Outcome } from "../components/SheetDrop";
import type { Change } from "./ChangeShared";
import { approveAndPublish, modelChanged } from "./Change";
import { ChangeMap } from "./ChangeParts";
import { mustApprove } from "./ChangeCheck";
import { Button } from "../ui";
import { LONGEST_WAIT_MS, type Plan, appName, BrandMark, Foot, Line, useCountUp } from "./SetupFrame";
import { firstName } from "../people";
import { asBase64 } from "../files";

/** A type found: its name, how many records it has, where they came from, and whether it waits in Build. */
export type Found = { key: string; name: string; records?: number | null; from: { name: string; logo?: string | null; sheet?: boolean }[] };

/** Something left to do: a file to look at again here, or where else it's done. `fine` when nothing went wrong. */
type Left = { id: string; text: string; href: string; file?: File; fine?: boolean };

/** What Building made: the draft waiting in Build, the apps that are in, and what's left. */
type Built = { change?: string; apps: string[]; left: Left[] };

/** How tall the model is drawn, so its buttons are in view with it. */
const MAP_HEIGHT = 380;

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
/** How often the draft is read, and how many reads with nothing running mean no draft follows (no model to draft). */
const EVERY_MS = 2000;
const IDLE_READS = 4;
/** How long a type takes to appear after the one before, so each is seen arriving. */
const ARRIVING_MS = 450;

/** The source a field of a drafted type is read from, as the change says it: "erp · clients.name". */
const sourceOf = (from?: string | null) => (from && from.includes(" · ") ? from.split(" · ")[0] : undefined);

/** Building the firm: everything picked goes live, and the model is drafted, each type appearing as it's found. The whole
 * model is drawn then, to publish from here. Then it says it's done, and `onOpen` goes on from there. */
export function BuildingStep({ me, firm, person, plan, onOpen }: { me: Me; firm?: string; person?: string; plan: Plan; onOpen: (to?: string) => void }) {
  const [found, setFound] = useState<Found[]>([]);
  const [going, setGoing] = useState<string>(t("Starting"));
  const [waiting, setWaiting] = useState(false);
  const [built, setBuilt] = useState<Built>();
  const [looking, setLooking] = useState<Left>();
  // The model as it was drafted, until it's published, and the type picked on it.
  const [drafted, setDrafted] = useState<Change>();
  const [picked, setPicked] = useState<string>();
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
    const apps: SetupMade[] = [];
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
      // Apps first, then the systems Sepia runs, then spreadsheets, and the draft last, so it starts from all of them.
      const installed: string[] = [];
      for (const a of plan.apps) {
        setGoing(t("Installing {app}", { app: appName(a) }));
        try {
          // Read fresh, since an app installed just before may now hold one of its types' names.
          const fresh = ((await manager.apps()) as { apps: Parameters<typeof defaultJoins>[0][] }).apps.find((s) => s.app === a.app);
          const result = await manager.appChange({ install_app: a.app, joins: fresh ? defaultJoins(fresh) : undefined, publish: true });
          if (result.published && !result.published.error) installed.push(appName(a));
          else left.push({ id: `app:${a.app}`, text: t("{app} waits in Build", { app: appName(a) }), href: result.name ? `/build/changes/${encodeURIComponent(result.name)}` : "/build/changes" });
        } catch (error) {
          left.push({ id: `app:${a.app}`, text: `${appName(a)}: ${describe(error)}`, href: "/build/apps" });
        }
      }
      if (installed.length) apps.push({ what: "apps", names: installed, state: "live" });
      const systems: string[] = [];
      const toFinish: string[] = [];
      if (plan.backups) {
        setGoing(t("Setting up Backups"));
        try {
          const result = await manager.appChange({ install_app: "backups", publish: true });
          if (result.published && !result.published.error) {
            left.push({ id: "backups", text: t("Set Backups' recovery key"), href: "/apps/backups?sheet=key" });
            toFinish.push(t("Backups"));
          } else {
            left.push({ id: "backups", text: t("Backups waits in Build"), href: "/build/changes" });
          }
        } catch (error) {
          left.push({ id: "backups", text: `${t("Backups")}: ${describe(error)}`, href: "/build/systems/backups" });
        }
      }
      if (plan.mail) {
        setGoing(t("Setting up Mail & Calendar"));
        try {
          await mailServer.turnOn(plan.mail);
          left.push({ id: "mail", text: t("Set the DNS records for {domain}", { domain: plan.mail }), href: "/build/systems/mail" });
          toFinish.push(t("Mail & Calendar"));
        } catch (error) {
          left.push({ id: "mail", text: `${t("Mail & Calendar")}: ${describe(error)}`, href: "/build/systems/mail" });
        }
      }
      if (plan.storage) {
        setGoing(t("Setting up Cloud storage"));
        try {
          const result = (await managed.turnOn("garage", { name: "files", capability: "blob_store", settings: { gigabytes: 100 } })) as { ok?: boolean; message?: string; fix?: string };
          if (result.ok === false) left.push({ id: "storage", text: [t("Cloud storage:"), result.message, result.fix].filter(Boolean).join(" "), href: "/build/systems/storage" });
          else systems.push(t("Cloud storage"));
        } catch (error) {
          left.push({ id: "storage", text: `${t("Cloud storage")}: ${describe(error)}`, href: "/build/systems/storage" });
        }
      }
      if (systems.length) apps.push({ what: "systems", names: systems, state: "live" });
      if (toFinish.length) apps.push({ what: "systems", names: toFinish, state: "waiting" });

      // Spreadsheets go in as Build's drop planned them, each counted in as its type. One that needs a look, or that
      // Sepia couldn't take, is left for Uploads.
      const created = new Set<string>();
      for (const item of plan.sheets) {
        let now = item.state === "reading" ? { ...item, ...(await planned(item)) } : item;
        if (readiness(now) === "ready") {
          setGoing(t("Importing {file}", { file: now.file.name }));
          // It was planned before the apps were picked, so one may have brought the type it belongs in.
          now = await bringIn(now, created, installed.length > 0);
        }
        if (now.state === "done" && now.outcome) {
          arrive({ key: `sheet:${now.key}`, name: typePlural(now.outcome.type), records: now.outcome.done, from: [{ name: now.file.name, sheet: true }] });
          data.push({ what: "import", names: [now.file.name], count: now.outcome.done, state: "live" });
          if (now.outcome.left.length) left.push({ id: `sheet:${now.key}`, text: t("{file}: {n} rows weren't made", { file: now.file.name, n: now.outcome.left.length }), href: "/build/data?view=uploads" });
        } else {
          if (readiness(now) !== "nothing" || !now.checked) left.push({ id: `sheet:${now.key}`, text: now.problem ? `${now.file.name}: ${now.problem}` : t("{file} needs a look", { file: now.file.name }), href: "/build/data?view=uploads", file: now.file });
        }
      }

      // PDFs, now that the types they may be of are in. Each is kept and read, and waits in Uploads for a person to accept.
      const papers = [...plan.papers];
      let kept = 0;
      const readPapers = async () => {
        for (let file = papers.shift(); file; file = papers.shift()) {
          const name = file.name;
          setGoing(t("Reading {names}", { names: name }));
          try {
            await tool("drop_file", { name, content_base64: await asBase64(file) });
            kept += 1;
          } catch (error) {
            left.push({ id: `pdf:${name}`, text: `${name}: ${describe(error)}`, href: "/build/data?view=uploads" });
          }
        }
      };
      await Promise.all([readPapers(), readPapers()]);
      if (kept) left.push({ id: "pdfs", text: t("{pdfs} to review", { pdfs: plural(kept, "PDF", t("PDFs")) }), href: "/build/data?view=uploads", fine: true });

      // The model, drafted from every system Sepia reads, as one change, which waits in Build.
      const read = plan.connected.filter((c) => !c.app);
      for (const c of plan.connected.filter((c) => c.app)) data.push({ what: "connect", names: [c.system], state: "live" });
      let change: string | undefined;
      if (read.length) {
        const names = read.map((c) => c.name).join(", ");
        setGoing(t("Reading {names}", { names }));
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
              setGoing(c.working.step === "profile" ? t("Reading {names}", { names }) : t("Drafting your model"));
            } else if (c.drafted.at) {
              setDrafted(c);
              break;
            } else if ((idle += 1) >= IDLE_READS) {
              // Read, with no model to draft from it: it waits in Build to be drafted.
              break;
            }
          }
        } catch (error) {
          left.push({ id: "draft", text: `${t("Your model")}: ${describe(error)}`, href: change ? `/build/changes/${encodeURIComponent(change)}` : "/build/data" });
        }
        setWaiting(false);
      }
      await queue;

      // What was set up is kept for Home, and what was left for later stays in Home's popup.
      setGoing(t("Finishing"));
      try {
        if (data.length) await setupApi.change({ do: "data", made: data });
        if (apps.length) await setupApi.change({ do: "apps", made: apps });
        const now = await setupApi.read().catch(() => undefined);
        if (now?.left.length) await setupApi.change({ do: "skip" });
      } catch (error) {
        left.push({ id: "setup", text: describe(error), href: "/" });
      }
      setBuilt({ change, apps: [...installed, ...systems], left });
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

  // Approves and publishes the model from here, which starts reading its records.
  const publish = async () => {
    setPublishing(true);
    setProblem(undefined);
    try {
      await approveAndPublish(drafted!);
      setDrafted(undefined);
      setBuilt((now) => (now ? { ...now, change: undefined } : now));
      const live = connected.current.map((m) => (m.what === "connect" ? { ...m, state: "live" as const } : m));
      void setupApi.change({ do: "data", made: live }).catch(() => undefined);
      modelChanged();
    } catch (error) {
      setProblem(describe(error));
      // Somebody may have to look at it again, so it's read as it is now.
      tool("change", { name: drafted!.name }).then((c) => setDrafted(c as Change), () => undefined);
    } finally {
      setPublishing(false);
    }
  };

  const model = built && drafted && drafted.map.types.length ? drafted : undefined;
  const ready = model && model.state === "drafted" && !mustApprove(model) && !model.touches?.above;
  const review = built?.change ? `/build/changes/${encodeURIComponent(built.change)}` : undefined;
  return (
    <>
      <div className="wizard-head">
        <BrandMark state={built ? "done" : "working"} />
        <h1 className="wizard-title">{!built ? t("Building {name}", { name: firm || "Sepia" }) : model ? t("Your model") : person ? t("Welcome, {name}", { name: firstName(person) }) : t("Welcome to Sepia")}</h1>
        {built ? null : <p role="status">{going}</p>}
      </div>
      {model ? (
        <div data-model={model.map.types.length}>
          <ChangeMap me={me} c={model} selected={picked} onSelect={setPicked} height={MAP_HEIGHT} />
        </div>
      ) : null}
      {found.length && !model ? (
        <div className="wizard-found" data-found={found.length}>
          {found.map((f) => <TypeCard key={f.key} found={f} />)}
        </div>
      ) : null}
      {built && (built.apps.length || built.left.length) ? (
        <div className="wizard-left">
          {built.apps.length ? <Line data="apps">{t("{names} installed", { names: built.apps.join(", ") })}</Line> : null}
          {built.left.map((l) => (
            <Line key={l.id} bad={!l.fine} data={l.id}>
              <a href={l.href} onClick={(e) => { e.preventDefault(); if (l.file) setLooking(l); else onOpen(l.href); }}>{l.text}</a>
            </Line>
          ))}
        </div>
      ) : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {looking?.file ? <SheetDrop files={[looking.file]} onClose={() => setLooking(undefined)} onImported={(_, outcome) => fixed(looking, outcome)} /> : null}
      <Foot>
        {waiting ? <Button variant="ghost" onClick={() => { stop.current = true; }} data-dont-wait="">{t("Don't wait")}</Button> : null}
        {review ? <Button disabled={publishing} onClick={() => onOpen(review)} data-review="">{t("Review your model")}</Button> : null}
        {ready ? (
          <Button variant="primary" disabled={publishing} onClick={publish} data-publish="">{publishing ? t("Publishing…") : t("Approve and publish")}</Button>
        ) : built ? (
          <Button variant="primary" onClick={() => onOpen()} data-open="">{t("Continue to Sepia")}</Button>
        ) : null}
      </Foot>
    </>
  );
}

/** A type as it's found: its name, its count counting up to what the engine said, and where it came from. */
function TypeCard({ found }: { found: Found }) {
  const to = found.records ?? undefined;
  const n = useCountUp(to, 1100);
  return (
    <div className="card wizard-type" data-type={found.key}>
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
