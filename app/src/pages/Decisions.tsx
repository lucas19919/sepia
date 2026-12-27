// Decisions: every choice waiting on this person, in one queue, whatever kind it is. The engine gathers them,
// orders them by what's at stake and when they're due, counts each kind from what this person may see, and folds the same signal on many records nobody has picked up into one.
//
// The queue is on the left, grouped by what's asked: what to decide, signals, the data, and the model and access. The
// choice picked opens on the right, each kind in its own view with the same frame: what it is and its buttons, then
// what it does, why, its impact and what came before. A proposal opens as the decision view, a batch of alike
// proposals to decide together, records read from dropped PDFs a line each, a possible duplicate or match side by side,
// a data problem with its fix drafted, and a folded signal as its largest records with the way to all of them as a set.
// The rest open in brief.
//
// The queue is cleared from the keyboard: J and K, or the arrows, move through it, Enter opens a choice that has its
// own screen, and the decision view takes A, D, Y and N. Once a choice is decided, the next one opens on its own.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconArrowRight, IconChecks } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import type { Live } from "../events";
import { Link, navigate } from "../router";
import { ago, formatAmount, formatNumber, label, lower, plural, recordPath, typeLabel, typePlural } from "../format";
import { k, t } from "../i18n";
import { Button, Chip, EmptyState, SplitPane, Stat } from "../ui";
import { SheetLink, Value } from "../components/Value";
import { WorkPanel } from "../components/Work";
import { DecisionViews } from "./Decided";
import { DecisionView, forThePage } from "../components/DecisionView";
import { BatchView, proposers, totalWords, type Batch, type Batches } from "../components/BatchView";
import { useOnScreen } from "../copilot";
import { DataProblem, dataPath, type DataChoice } from "../components/DataProblem";
import { DuplicateView } from "../components/DuplicateView";
import { MatchView } from "../components/MatchView";
import { FactView, NewValuesView } from "../components/FactView";
import { ErasureView } from "../components/Erasure";
import { PdfCard } from "../components/PdfDrop";
import { KIND_TONE, KIND_WORDS, droppedWords, dueWords, eitherWords, factTitle, type Choice, type Kind, type Queue } from "../components/ChoiceRow";
import { Countdown, type Run } from "../components/Runs";
import { BackupDecision } from "./Backups";
import { setHref } from "../listquery";

/** The queue's groups, in the order a person works them. */
const GROUPS: { name: string; kinds: Kind[] }[] = [
  { name: k("To decide"), kinds: ["approve", "differs", "new_values", "files", "settle", "erasure", "backup"] },
  { name: k("Signals"), kinds: ["handle"] },
  { name: k("Data"), kinds: ["data", "duplicate", "match"] },
  { name: k("Model and access"), kinds: ["model_change", "grant"] },
];

/** Who or what it comes from, in a few words. */
function fromWords(choice: Choice): string {
  const name = choice.from?.name ?? undefined;
  switch (choice.kind) {
    case "approve":
      return choice.from?.kind === "agent" ? t("{name}, an agent", { name: `${name}` }) : `${name}`;
    case "settle":
      return t("came back unknown");
    case "handle":
      if (choice.group) return t("nobody has picked them up");
      if (choice.from?.kind === "rule") return choice.owner ? t("nothing proposed") : t("nobody's yet");
      return t("from {name}", { name: `${name}` });
    case "grant":
      return t("asked by {name}", { name: `${name}` });
    case "model_change":
      return t("waiting for review");
    case "data":
      return choice.fix?.by === "model" && choice.fix.state === "drafted" ? t("Fix ready") : t("Data issue");
    case "duplicate":
    case "match":
      return t("Sepia · score {n}%", { n: Math.round((choice.score ?? 0) * 100) });
    case "erasure":
      return choice.phase === "kept" ? t("retention ended") : t("asked by {name}", { name: `${name}` });
    case "files":
      return droppedWords(choice);
    case "backup":
      return "Sepia";
    default:
      return "";
  }
}

