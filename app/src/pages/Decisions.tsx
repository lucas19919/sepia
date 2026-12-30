// Decisions' front page: what waits on this person, a line for each thing to do rather than one for each record, with its
// signals and what it's worth, beside what's assigned to them and what was decided lately. A line opens its group, where
// they're decided or acted on together, or its one decision. The engine gathers it all, from what this person may see.

import { useEffect, useState } from "react";
import { IconChecks, IconHelpCircle } from "@tabler/icons-react";
import { SignedOut, tool, type Me } from "../api";
import { FIRST, LIVE_WAITING, SECTION_WORDS, WAITING, assignedRead, choicePath, groupPath, groupTitle, type Group, type Section } from "../decisions";
import { formatDate, formatNumber, label, recordPath, typeLabel, typeOf, typePlural, whenWords } from "../format";
import { t } from "../i18n";
import { useLoad, type Loaded, type Read } from "../load";
import { useNames } from "../people";
import { Link, replace, useSearch } from "../router";
import { EmptyState, PageHead, Problem } from "../ui";
import { plainText } from "../values";
import { DecisionView } from "../components/DecisionView";
import { SidePanel } from "../components/DecisionPanel";
import { OutcomeBadge, decidedWords, lastMoved, type Decided } from "../components/DecidedWords";
import { useDecided, useWaiting } from "../components/DecisionsFrame";
import { Item } from "../components/Lately";
import { ListBar, optionsOf, type Picks } from "../components/ListBar";
import { LoadingCard } from "../components/Loading";
import { useQuestions, type Question } from "../components/Questions";
import { Countdown, type Run } from "../components/Runs";
import { useTypeGlyphs } from "../components/TypeIcon";
import { RecordTitle, Value, Withheld } from "../components/Value";
import { WaitingCards } from "../components/WaitingTable";
import { workTitle, type WorkItem } from "../components/Work";
import { useOnScreen } from "../copilot";
import type { Kind } from "../components/ChoiceRow";

/** An agent's own account is assigned nothing here. */
const NOTHING: Read<{ total: number; work: WorkItem[] }> = { key: "nothing assigned", load: () => Promise.resolve({ total: 0, work: [] }) };

/** Kinds that are a group of their own wherever they come from, and the section each is in. */
const OWN_GROUP: Partial<Record<Kind, Section>> = {
  settle: "check",
  differs: "check",
  new_values: "check",
  duplicate: "check",
  match: "check",
  files: "check",
  data: "check",
  backup: "check",
  model_change: "approve",
  grant: "approve",
  erasure: "approve",
};

/** Routine actions going ahead by themselves unless someone stops them: nothing to decide, so not counted, but shown to
 * whoever may run them, soonest first, each with its countdown and Stop. */
