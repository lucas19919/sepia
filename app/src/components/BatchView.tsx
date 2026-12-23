// A batch: alike decisions decided together, so twenty alike reminders don't take twenty decisions. It opens
// beside the queue like one decision does. A few are shown in full to check first, the most at stake, the least and
// one between, each as the decision view shows it. Below them is every decision in the batch, and any can be left
// out. Approving or declining the batch decides each one on its own, through the guard and onto the record, so the
// answer says what came of each, and one that couldn't be decided says why.

import { useState, type ReactNode } from "react";
import { IconCheck } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { describe, useLoad } from "../load";
import { ago, formatAmount, label, lower, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { Button, Checkbox } from "../ui";
import { SheetLink, Value } from "./Value";
import { DeclineBox, undoWords, WhatChanges, Why, type DecisionRead } from "./DecisionView";

type Money = { amount: number | string; currency: string };

export type BatchMember = {
  run: number;
  key: string;
  object?: string;
  record?: unknown;
  from?: { name?: string | null; kind?: string | null };
  stake: { severity?: string; amount?: Money };
  since: string;
  late: boolean;
  approvals_still_needed?: number;
};

export type Batch = {
  key: string;
  kind: "approve";
  type: string;
  action: string;
  meaning?: string | null;
  count: number;
  more?: number;
  totals: Money[];
  from: { name: string; kind?: string | null; count: number }[];
  need_more_eyes: number;
  samples: number[];
  members: BatchMember[];
  undo?: string;
  sends_to?: string;
};

export type Batches = { batches: Batch[]; more?: boolean };

type Outcome = { id: number; state?: string; error?: string; message?: string; fix?: string };
type Decided = { decision: "approve" | "decline"; decided: number; refused: number; each: Outcome[] };

/** Who proposed them, in a few words: "pat", "pat and chaser, an agent", "pat and 3 others". */
export function proposers(batch: Batch): string {
  const name = (f: Batch["from"][number]) => (f.kind === "agent" ? t("{name} (agent)", { name: f.name }) : f.name);
  const [first, second, ...rest] = batch.from;
  if (!first) return "";
  if (!second) return name(first);
  if (rest.length === 0) return t("{first} and {second}", { first: name(first), second: name(second) });
  return t("{first} and {n} others", { first: name(first), n: rest.length + 1 });
}

/** Where a decision stands once the batch is decided, in a person's words. */
function stateWords(state?: string): string {
  if (state === "pending") return t("Pending");
  if (state === "done") return t("Done");
  if (state === "waiting") return t("Needs 1 more approval");
  if (state === "declined") return t("Declined");
  return label(state ?? "");
}

export function totalWords(totals: Money[]): string {
  return totals.map((m) => formatAmount(m.amount, m.currency)).join(` ${t("and")} `);
}

/** One decision in a batch, named by its record. */
function Named({ type, member }: { type: string; member: BatchMember }) {
  if (!member.object) return <>{t("A new {type}", { type: lower(typeLabel(type)) })}</>;
  return (
    <SheetLink object={member.object}>
      {typeLabel(type)} <Value value={member.record ?? member.object} />
    </SheetLink>
  );
}

/** One of the few to check, in full, as the decision view shows it. */
function Sample({ member, type, me, left, onLeave, onSignedOut }: { member: BatchMember; type: string; me: Me; left: boolean; onLeave: (out: boolean) => void; onSignedOut: () => void }) {
  const read = useLoad<DecisionRead>(() => tool("decision", { id: member.run }), [member.run], onSignedOut);
  const d = read.data;
  const info = me.catalog.types.find((t) => t.name === type);
  return (
    <article className="card batch-sample" data-sample={member.run} aria-label={t("To check: decision {run}", { run: member.run })}>
      <div className="batch-sample-head">
        <h3 className="batch-sample-title grow">
          <Named type={type} member={member} />
        </h3>
        {member.stake.amount ? <span className="num queue-amount">{formatAmount(member.stake.amount.amount, member.stake.amount.currency)}</span> : null}
        <Checkbox checked={!left} onChange={(on) => onLeave(!on)} label={t("Include")} />
      </div>
      {read.problem ? <p className="problem">{read.problem}</p> : !d ? <div className="skeleton" aria-label={t("Loading")} /> : (
        <>
          <WhatChanges d={d} type={info} />
          <Why d={d} />
        </>
      )}
    </article>
  );
}

export function BatchView({ batch, me, eyebrow, onDecided, onSignedOut }: { batch: Batch; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const [left, setLeft] = useState<Set<number>>(new Set());
  const [declining, setDeclining] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [result, setResult] = useState<Decided>();
  const leave = (run: number, out: boolean) =>
    setLeft((was) => {
      const next = new Set(was);
      if (out) next.add(run);
      else next.delete(run);
      return next;
    });
  const chosen = batch.members.filter((m) => !left.has(m.run));
  const n = chosen.length;
  const many = lower(typePlural(batch.type));
  const byRun = new Map(batch.members.map((m) => [m.run, m]));
  const samples = batch.samples.map((id) => byRun.get(id)).filter((m): m is BatchMember => m !== undefined);
  const outcomes = new Map((result?.each ?? []).map((o) => [o.id, o]));

  const decide = async (decision: "approve" | "decline", note?: string) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const done = (await tool("decide_batch", { ids: chosen.map((m) => m.run), decision, batch: batch.key, ...(note ? { note } : {}) })) as Decided;
      setResult(done);
      setDeclining(false);
      onDecided();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="detail-inner batch-view" data-batch={batch.key} data-decided={result ? "" : undefined}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">
        {t("{action} for {count}", { action: label(batch.action), count: plural(batch.count, lower(typeLabel(batch.type)), many) })}
      </h1>

      {result ? (
        <div className="batch-outcome" role="status">
          <p className="lead">
            <IconCheck size={18} aria-hidden="true" /> {result.decision === "decline" ? t("{n} declined", { n: result.decided }) : t("{n} approved", { n: result.decided })}
            {result.refused ? t(", {n} failed", { n: result.refused }) : ""}.
          </p>
        </div>
      ) : (
        <div className="btn-row decision-buttons">
          <Button variant="primary" disabled={busy || n === 0} onClick={() => decide("approve")}>
            <IconCheck size={16} aria-hidden="true" />
            {t("Approve {n}", { n })}
          </Button>
          <Button disabled={busy || n === 0} onClick={() => setDeclining(true)}>
            {t("Decline {n}", { n })}
          </Button>
          {left.size ? <span className="meta">{t("{n} excluded", { n: left.size })}</span> : null}
        </div>
      )}
      {declining && !result ? <DeclineBox busy={busy} onDecline={(why) => decide("decline", why)} onCancel={() => setDeclining(false)} /> : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}

      <dl className="pairs batch-pairs">
        {batch.totals.length ? (
          <>
            <dt>{t("Total at stake")}</dt>
            <dd className="num">{totalWords(batch.totals)}</dd>
          </>
        ) : null}
        {batch.sends_to ? (
          <>
            <dt>{t("Sends")}</dt>
            <dd>
              {t("{what}, to {whom}", { what: label(batch.sends_to.split(".")[1] ?? ""), whom: lower(label(batch.sends_to.split(".")[0] ?? "")) })}
            </dd>
          </>
        ) : null}
        <dt>{t("Reversible")}</dt>
        <dd>{undoWords(batch.undo)}</dd>
        <dt>{t("Approvers")}</dt>
        <dd>{batch.need_more_eyes === 0 ? t("You") : t("You and 1 more for {n}", { n: batch.need_more_eyes })}</dd>
      </dl>

      {samples.length && !result ? (
        <section className="section" aria-label={t("Samples")}>
          <div className="section-head">
            <h2 className="h2">{t("Samples")}</h2>
          </div>
          {samples.map((m) => (
            <Sample key={m.run} member={m} type={batch.type} me={me} left={left.has(m.run)} onLeave={(out) => leave(m.run, out)} onSignedOut={onSignedOut} />
          ))}
        </section>
      ) : null}

      <section className="section" aria-label={t("In the batch")}>
        <div className="section-head">
          <h2 className="h2">{t("All {n}", { n: batch.count })}</h2>
        </div>
        {batch.more ? <p className="meta">{t("+{n} more in next batch", { n: batch.more })}</p> : null}
        <div className="table-wrap">
        <table className="table batch-members">
          <thead>
            <tr>
              <th aria-label={t("Include")} />
              <th>{typeLabel(batch.type)}</th>
              <th>{t("Proposed by")}</th>
              <th>{result ? t("Status") : t("Waiting")}</th>
              <th className="amount">{t("At stake")}</th>
            </tr>
          </thead>
          <tbody>
            {batch.members.map((m) => {
              const o = outcomes.get(m.run);
              return (
                <tr key={m.run} data-run={m.run} data-outcome={o ? (o.error ?? o.state) : undefined}>
                  <td>
                    <Checkbox checked={!left.has(m.run)} onChange={(on) => leave(m.run, !on)} disabled={!!result} aria-label={t("Include decision {run}", { run: m.run })} />
                  </td>
                  <td>
                    <Named type={batch.type} member={m} />
                    {batch.samples.includes(m.run) && !result ? <span className="meta"> · {t("sample")}</span> : null}
                  </td>
                  <td>{m.from?.kind === "agent" ? t("{name} (agent)", { name: m.from.name ?? "" }) : m.from?.name}</td>
                  <td>
                    {o ? (
                      o.error ? (
                        <span className="queue-late">{o.message}</span>
                      ) : (
                        stateWords(o.state)
                      )
                    ) : result ? (
                      <span className="soft">{t("Excluded")}</span>
                    ) : (
                      ago(m.since).replace(" ago", "")
                    )}
                  </td>
                  <td className="amount">{m.stake.amount ? formatAmount(m.stake.amount.amount, m.stake.amount.currency) : null}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
        </div>
      </section>
    </div>
  );
}