/** What the choice is, in words from the model or from whoever wrote it. */
function ChoiceTitle({ choice }: { choice: Choice }) {
  if (choice.action) return <>{label(choice.action)}</>;
  if (choice.kind === "files") return <>{t("Records from PDFs")}</>;
  if (choice.kind === "differs" || choice.kind === "new_values") return <>{factTitle(choice)}</>;
  if (choice.kind === "erasure") return <>{choice.phase === "kept" ? t("Erase what was kept by law") : t("Erase personal data")}</>;
  if (choice.rule) return <>{label(choice.rule)}</>;
  // Sepia's own words, from the model's names.
  if ((choice.kind === "data" || choice.kind === "duplicate" || choice.kind === "match") && typeof choice.title === "string") return <>{choice.title}</>;
  if (typeof choice.title === "string") return <span data-said>{choice.title}</span>;
  return <Value value={choice.title} />;
}

/** What a choice is about: its record, its two records, or how many a folded signal is on. */
function About({ choice }: { choice: Choice }) {
  if (choice.group?.more) return <>{`${formatNumber(choice.group.count)}+ ${lower(typePlural(choice.group.type))}`}</>;
  if (choice.group) return <>{plural(choice.group.count, lower(typeLabel(choice.group.type)), lower(typePlural(choice.group.type)))}</>;
  if (choice.object) return <>{typeLabel(choice.object.split("/")[0])} <Value value={choice.record ?? choice.object} /></>;
  if (choice.records?.length === 2) return <><Value value={choice.records[0].title ?? choice.records[0].object} /> {t("and")} <Value value={choice.records[1].title ?? choice.records[1].object} /></>;
  return null;
}

/** Amounts by currency, biggest first, in a few words. */
function amountsWords(amounts: Record<string, number>): string {
  return Object.entries(amounts)
    .sort((a, b) => b[1] - a[1])
    .map(([currency, amount]) => formatAmount(amount, currency))
    .join(" · ");
}

/** The amount at stake, with where it was read on hover. */
function Amount({ choice, short }: { choice: Choice; short?: boolean }) {
  if (choice.group) {
    const all = amountsWords(choice.group.amounts);
    if (!all) return null;
    // In the queue, only the biggest currency's, with the rest on hover.
    const first = all.split(" · ")[0];
    return short && first !== all ? <span className="num" data-tip={all} data-tip-below>{first} …</span> : <span className="num">{all}</span>;
  }
  const either = eitherWords(choice);
  if (either) return <span className="num">{either}</span>;
  const amount = choice.stake.amount;
  if (!amount) return null;
  const from = choice.stake.amount_from ?? "";
  const where = from.startsWith("params.") ? label(from.slice(7)) : `${typeLabel(from.split(".")[0] ?? "")} ${lower(label(from.split(".")[1] ?? ""))}`;
  return (
    <span className="num" data-tip={where} data-tip-below>
      {formatAmount(amount.amount, amount.currency)}
    </span>
  );
}

/** A choice in the queue: its kind's dot, what it is, what it's about and who from, and what's at stake. */
function Item({ choice, on, more, onSelect }: { choice: Choice; on: boolean; more: string; onSelect: () => void }) {
  const due = dueWords(choice);
  const tone = KIND_TONE[choice.kind];
  const about = <About choice={choice} />;
  return (
    <button type="button" className={`row${on ? " on" : ""}`} aria-current={on ? "true" : undefined} onClick={onSelect} data-kind={choice.kind} data-choice={choice.key}>
      <span className={`kind-dot${tone ? ` ${tone}` : ""}`} aria-hidden="true" />
      <div className="grow min-w-0">
        <div className="row-title">
          <ChoiceTitle choice={choice} />
          {choice.group ? <> <span className="ui-badge num">× {formatNumber(choice.group.count)}{more}</span></> : null}
          {choice.kind === "files" ? <> <span className="ui-badge num">× {formatNumber(choice.count ?? 1)}</span></> : null}
        </div>
        <div className="row-sub">
          {choice.kind === "files" ? null : <>{about} · </>}{choice.document ? <Value value={choice.document.title} /> : fromWords(choice)}
        </div>
      </div>
      <div className="ui-row-end">
        <Amount choice={choice} short />
        <span className={`meta${choice.late ? " late" : ""}`}>{due ?? ago(choice.group?.oldest ?? choice.since).replace(" ago", "")}</span>
      </div>
    </button>
  );
}

