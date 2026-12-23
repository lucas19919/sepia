// All work: the work that's yours or your teams', what nobody has yet, what agents are on, and what you opened, open
// or closed. Overdue comes first, then by when it's due. The decisions queue is what waits on you; this is everything,
// whoever has it. Approvals waiting for you are above it, since they're work too.

import { useState } from "react";
import { IconInbox } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { recordPath, typeLabel } from "../format";
import { k, t } from "../i18n";
import { EmptyState, PageHead, Section, Segmented } from "../ui";
import { Value } from "../components/Value";
import { WorkPanel, WorkRow, workTitle, type WorkItem } from "../components/Work";
import { useOnScreen } from "../copilot";
import { QuestionsForYou } from "../components/Questions";

type Whose = "me" | "unowned" | "agents" | "made" | "all";
type Waiting = { run: number; action: string; object?: string | null; title?: unknown; proposed_by: string; you_can_decide?: boolean };

const EMPTY: Record<Whose, string> = {
  me: k("No assigned work."),
  unowned: k("No unassigned work."),
  agents: k("No open agent work."),
  made: k("No work opened by you."),
  all: k("No open work."),
};

export function Inbox({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const [whose, setWhose] = useState<Whose>("me");
  const [state, setState] = useState<"open" | "closed">("open");
  const [opened, setOpened] = useState<number>();
  const listed = useLoad<{ total: number; overdue: number; work: WorkItem[] }>(() => tool("work", { owner: whose, state, limit: 100 }), [whose, state], onSignedOut);
  const waiting = useLoad<{ runs: Waiting[] }>(() => tool("proposals", { state: "waiting" }).catch(() => ({ runs: [] })), [], onSignedOut);
  const approvals = (waiting.data?.runs ?? []).filter((r) => r.you_can_decide);
  // A piece of work open beside the list is what the copilot is asked about.
  const open = listed.data?.work.find((w) => w.id === opened);
  useOnScreen(opened !== undefined ? { kind: "decision", work: opened, title: open ? workTitle(open) : undefined } : undefined);

  return (
    <div className="page">
      <PageHead title={t("All work")} />
      <QuestionsForYou onAnswered={listed.reload} />
      {approvals.length ? (
        <Section title={t("Waiting for your approval · {n}", { n: approvals.length })}>
          <div className="rows">
            {approvals.map((r) => (
              <Link key={r.run} className="row" href={r.object ? recordPath(r.object) : "/"}>
                <span className="grow">
                  <span className="strong">{r.action.replace(/_/g, " ")}</span>
                  {r.object ? <span className="soft small"> · {typeLabel(r.object.split("/")[0])} <Value value={r.title ?? r.object} /></span> : null}
                </span>
                <span className="quiet t-s">{t("from {name}", { name: r.proposed_by })}</span>
              </Link>
            ))}
          </div>
        </Section>
      ) : null}

      <div className="inbox-bar">
        <Segmented
          aria-label={t("Whose work")}
          value={whose}
          onChange={setWhose}
          options={[
            { value: "me", label: t("Mine") },
            { value: "unowned", label: t("Unassigned") },
            { value: "agents", label: t("Agents") },
            { value: "made", label: t("Opened by me") },
            { value: "all", label: t("All") },
          ]}
        />
        <Segmented aria-label={t("Open or closed")} size="s" value={state} onChange={setState} options={[{ value: "open", label: t("Open#state") }, { value: "closed", label: t("Closed") }]} />
        <span className="grow" />
        {listed.data ? (
          <span className="soft small">
            {state === "open" ? t("{n} open", { n: listed.data.total }) : t("{n} closed", { n: listed.data.total })}
            {listed.data.overdue ? <span className="work-due late"> · {t("{n} late", { n: listed.data.overdue })}</span> : null}
          </span>
        ) : null}
      </div>
      {listed.problem ? <p className="problem">{listed.problem}</p> : null}
      {!listed.data || listed.loading ? <div className="skeleton tall" aria-label={t("Loading")} /> : listed.data.work.length === 0 ? (
        <EmptyState icon={<IconInbox size={28} />}>{state === "closed" ? t("No closed work.") : t(EMPTY[whose])}</EmptyState>
      ) : (
        <div className="work-list">
          {listed.data.work.map((w) => <WorkRow key={w.id} item={w} onOpen={() => setOpened(w.id)} />)}
        </div>
      )}
      {opened !== undefined ? <WorkPanel id={opened} me={me.id} onClose={() => setOpened(undefined)} onChanged={listed.reload} /> : null}
    </div>
  );
}
