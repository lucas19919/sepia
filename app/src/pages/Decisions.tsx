// Decisions' front page: what waits on this person, a row for each thing to do rather than one for each record, with
// how many it's for and what it's worth. A row opens its group, where they're decided or acted on together, or its one
// decision. The engine gathers it all, from what this person may see.

import { useEffect, useLayoutEffect, useState } from "react";
import { SignedOut, tool, type Me } from "../api";
import { SECTION_WORDS, WAITING, choicePath, groupPath, groupTitle, mostUrgent, type Group, type Section } from "../decisions";
import { formatNumber, label, recordPath, typePlural } from "../format";
import { t } from "../i18n";
import { useNames } from "../people";
import { Link, replace, useSearch } from "../router";
import { PageHead, Problem } from "../ui";
import { DecisionView } from "../components/DecisionView";
import { SidePanel } from "../components/DecisionPanel";
import { useWaiting } from "../components/DecisionsFrame";
import { ListBar, optionsOf, type Picks } from "../components/ListBar";
import { Countdown, type Run } from "../components/Runs";
import { Value } from "../components/Value";
import { WaitingTable } from "../components/WaitingTable";
import { useOnScreen } from "../copilot";
import type { Kind } from "../components/ChoiceRow";
import { Loading, LoadingPage } from "../components/Loading";
import { usePhone } from "../phone";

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

/** What waits, all of it. `/decisions` itself, on a computer, goes on to the most urgent group, unless something is about
 * to go ahead by itself, which is more urgent still. A phone has no column beside it, so there it's always this list. */
export function Decisions({ me, all, onSignedOut }: { me: Me; all?: boolean; onSignedOut: () => void }) {
  const waiting = useWaiting();
  const run = useLinked(onSignedOut);
  const nameOf = useNames();
  const [text, setText] = useState("");
  const [picks, setPicks] = useState<Picks>({});
  useOnScreen(run !== undefined ? { kind: "record", object: `Decision/${run}` } : undefined);

  const groups = waiting.data?.groups ?? [];
  const phone = usePhone();
  const asked = useSearch().toString();
  const goesOn = !phone && !all && !asked;
  const first = goesOn && !waiting.data?.going_ahead_soon?.length ? mostUrgent(groups) : undefined;
  // Before anything is drawn, so this list doesn't show for a moment first.
  useLayoutEffect(() => {
    if (first) replace(groupPath(first.key));
  }, [first]);
  const from = (g: Group) => g.from?.name ?? undefined;
  const has = (id: string, value?: string | null) => !picks[id]?.length || (value ? picks[id].includes(value) : false);
  const words = (g: Group) => [groupTitle(g), g.type ? typePlural(g.type) : "", from(g), ...g.rules.map((r) => label(r.rule)), typeof g.one?.record === "string" ? g.one.record : ""].join(" ").toLowerCase();
  const shown = groups.filter((g) => has("section", g.section) && has("type", g.type) && has("from", from(g)) && text.toLowerCase().split(/\s+/).every((w) => words(g).includes(w)));
  const narrowed = shown.length !== groups.length;
  if (first || (goesOn && !waiting.data && !waiting.problem)) return <LoadingPage path="/decisions/do/first" />;

  return (
    <div className="page list-page">
      <PageHead
        title={t("Waiting")}
        count={waiting.data && groups.length ? narrowed ? t("{n} of {all}", { n: formatNumber(shown.length), all: formatNumber(groups.length) }) : formatNumber(groups.length) : undefined}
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
      <Problem>{waiting.problem}</Problem>
      <GoingAheadSoon runs={waiting.data?.going_ahead_soon ?? []} onChanged={waiting.reload} />
      {!waiting.data ? (
        waiting.problem ? null : <Loading as="table" />
      ) : (
        <WaitingTable me={me} groups={shown} parts empty={groups.length ? t("Nothing matches.") : t("Nothing is waiting for you.")} />
      )}
      {run !== undefined ? (
        <SidePanel name={t("The decision")} onClose={() => replace(WAITING)}>
          <DecisionView key={run} id={run} me={me} eyebrow={null} onDecided={waiting.reload} onSignedOut={onSignedOut} />
        </SidePanel>
      ) : null}
    </div>
  );
}