/** A batch of alike proposals, in the queue above the choices it gathers. */
function BatchItem({ batch, on, onSelect }: { batch: Batch; on: boolean; onSelect: () => void }) {
  return (
    <button type="button" className={`row${on ? " on" : ""}`} aria-current={on ? "true" : undefined} onClick={onSelect} data-batch={batch.key}>
      <span className="kind-dot decide" aria-hidden="true" />
      <div className="grow min-w-0">
        <div className="row-title">
          {label(batch.action)} <span className="ui-badge num">× {formatNumber(batch.count)}</span>
        </div>
        <div className="row-sub">{t("{n} similar", { n: batch.count })} · {proposers(batch)}</div>
      </div>
      <div className="ui-row-end">{batch.totals.length ? <span className="num">{totalWords(batch.totals)}</span> : null}</div>
    </button>
  );
}

/** What a choice is and where it stands, in a line above it. */
function Eyebrow({ choice }: { choice: Choice }) {
  const tone = KIND_TONE[choice.kind];
  const due = dueWords(choice);
  return (
    <>
      <span className={`ui-badge${tone ? ` tone-${tone}` : ""}`}>
        {t(KIND_WORDS[choice.kind])}
        {choice.group ? ` · ${formatNumber(choice.group.count)}${choice.group.more ? "+" : ""}` : null}
      </span>
      <span className="meta">
        {choice.kind === "approve" ? `${t("Proposed by")} ` : ""}
        {fromWords(choice) ? `${fromWords(choice)} · ` : ""}{t("waiting {time}", { time: ago(choice.group?.oldest ?? choice.since).replace(" ago", "") })}
        {due ? ` · ${due}` : null}
      </span>
    </>
  );
}

/** A batch's line above it. */
function BatchEyebrow({ batch }: { batch: Batch }) {
  return (
    <>
      <span className="ui-badge tone-decide">{t(KIND_WORDS.approve)}</span>
      <span className="meta">
        {t("{n} similar", { n: batch.count })} · {proposers(batch)}
      </span>
    </>
  );
}

/** The frame every brief view shares: what it is, its title and meaning, and its buttons, then its sections. */
function ChoiceFrame({ eyebrow, title, meaning, actions, children }: { eyebrow: ReactNode; title: ReactNode; meaning?: ReactNode; actions?: ReactNode; children?: ReactNode }) {
  return (
    <article className="choice-detail">
      <header className="choice-head">
        <div className="eyebrow">{eyebrow}</div>
        <h2 className="title">{title}</h2>
        {meaning ? <p className="meaning">{meaning}</p> : null}
        {actions ? <div className="ui-actions">{actions}</div> : null}
      </header>
      {children}
    </article>
  );
}

/** Whether a choice is about a group of records rather than one: a threshold's signal, whose id starts with `~`. */
const onAGroup = (object: string) => object.slice(object.indexOf("/") + 1).startsWith("~");

