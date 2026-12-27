// A possible match across types, laid out as a possible duplicate is. Confirm links the two and keeps who and why, and
// Not the same is never suggested again.

import type { ReactNode } from "react";
import { tool, type Me } from "../api";
import { useLoad, useTry } from "../load";
import { label, lower, memberOf, typeLabel } from "../format";
import { t } from "../i18n";
import { SheetLink, Value } from "./Value";
import { Compare, Decision, Unread, type Line } from "./Decision";
import { decidedWords } from "./DuplicateView";

type Reason = { kind: "name" | "identifier"; from: string; to: string; how: "same" | "similar" | "also"; alike?: number };
type Side = { object: string; type: string; title: unknown; values: Record<string, unknown>; signals: number };

type MatchRead = {
  id: number;
  title: string;
  state: "open" | "confirmed" | "rejected" | "gone";
  found_at: string;
  score: number;
  reasons: Reason[];
  link: { name: string; from: string; to: string; meaning?: string | null; inverse?: string | null };
  records: Side[];
  confirm: { links: string; to: string; as: string };
  you_can_decide?: boolean;
  decided?: { by?: string | null; at?: string | null; note?: unknown };
};

/** What one match was, in words. */
function reasonWords(r: Reason): string {
  if (r.kind === "identifier") return r.how === "same" ? t("the same identifier, written differently") : t("almost the same identifier: a digit off or swapped");
  if (r.how === "also") return t("another name it's known by");
  return r.how === "same" ? t("the same name") : t("a similar name ({n}%)", { n: Math.round((r.alike ?? 0) * 100) });
}

function RecordName({ side }: { side: Side }) {
  return (
    <SheetLink object={side.object}>
      {typeLabel(side.type)} <Value value={side.title ?? side.object} />
    </SheetLink>
  );
}

export function MatchView({ id, me, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<MatchRead>(() => tool("possible_match", { id }), [id], onSignedOut);
  const { busy, problem, attempt } = useTry();
  const d = read.data;
  if (read.problem || !d) return <Unread problem={read.problem} />;
  const mayDecide = d.state === "open" && d.you_can_decide === true;
  const decide = (decision: "confirm" | "reject") => (why: string) =>
    void attempt(async () => {
      await tool("decide_match", why ? { id, decision, note: why } : { id, decision });
      onDecided();
    }, () => read.reload());

  const [a, b] = d.records;
  const unit = (side: Side, property: string) => memberOf(me.catalog.types.find((x) => x.name === side.type), property)?.unit;
  const name = (side: Side, property: string) => label(property, unit(side, property));
  const cell = (side: Side, property?: string) => (property && property in side.values ? <Value value={side.values[property]} unit={unit(side, property)} /> : null);
  // What matched first, whatever each type calls it, then the rest, those of one name together.
  const matched: Line[] = d.reasons.map((r) => {
    const [first, second] = [name(a, r.from), name(b, r.to)];
    return { key: `${r.kind}:${r.from}`, name: first === second ? first : t("{first} and {second}", { first, second: lower(second) }), a: cell(a, r.from), b: cell(b, r.to), match: reasonWords(r) };
  });
  const rest = (side: Side, done: string[]) => Object.keys(side.values).filter((p) => !done.includes(p));
  const [ofA, ofB] = [rest(a, d.reasons.map((r) => r.from)), rest(b, d.reasons.map((r) => r.to))];
  const others: Line[] = [...new Set([...ofA, ...ofB])].map((p) => ({ key: p, name: name(ofA.includes(p) ? a : b, p), a: ofA.includes(p) ? cell(a, p) : null, b: ofB.includes(p) ? cell(b, p) : null }));

  return (
    <Decision
      data-match={d.id}
      data-state={d.state}
      title={d.title}
      from={<>{eyebrow} · {t("Score {n}%", { n: Math.round(d.score * 100) })}</>}
      yes={mayDecide ? { label: t("Confirm"), asks: t("Why they're the same"), send: t("Confirm and link"), run: decide("confirm") } : undefined}
      no={mayDecide ? { label: t("Not the same"), run: decide("reject") } : undefined}
      said={mayDecide ? undefined : d.state === "open" ? t("Only a person decides") : decidedWords(d)}
      note={mayDecide ? t("Links the two as {link}. Other systems are unchanged.", { link: lower(label(d.link.name)) }) : undefined}
      busy={busy}
      problem={problem}
    >
      {d.decided?.note ? (
        <p className="decision-reason" data-said>
          <Value value={d.decided.note} />
        </p>
      ) : null}
      <Compare sides={[{ key: a.object, head: <RecordName side={a} /> }, { key: b.object, head: <RecordName side={b} /> }]} lines={[...matched, ...others]} />
    </Decision>
  );
}