function GoingAheadSoon({ runs, onChanged }: { runs: Run[]; onChanged: () => void }) {
  if (runs.length === 0) return null;
  return (
    <section className="card rows decision-soon" aria-label={t("Going ahead soon")} data-going-ahead>
      <h2>{t("Going ahead soon")}</h2>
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

/** Takes a link that names one decision, or a kind of them, to the group it's in. Gives the decision's run when it
 * isn't waiting on this person, so it can still be read here. */
function useLinked(onSignedOut: () => void): number | undefined {
  const search = useSearch();
  const [choice, kind] = [search.get("choice"), search.get("kind")];
  const [run, setRun] = useState<number>();
  useEffect(() => {
    let current = true;
    setRun(undefined);
    if (choice) {
      tool("decisions", { choice }).then(
        ({ in_group }: { in_group: string | null }) => {
          if (!current) return;
          if (in_group) return replace(choicePath(in_group, choice));
          const id = choice.match(/^run:(\d+)$/)?.[1];
          if (id) setRun(Number(id));
          else replace(WAITING);
        },
        (error) => (error instanceof SignedOut ? onSignedOut() : replace(WAITING)),
      );
    } else if (kind) {
      const section = OWN_GROUP[kind as Kind];
      replace(section ? groupPath(`${section}/${kind}`) : WAITING);
    }
    return () => {
      current = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [choice, kind]);
  return run;
}

/** What's the person's own: the questions agents asked them, then their open work, what's late first. */
function Assigned({ me, work, questions }: { me: Me; work: { total: number; work: WorkItem[] }; questions: Question[] }) {
  const glyphOf = useTypeGlyphs(me);
  const all = work.total + questions.length;
  if (!all) return null;
  const path = (key: string) => `/decisions/work?task=${encodeURIComponent(key)}`;
  const shown = [
    ...questions.map((q) => (
      <Link key={`question:${q.question}`} className="explore-item" href={path(`question:${q.question}`)}>
        <Item icon={<IconHelpCircle size={16} aria-hidden="true" />} title={t("{name} asks", { name: q.agent })} sub={plainText(q.record) || <Withheld />} />
      </Link>
    )),
    ...work.work.map((w) => {
      const Glyph = glyphOf(typeOf(w.object));
      return (
        <Link key={`work:${w.id}`} className="explore-item" href={path(`work:${w.id}`)}>
          <Item
            icon={<Glyph size={16} aria-hidden="true" />}
            title={workTitle(w)}
            said={!w.rule}
            sub={plainText(w.record) || <Withheld />}
            count={w.due_at ? <span className={w.overdue ? "late" : undefined} title={formatDate(w.due_at)}>{whenWords(w.due_at)}</span> : null}
          />
        </Link>
      );
    }),
  ].slice(0, FIRST);
  return (
    <section className="card explore-side" aria-label={t("Assigned to me")}>
      <div className="explore-part">
        <h2>{t("Assigned to me")}</h2>
        {shown}
        {all > shown.length ? <Link className="home-all" href="/decisions/work">{t("All {n}", { n: formatNumber(all) })}</Link> : null}
      </div>
    </section>
  );
}

/** The latest that no longer wait: what was decided, by whom, and when, or what came of it where that isn't done. */
function Lately({ me, decisions }: { me: Me; decisions: Decided[] }) {
  const glyphOf = useTypeGlyphs(me);
  const nameOf = useNames();
  if (!decisions.length) return null;
  return (
    <section className="card explore-side" aria-label={t("Recently decided")}>
      <div className="explore-part">
        <h2>{t("Recently decided")}</h2>
        {decisions.map((d) => {
          const Glyph = glyphOf(d.type);
          return (
            <Link key={d.decision} className="explore-item" href={`/decisions/decided?pick=${encodeURIComponent(d.decision)}`}>
              <Item
                icon={<Glyph size={16} aria-hidden="true" />}
                title={label(d.action)}
                said={false}
                sub={<>{d.object ? <RecordTitle object={d.object} /> : typeLabel(d.type)} · {decidedWords(d, nameOf)}</>}
                count={d.write.state === "done" ? whenWords(lastMoved(d)) : <OutcomeBadge outcome={d.write.state} />}
              />
            </Link>
          );
        })}
      </div>
    </section>
  );
}

export function Decisions({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const waiting = useWaiting();
  const decided = useDecided();
  const person = me.kind === "person";
  const assigned = useLoad<{ total: number; work: WorkItem[] }>(person ? assignedRead : NOTHING, [person], onSignedOut, { live: LIVE_WAITING });
  const asked = useQuestions();
  const run = useLinked(onSignedOut);
  const nameOf = useNames();
  const [text, setText] = useState("");
  const [picks, setPicks] = useState<Picks>({});
  useOnScreen(run !== undefined ? { kind: "record", object: `Decision/${run}` } : undefined);

  const groups = waiting.data?.groups ?? [];
  const from = (g: Group) => g.from?.name ?? undefined;
  const has = (id: string, value?: string | null) => !picks[id]?.length || (value ? picks[id].includes(value) : false);
  const words = (g: Group) => [groupTitle(g), g.type ? typePlural(g.type) : "", from(g), ...g.rules.map((r) => label(r.rule)), typeof g.one?.record === "string" ? g.one.record : ""].join(" ").toLowerCase();
  const shown = groups.filter((g) => has("section", g.section) && has("type", g.type) && has("from", from(g)) && text.toLowerCase().split(/\s+/).every((w) => words(g).includes(w)));

  // Each part shows once what's above it is known, so nothing shown is ever pushed down.
  const known = (...reads: Loaded<unknown>[]) => reads.every((r) => r.data !== undefined || r.problem);
  const questions = asked.data?.questions ?? [];
  const mine = known(assigned, asked);
  const beside = !mine || !known(decided) || questions.length > 0 || Boolean(assigned.data?.total) || Boolean(decided.data?.decisions.length);

  return (
    <div className="page" data-loaded={waiting.data && mine && known(decided) ? "" : undefined}>
      <PageHead
        title={t("Decisions")}
        mark={
          <ListBar
            text={text}
            onText={setText}
            placeholder={t("Search decisions")}
            picks={picks}
            onPicks={setPicks}
            groups={[
              { id: "section", name: t("What to do"), options: optionsOf(groups, (g) => g.section, (s) => t(SECTION_WORDS[s as Section])) },
              { id: "type", name: t("About"), options: optionsOf(groups, (g) => g.type, typePlural) },
              { id: "from", name: t("From"), options: optionsOf(groups, from, (name) => (groups.find((g) => from(g) === name)?.from?.kind === "person" ? nameOf(name) : name)) },
            ]}
          />
        }
      />
      <Problem>{waiting.problem ?? assigned.problem}</Problem>
      <div className={`page-columns${beside ? "" : " alone"}`}>
        <div className="cards">
          <GoingAheadSoon runs={waiting.data?.going_ahead_soon ?? []} onChanged={waiting.reload} />
          {!waiting.data ? (
            waiting.problem ? null : <LoadingCard name={t("To do")} />
          ) : shown.length ? (
            <WaitingCards me={me} groups={shown} />
          ) : (
            <section className="card"><EmptyState icon={groups.length ? undefined : <IconChecks size={28} />}>{groups.length ? t("Nothing matches.") : t("Nothing is waiting for you.")}</EmptyState></section>
          )}
        </div>
        {beside ? (
          <aside className="cards">
            {!mine ? <LoadingCard name={t("Assigned to me")} /> : assigned.data ? <Assigned me={me} work={assigned.data} questions={questions} /> : null}
            {mine && decided.data ? <Lately me={me} decisions={decided.data.decisions} /> : null}
          </aside>
        ) : null}
      </div>
      {run !== undefined ? (
        <SidePanel name={t("The decision")} onClose={() => replace(WAITING)}>
          <DecisionView key={run} id={run} me={me} eyebrow={null} onDecided={waiting.reload} onSignedOut={onSignedOut} />
        </SidePanel>
      ) : null}
    </div>
  );
}