/** A signal folded over many records: how many, what's at stake, and its largest, with the way to all of them. */
function SignalGroup({ choice }: { choice: Choice }) {
  const group = choice.group!;
  return (
    <ChoiceFrame
      eyebrow={<Eyebrow choice={choice} />}
      title={<ChoiceTitle choice={choice} />}
      meaning={choice.meaning ? <span data-said>{choice.meaning}</span> : undefined}
      actions={
        <>
          <Link className="btn primary" href={setHref({ type: group.type, flagged: group.rule }, { space: "decisions" })}>
            {t("Open as a set")}
            <IconArrowRight size={16} aria-hidden="true" />
          </Link>
          <Link className="btn ghost" href={`/build/agents/new?handles=${encodeURIComponent(`${group.type}.${group.rule}`)}`}>
            {t("Ask an agent to propose")}
          </Link>
        </>
      }
    >
      <div className="stat-grid">
        <Stat label={typePlural(group.type)} value={`${formatNumber(group.count)}${group.more ? "+" : ""}`} />
        {Object.keys(group.amounts).length ? <Stat label={group.more ? t("At stake, at least") : t("At stake")} value={amountsWords(group.amounts)} /> : null}
        {group.oldest ? <Stat label={t("Oldest")} value={ago(group.oldest).replace(" ago", "")} /> : null}
      </div>
      <section className="ui-section" aria-label={t("Largest first")}>
        <h3 className="section-title">{t("Largest first")}</h3>
        <div className="table-wrap">
        <table className="table data">
          <tbody>
            {group.largest.map((m) => (
              <tr key={m.key}>
                <td>{m.object ? <SheetLink object={m.object}><Value value={m.record ?? m.object} /></SheetLink> : null}</td>
                <td className="num">{m.stake.amount ? formatAmount(m.stake.amount.amount, m.stake.amount.currency) : null}</td>
                <td className="num meta">{m.stake.severity ? label(m.stake.severity) : null}</td>
              </tr>
            ))}
          </tbody>
        </table>
        </div>
        {group.more ? <p className="meta">{t("More in the set than one read counts")}</p> : group.count > group.largest.length ? <p className="meta">{t("{n} more in the set", { n: formatNumber(group.count - group.largest.length) })}</p> : null}
      </section>
    </ChoiceFrame>
  );
}

/** A choice with a screen of its own, in brief, with the way to it. */
function Brief({ choice, onOpen }: { choice: Choice; onOpen: () => void }) {
  return (
    <ChoiceFrame
      eyebrow={<Eyebrow choice={choice} />}
      title={<ChoiceTitle choice={choice} />}
      actions={
        <Button variant="primary" onClick={onOpen} data-tip="Enter" data-tip-below>
          {t("Open")}
          <IconArrowRight size={16} aria-hidden="true" />
        </Button>
      }
    >
      <dl className="pairs">
        {choice.object ? (
          <>
            <dt>{t("About")}</dt>
            <dd>
              {onAGroup(choice.object) ? (
                <About choice={choice} />
              ) : (
                <SheetLink object={choice.object}>
                  <About choice={choice} />
                </SheetLink>
              )}
            </dd>
          </>
        ) : null}
        {choice.stake.severity ? (
          <>
            <dt>{t("Severity")}</dt>
            <dd>{label(choice.stake.severity)}</dd>
          </>
        ) : null}
        {choice.stake.amount ? (
          <>
            <dt>{t("At stake")}</dt>
            <dd>
              <Amount choice={choice} />
            </dd>
          </>
        ) : null}
        {choice.approvals_still_needed && choice.approvals_still_needed > 1 ? (
          <>
            <dt>{t("Who decides")}</dt>
            <dd>{t("You and {n} more", { n: choice.approvals_still_needed - 1 })}</dd>
          </>
        ) : null}
      </dl>
    </ChoiceFrame>
  );
}

/** Routine actions going ahead by themselves unless someone stops them: not choices, so not counted, but shown
 * to whoever may run them, soonest first, each with its countdown and Stop. */
