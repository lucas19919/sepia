// Assigned to me: the work that's yours or your teams', overdue first, then by when it's due, and the questions agents
// asked you. Filter shows the rest: what nobody has yet, what agents are on, and what you opened, open or closed. The
// column's groups are what waits on you to decide; this is work, whoever has it.

import { useState } from "react";
import { tool, type Me } from "../api";
import { LIVE_WAITING } from "../decisions";
import { useLoad } from "../load";
import { formatDate, formatNumber, label, whenWords } from "../format";
import { k, t } from "../i18n";
import { replace, useSearch } from "../router";
import { SidePanel } from "../components/DecisionPanel";
import { ListBar } from "../components/ListBar";
import { QuestionBody, useQuestions, type Question } from "../components/Questions";
import { RowsTable, type Col } from "../components/RowsTable";
import { Value } from "../components/Value";
import { STATE_WORDS, WorkBody, groupFigure, workTitle, type WorkItem } from "../components/Work";
import { useNames } from "../people";
import { useOnScreen } from "../copilot";
import { plainText } from "../values";
import { LoadingList } from "../components/Loading";
import { Badge, PageHead, Problem } from "../ui";

type Whose = "me" | "unowned" | "agents" | "made" | "all";
type State = "open" | "closed";
/** A row is a piece of work, or a question an agent asked. */
type Row = { key: string; work?: WorkItem; question?: Question };

const WHOSE: Record<Whose, string> = { me: k("Assigned to me"), unowned: k("Unassigned"), agents: k("With agents"), made: k("Opened by me"), all: k("Everyone's") };
const STATES: Record<State, string> = { open: k("Open#state"), closed: k("Closed") };

const EMPTY: Record<Whose, string> = {
  me: k("Nothing is assigned to you."),
  unowned: k("Nothing is unassigned."),
  agents: k("Agents have nothing open."),
  made: k("You have opened nothing."),
  all: k("Nothing is open."),
};

const about = (r: Row) => (r.work ? r.work.record : (r.question!.record ?? r.question!.object));
const titleOf = (r: Row) => (r.work ? workTitle(r.work) : t("{name} asks", { name: r.question!.agent }));

const cols = (nameOf: (id?: string | null) => string): Col<Row>[] => [
  { key: "title", label: t("Task"), cell: (r) => <span data-said={r.work && !r.work.rule ? true : undefined}>{titleOf(r)}</span>, by: titleOf },
  { key: "about", label: t("Record"), cell: (r) => <><Value value={about(r)} />{r.work?.group ? ` · ${groupFigure(r.work.group)}` : null}</>, by: (r) => plainText(about(r)) },
  { key: "owner", label: t("Assigned to"), cell: (r) => (r.question ? t("You") : r.work?.owner ? (r.work.owner_kind === "person" ? nameOf(r.work.owner) : r.work.owner) : null), by: (r) => r.work?.owner ?? undefined },
  { key: "state", label: t("Status"), cell: (r) => <Badge>{r.work ? t(STATE_WORDS[r.work.state]) : t("Question")}</Badge>, by: (r) => r.work?.state ?? "question" },
  { key: "due", label: t("Due"), number: true, cell: (r) => (r.work?.due_at ? <span className={r.work.overdue ? "late" : undefined}>{formatDate(r.work.due_at)}</span> : null), by: (r) => r.work?.due_at ?? undefined },
  { key: "since", label: t("Since"), number: true, cell: (r) => whenWords(r.work?.created_at ?? r.question!.asked_at), by: (r) => r.work?.created_at ?? r.question!.asked_at },
];

export function Inbox({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const search = useSearch();
  const nameOf = useNames();
  const [whose, setWhose] = useState<Whose>("me");
  const [state, setState] = useState<State>("open");
  const [text, setText] = useState("");
  const listed = useLoad<{ total: number; overdue: number; work: WorkItem[] }>(() => tool("work", { owner: whose, state, limit: 100 }), [whose, state], onSignedOut, { live: LIVE_WAITING });
  const asked = useQuestions();
  // Questions are the person's own, so they're beside their open work and nowhere else.
  const questions = whose === "me" && state === "open" ? (asked.data?.questions ?? []) : [];
  const rows: Row[] = [...questions.map((question) => ({ key: `question:${question.question}`, question })), ...(listed.data?.work ?? []).map((work) => ({ key: `work:${work.id}`, work }))];
  const words = (r: Row) => [titleOf(r), plainText(about(r)), r.work?.rule ? label(r.work.rule) : ""].join(" ").toLowerCase();
  const shown = rows.filter((r) => text.toLowerCase().split(/\s+/).every((w) => words(r).includes(w)));
  const total = (listed.data?.total ?? 0) + questions.length;

  const opened = search.get("task") ?? undefined;
  const open = rows.find((r) => r.key === opened);
  const show = (key?: string) => replace(key ? `/decisions/work?task=${encodeURIComponent(key)}` : "/decisions/work");
  // A piece of work open beside the list is what the copilot is asked about.
  useOnScreen(open?.work ? { kind: "decision", work: open.work.id, title: workTitle(open.work) } : undefined);

  return (
    <div className="page list-page">
      <PageHead
        title={t(WHOSE[whose])}
        count={listed.data ? text.trim() ? t("{n} of {all}", { n: formatNumber(shown.length), all: formatNumber(total) }) : formatNumber(total) : undefined}
        mark={
          <>
            {listed.data?.overdue ? <span className="page-count late">{t("{n} late", { n: formatNumber(listed.data.overdue) })}</span> : null}
            <ListBar
              text={text}
              onText={setText}
              placeholder={t("Search tasks")}
              picks={{ whose: whose === "me" ? [] : [whose], state: state === "open" ? [] : [state] }}
              onPicks={(picks) => {
                show();
                setWhose((picks.whose?.[0] as Whose | undefined) ?? "me");
                setState((picks.state?.[0] as State | undefined) ?? "open");
              }}
              groups={[
                { id: "whose", name: t("Whose work"), single: true, fixed: true, options: (["unowned", "agents", "made", "all"] as Whose[]).map((value) => ({ value, label: t(WHOSE[value]) })) },
                { id: "state", name: t("Status"), single: true, fixed: true, options: (["closed"] as State[]).map((value) => ({ value, label: t(STATES[value]) })) },
              ]}
            />
          </>
        }
      />
      <Problem>{listed.problem}</Problem>
      {!listed.data ? (
        listed.problem ? null : <LoadingList />
      ) : (
        <RowsTable
          rows={shown}
          cols={cols(nameOf)}
          rowKey={(r) => r.key}
          rowName={titleOf}
          open={open?.key}
          onOpen={(r) => show(r.key)}
          attr="data-work"
          empty={rows.length ? t("Nothing matches.") : state === "closed" ? t("Nothing is closed.") : t(EMPTY[whose])}
          fill
        />
      )}
      {open ? (
        <SidePanel name={titleOf(open)} onClose={() => show()}>
          {open.work ? (
            <WorkBody key={open.work.id} id={open.work.id} me={me.id} onClosed={() => { show(); listed.reload(); }} onChanged={listed.reload} />
          ) : (
            <QuestionBody key={open.key} q={open.question!} onAnswered={() => { show(); asked.reload(); listed.reload(); }} />
          )}
        </SidePanel>
      ) : null}
    </div>
  );
}
