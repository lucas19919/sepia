// An agent's record on each action it proposed, beside its spend and limits on its page: how often a
// person approved it, what happened to the writes, and how many in a row went well. After a clean run, Sepia suggests
// room to act alone up to a limit, and someone who may manage decides it here. Every room it had stays listed.
// The engine's `agent_record` counts only the decisions the reader may read, so this screen never says more.

import { useState } from "react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { ago, formatNumber, label, plural, typePlural } from "../format";
import { t } from "../i18n";
import { Button } from "../ui";

type Money = { amount: number; currency: string };
type Room = { room: number; action: string; limits: Money[]; given_by: string; given_at: string; ended_by?: string | null; ended_at?: string | null; ran_alone_in_it: number };
type ActionRecord = {
  action: string;
  meaning?: string;
  decision_count: number;
  approved_count: number;
  declined_count: number;
  alone_count: number;
  waiting_count: number;
  approval_rate: number | null;
  outcomes: Record<"done" | "rejected" | "unknown" | "not_done" | "pending", number>;
  effect: { closed: number; open: number; closed_rate: number | null };
  run: { approved_in_a_row: number; needed: number; clean: boolean; why_not?: string };
  room: Room | null;
  suggestion: { limits: Money[]; within_daily_limit?: boolean; says: string; blocked: boolean; decisions: string[] } | null;
};
type Reply = { actions: ActionRecord[]; rooms: Room[]; clean_run: number; you_can_give_room: boolean; more?: boolean };

function amount(m: Money): string {
  return `${formatNumber(m.amount)} ${m.currency}`;
}

function percent(share: number | null): string {
  return share == null ? "–" : `${Math.round(share * 100)}%`;
}

/** What a room lets it do, in words. */
function roomWords(room: Room): string {
  return room.limits.length ? t("Auto-approved up to {limits}", { limits: room.limits.map(amount).join(` ${t("or")} `) }) : t("Auto-approved (daily cap)");
}

/** An action as people say it, with the records it's on. */
function actionWords(action: string): string {
  const [type, name] = action.split(".");
  return `${label(name ?? action)} · ${typePlural(type).toLowerCase()}`;
}

/** What Sepia suggests, in words, with amounts as the app writes money. */
function suggestionWords(a: ActionRecord): string {
  const s = a.suggestion;
  if (!s) return "";
  if (!s.limits.length) return s.says;
  return t("Auto-approve up to {limits} (based on last {n} approvals)", { limits: s.limits.map(amount).join(` ${t("or")} `), n: a.run.approved_in_a_row });
}

/** What happened to its writes, leaving out what didn't happen. */
function outcomeWords(r: ActionRecord): string {
  const parts = [
    r.outcomes.done ? t("{n} completed", { n: r.outcomes.done }) : "",
    r.outcomes.rejected ? t("{n} declined", { n: r.outcomes.rejected }) : "",
    r.outcomes.not_done ? t("{n} not completed", { n: r.outcomes.not_done }) : "",
    r.outcomes.unknown ? t("{n} unverified", { n: r.outcomes.unknown }) : "",
    r.outcomes.pending ? t("{n} pending", { n: r.outcomes.pending }) : "",
  ].filter(Boolean);
  if (r.effect.closed + r.effect.open > 0) parts.push(t("{closed}/{total} signals closed", { closed: r.effect.closed, total: r.effect.closed + r.effect.open }));
  return parts.join(" · ") || t("Not executed yet");
}

export function AgentRecord({ agent, mine, mayManage, onSignedOut }: { agent: string; mine: boolean; mayManage: boolean; onSignedOut: () => void }) {
  const found = useLoad<Reply>(() => tool("agent_record", { agent }), [agent], onSignedOut);
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState<string>();
  const change = async (name: "give_room" | "take_room", action: string) => {
    setBusy(action);
    setProblem(undefined);
    try {
      await tool(name, { agent, action });
      found.reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(undefined);
    }
  };
  if (found.problem) return <p className="problem">{found.problem}</p>;
  const r = found.data;
  if (!r) return <div className="skeleton short" aria-label={t("Loading")} />;
  const past = r.rooms.filter((room) => room.ended_at);
  return (
    <div className="agent-record">
      {problem ? <p className="problem">{problem}</p> : null}
      {r.actions.length === 0 ? <p className="quiet small">{t("No decisions yet.")}</p> : null}
      <div className="rows">
        {r.actions.map((a) => (
          <div key={a.action} className="row top" data-action={a.action}>
            <div className="grow">
              <div className="small" title={a.meaning}>{actionWords(a.action)}</div>
              <div className="soft t-s">
                {plural(a.decision_count, t("decision"), t("decisions"))}
                {a.alone_count ? ` · ${t("{n} autonomous", { n: a.alone_count })}` : ""}
                {a.waiting_count ? ` · ${t("{n} pending", { n: a.waiting_count })}` : ""}
                {" · "}
                {a.run.clean ? t("{n} consecutive approvals", { n: a.run.approved_in_a_row }) : t("{n}/{needed} consecutive approvals", { n: a.run.approved_in_a_row, needed: a.run.needed })}
              </div>
              <div className="quiet t-s">{outcomeWords(a)}</div>
              {a.room ? (
                <div className="agent-room t-s">
                  <span className="badge">{roomWords(a.room)}</span>
                  <span className="quiet">{t("granted by {who} {when}", { who: a.room.given_by, when: ago(a.room.given_at) })}</span>
                  {mine || mayManage ? (
                    <Button size="s" onClick={() => change("take_room", a.action)} disabled={busy === a.action}>{t("Revoke")}</Button>
                  ) : null}
                </div>
              ) : null}
              {a.suggestion ? (
                <div className="agent-room t-s">
                  <span className="badge decision-badge">{t("Suggested")}</span>
                  <span className="soft">{suggestionWords(a)}</span>
                  {r.you_can_give_room && !a.suggestion.blocked ? (
                    <Button size="s" variant="primary" onClick={() => change("give_room", a.action)} disabled={busy === a.action}>{t("Grant")}</Button>
                  ) : null}
                </div>
              ) : null}
            </div>
            <div className="agent-record-rate t-right">
              <div className="figure-value">{percent(a.approval_rate)}</div>
              <div className="quiet t-s">{t("approved ({n})", { n: a.approved_count + a.declined_count })}</div>
            </div>
          </div>
        ))}
      </div>
      {past.length ? (
        <details className="mt-3 t-s">
          <summary className="quiet">{t("Past auto-approvals · {n}", { n: past.length })}</summary>
          <div className="rows">
            {past.map((room) => (
              <div key={room.room} className="row top">
                <div className="grow">
                  <div>{actionWords(room.action)} · {roomWords(room)}</div>
                  <div className="quiet">
                    {t("Granted by {who} {when} · Revoked by {by} {ended} · {n} auto-applied", {
                      who: room.given_by,
                      when: ago(room.given_at),
                      by: room.ended_by ?? "",
                      ended: room.ended_at ? ago(room.ended_at) : "",
                      n: room.ran_alone_in_it,
                    })}
                  </div>
                </div>
              </div>
            ))}
          </div>
        </details>
      ) : null}
      {r.more ? <p className="quiet t-s mt-2">{t("Based on recent decisions.")}</p> : null}
    </div>
  );
}