function GoingAheadSoon({ runs, onChanged }: { runs: Run[]; onChanged: () => void }) {
  if (runs.length === 0) return null;
  return (
    <section aria-label={t("Going ahead soon")} data-going-ahead>
      <p className="queue-group-label">{t("Going ahead soon")}</p>
      {runs.map((run) => (
        <div className="row" key={run.run}>
          <Countdown run={run} onChanged={onChanged}>
            {run.object ? (
              <Link href={recordPath(run.object)}>
                {label(run.action)}
                {run.title ? <> · <Value value={run.title} /></> : null}
              </Link>
            ) : (
              label(run.action)
            )}
            <div className="row-sub">
              {run.proposed_by}
              {run.proposed_by_kind === "agent" ? ` (${t("agent")})` : ""}
            </div>
          </Countdown>
        </div>
      ))}
    </section>
  );
}

/** What Decisions reads, shared with `ahead.ts`: the queue, of one kind or all, and the batches beside it. */
export const decisionsQueue = (kind: Kind | ""): Promise<Queue> => tool("decisions", kind ? { kind, fold: true } : { fold: true });
export const decisionBatches = (): Promise<Batches> => tool("batches", {});
/** Whether the batches show, beside every kind or only those to approve. */
export const showsBatches = (kind: Kind | "") => kind === "" || kind === "approve";
/** The kind of choice an address opens the queue on, as `?kind=approve`, or every kind. */
export const kindIn = (search: URLSearchParams): Kind | "" => {
  const named = search.get("kind");
  return named && named in KIND_WORDS ? (named as Kind) : "";
};

/** The queue follows what others decide and propose, and runs going ahead, without a reload. */
const LIVE_QUEUE: Live = { kinds: ["decisions", "runs"] };

export function Decisions({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  // The address can name a kind, as `?kind=approve`, to open the queue on only that kind.
  const [kind, setKind] = useState<Kind | "">(() => kindIn(new URLSearchParams(window.location.search)));
  // Home opens a choice here by its key, as `?choice=`.
  const [chosen, setChosen] = useState<string | undefined>(() => new URLSearchParams(window.location.search).get("choice") ?? undefined);
  const [work, setWork] = useState<number>();
  const queue = useLoad<Queue>(() => decisionsQueue(kind), [kind], onSignedOut, { live: LIVE_QUEUE });
  // Batches are of proposals to approve, so they show with every kind or with only those.
  const batchesOn = showsBatches(kind);
  const batches = useLoad<Batches>(() => (batchesOn ? decisionBatches() : Promise.resolve({ batches: [] })), [batchesOn], onSignedOut, { live: LIVE_QUEUE });
  // The batch open beside the queue, as it was when it was opened, so what came of deciding it stays on screen.
  const [held, setHeld] = useState<Batch>();
  const batchOpen = held !== undefined && chosen === held.key;
  const choices = queue.data?.choices ?? [];
  // The queue in the order it shows: group by group, each in the engine's order.
  const ordered = GROUPS.flatMap((g) => choices.filter((c) => g.kinds.includes(c.kind)));
  // The first one opens on its own, so the right side is never empty while there's something to decide.
  const selected = batchOpen ? undefined : (ordered.find((c) => c.key === chosen) ?? (chosen ? undefined : ordered[0]));
  // The selection follows the queue: if what was chosen has gone, the first one is. A batch named in the address opens
  // once batches are read, if there is one by that name.
  useEffect(() => {
    if (chosen?.startsWith("batch:")) {
      if (held?.key === chosen || !batches.data) return;
      const found = batches.data.batches.find((b) => b.key === chosen);
      if (found) setHeld(found);
      else setChosen(undefined);
      return;
    }
    if (chosen && queue.data && !queue.data.choices.some((c) => c.key === chosen)) setChosen(undefined);
  }, [queue.data, batches.data, chosen, held]);

  useOnScreen(selected?.opens.run !== undefined ? { kind: "record", object: `Decision/${selected.opens.run}` } : undefined);

  // Once one is decided, the one after it opens, or the one before if it was the last.
  const decided = (choice: Choice) => {
    const at = ordered.findIndex((c) => c.key === choice.key);
    const next = ordered[at + 1] ?? ordered[at - 1];
    setChosen(next?.key);
    queue.reload();
    batches.reload();
  };

  const openBatch = (batch: Batch) => {
    setHeld(batch);
    setChosen(batch.key);
  };

  const open = (choice: Choice) => {
    if (choice.opens.set) navigate(setHref(choice.opens.set, { space: "decisions" }));
    else if (choice.opens.work !== undefined) setWork(choice.opens.work);
    else if (choice.opens.change) navigate(`/build/changes/${encodeURIComponent(choice.opens.change)}`);
    else if (choice.opens.data) navigate(dataPath(choice as unknown as DataChoice));
    else if (choice.object && !onAGroup(choice.object)) navigate(recordPath(choice.object));
  };

  // J and K, or the arrows, move through the queue, and Enter opens a choice that has its own screen.
  const keys = useRef({ ordered, selected, open, work });
  keys.current = { ordered, selected, open, work };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const { ordered, selected, open, work } = keys.current;
      if (work !== undefined || !forThePage(event) || ordered.length === 0) return;
      const at = ordered.findIndex((c) => c.key === selected?.key);
      const move = (to: number) => {
        const next = ordered[Math.max(0, Math.min(ordered.length - 1, to))];
        setChosen(next.key);
        document.querySelector(`[data-choice="${CSS.escape(next.key)}"]`)?.scrollIntoView({ block: "nearest" });
      };
      if (event.key === "j" || event.key === "ArrowDown") move(at + 1);
      else if (event.key === "k" || event.key === "ArrowUp") move(at - 1);
      else if (event.key === "Enter" && selected && selected.opens.run === undefined && selected.opens.duplicate === undefined && selected.opens.match === undefined && selected.opens.erasure === undefined && selected.opens.files === undefined && selected.opens.fact === undefined && selected.opens.document === undefined) open(selected);
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const counts = queue.data?.kinds ?? {};
  // Past what one reply reads, the counts say there are more.
  const more = queue.data?.more ? "+" : "";
  const kinds = (Object.keys(KIND_WORDS) as Kind[]).filter((x) => (counts[x] ?? 0) > 0 || x === kind);

  const top = (
    <>
      <div className="ui-page-title-row">
        <h1 className="title">{t("Decisions")}</h1>
        <DecisionViews on="waiting" />
      </div>
      <div className="ui-toolbar-group" role="group" aria-label={t("Kind")}>
        <Chip active={kind === ""} onClick={() => setKind("")}>
          {t("All")} <span className="num meta">{`${formatNumber(queue.data?.total ?? 0)}${more}`}</span>
        </Chip>
        {kinds.map((x) => (
          <Chip key={x} active={kind === x} onClick={() => setKind(x)}>
            {t(KIND_WORDS[x])} <span className="num meta">{`${formatNumber(counts[x] ?? 0)}${more}`}</span>
          </Chip>
        ))}
        <Link className="btn ghost small" href="/decisions/work">{t("All work")}</Link>
      </div>
    </>
  );

  const rail = !queue.data ? (
    <div className="skeleton tall" aria-label={t("Loading")} />
  ) : choices.length === 0 && !batches.data?.batches.length ? (
    <EmptyState icon={<IconChecks size={28} />}>{kind ? t("No pending decisions of this kind.") : t("No pending decisions.")}</EmptyState>
  ) : (
    <>
      <GoingAheadSoon runs={queue.data.going_ahead_soon ?? []} onChanged={queue.reload} />
      {GROUPS.map((g) => {
        const mine = choices.filter((c) => g.kinds.includes(c.kind));
        const theirBatches = g.kinds.includes("approve") && batchesOn ? (batches.data?.batches ?? []) : [];
        if (mine.length === 0 && theirBatches.length === 0) return null;
        return (
          <section key={g.name} aria-label={t(g.name)}>
            <p className="queue-group-label">{t(g.name)}</p>
            {theirBatches.map((b) => (
              <BatchItem key={b.key} batch={b} on={batchOpen && held?.key === b.key} onSelect={() => openBatch(b)} />
            ))}
            {mine.map((c) => (
              <Item key={c.key} choice={c} on={c.key === selected?.key} more={c.group ? more : ""} onSelect={() => setChosen(c.key)} />
            ))}
          </section>
        );
      })}
      {queue.data.matching > choices.reduce((n, c) => n + (c.group?.count ?? 1), 0) ? <p className="queue-keys meta">{t("Showing top {n} by priority.", { n: choices.length })}</p> : null}
      <p className="queue-keys meta">{t("J and K move · A approves · D declines · Enter opens")}</p>
    </>
  );

  const detail =
    batchOpen && held ? (
      <BatchView
        key={held.key + held.members.map((m) => m.run).join(",")}
        batch={held}
        me={me}
        eyebrow={<BatchEyebrow batch={held} />}
        onDecided={() => {
          queue.reload();
          batches.reload();
        }}
        onSignedOut={onSignedOut}
      />
    ) : selected?.group ? (
      <SignalGroup key={selected.key} choice={selected} />
    ) : selected?.opens.run !== undefined ? (
      <DecisionView key={selected.key} id={selected.opens.run} me={me} eyebrow={<Eyebrow choice={selected} />} onDecided={() => decided(selected)} onSignedOut={onSignedOut} />
    ) : selected?.opens.duplicate !== undefined ? (
      <DuplicateView key={selected.key} id={selected.opens.duplicate} me={me} eyebrow={<Eyebrow choice={selected} />} onDecided={() => decided(selected)} onSignedOut={onSignedOut} />
    ) : selected?.opens.match !== undefined ? (
      <MatchView key={selected.key} id={selected.opens.match} me={me} eyebrow={<Eyebrow choice={selected} />} onDecided={() => decided(selected)} onSignedOut={onSignedOut} />
    ) : selected?.opens.fact !== undefined ? (
      <FactView key={selected.key} id={selected.opens.fact} me={me} eyebrow={<Eyebrow choice={selected} />} onDecided={() => decided(selected)} onSignedOut={onSignedOut} />
    ) : selected?.opens.document !== undefined && selected.opens.about ? (
      <NewValuesView key={selected.key} document={selected.opens.document} object={selected.opens.about} me={me} eyebrow={<Eyebrow choice={selected} />} onDecided={() => decided(selected)} onSignedOut={onSignedOut} />
    ) : selected?.opens.erasure !== undefined ? (
      <ErasureView key={selected.key} id={selected.opens.erasure} me={me} eyebrow={<Eyebrow choice={selected} />} onDecided={() => decided(selected)} onSignedOut={onSignedOut} />
    ) : selected?.opens.files !== undefined ? (
      <PdfCard key={selected.key} card={selected.opens.files} me={me} onDecided={() => decided(selected)} onChanged={queue.reload} onSignedOut={onSignedOut} />
    ) : selected?.kind === "backup" ? (
      <BackupDecision key={selected.key} choice={selected} eyebrow={<Eyebrow choice={selected} />} onChanged={queue.reload} onSignedOut={onSignedOut} />
    ) : selected?.kind === "data" ? (
      <DataProblem key={selected.key} choice={selected as unknown as DataChoice} eyebrow={<Eyebrow choice={selected} />} onChanged={queue.reload} />
    ) : selected ? (
      <Brief choice={selected} onOpen={() => open(selected)} />
    ) : null;

  return (
    <>
      {queue.problem ? <p className="problem">{queue.problem}</p> : null}
      <SplitPane className="decisions-work" loaded={queue.data !== undefined} top={top} railLabel={t("Waiting for you")} rail={rail} detailLabel={t("The decision")} detail={detail} />
      {work !== undefined ? <WorkPanel id={work} me={me.id} onClose={() => setWork(undefined)} onChanged={queue.reload} /> : null}
    </>
  );
}
