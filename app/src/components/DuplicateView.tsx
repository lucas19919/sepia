// A possible duplicate: the two records side by side, with what matched marked, and what merging does. The score is
// worked out from what the reader may read, and a merge can be undone.

import type { ReactNode } from "react";
import { tool, type Me } from "../api";
import { useLoad, useTry } from "../load";
import { formatStamp, label, memberOf, plural, typeLabel } from "../format";
import { t, fill } from "../i18n";
import { SheetLink, Value } from "./Value";
import { Compare, Decision, Unread } from "./Decision";

type Reason = { kind: "name" | "identifier" | "address"; property: string; how: string; alike?: number };
type Side = {
  object: string;
  title: unknown;
  values: Record<string, unknown>;
  first_seen?: string | null;
  source_records?: { id: string; source: string; present: boolean }[];
  value_sources?: Record<string, string>;
  links: Record<string, number>;
  own: { signals: number; proposals: number };
};
type Row = { property: string; a: unknown; b: unknown; kind?: Reason["kind"]; how?: string; same?: boolean; from_a?: string | null; from_b?: string | null };

type DuplicateRead = {
  id: number;
  object: string;
  type: string;
  title: string;
  state: "open" | "confirmed" | "rejected" | "undone" | "gone";
  found_at: string;
  score: number;
  reasons: Reason[];
  records: Side[] | string[];
  compare?: Row[];
  merge?: { keeps: string; folds: string; takes: string[]; links_move: number; own_move: { signals: number; proposals: number }; needs?: string | null; possible: boolean };
  you_can_decide?: boolean;
  decided?: { by?: string | null; at?: string | null; note?: unknown };
};

/** What one match was, in words. */
function reasonWords(r: Reason): string {
  if (r.kind === "identifier") return t("the same, ignoring spaces, case and punctuation");
  if (r.kind === "name" && r.how === "also") return t("another name it's known by");
  if (r.kind === "name") return r.how === "same" ? t("the same") : t("alike ({n}%)", { n: Math.round((r.alike ?? 0) * 100) });
  return r.how === "same" ? t("the same place, within 100 m") : t("within a kilometre");
}

/** The system a value came from, from the source row that gave it. */
function system(row?: string | null): string | undefined {
  return row ? row.slice(0, row.indexOf(":") > 0 ? row.indexOf(":") : undefined) : undefined;
}

function sides(d: DuplicateRead): Side[] {
  return typeof d.records[0] === "string" ? [] : (d.records as Side[]);
}

/** The systems a record was read from. */
const sourcesOf = (side: Side): string[] => [...new Set((side.source_records ?? []).map((s) => s.source))];

/** How it was decided, by whom and when. */
export function decidedWords(d: { state: string; decided?: { by?: string | null; at?: string | null } }): string {
  const words = d.decided?.by ? t("{state} by {name}", { state: label(d.state), name: d.decided.by }) : label(d.state);
  return d.decided?.at ? `${words}, ${formatStamp(d.decided.at)}` : words;
}

function RecordName({ side, type }: { side: Side; type: string }) {
  return (
    <SheetLink object={side.object}>
      {typeLabel(type)} <Value value={side.title ?? side.object} />
    </SheetLink>
  );
}

export function DuplicateView({ id, me, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<DuplicateRead>(() => tool("duplicate", { id }), [id], onSignedOut);
  const { busy, problem, attempt } = useTry();
  const d = read.data;
  if (read.problem || !d) return <Unread problem={read.problem} />;
  const { merge } = d;
  const mayDecide = d.state === "open" && d.you_can_decide === true && merge?.possible !== false;
  const decide = (decision: "merge" | "reject") => () =>
    void attempt(async () => {
      await tool("decide_duplicate", { id, decision });
      onDecided();
    }, () => read.reload());

  const type = me.catalog.types.find((x) => x.name === d.type);
  const [a, b] = sides(d);
  const unit = (property: string) => memberOf(type, property)?.unit;
  const name = (property: string) => label(property, unit(property));
  const head = (side: Side) => {
    const from = sourcesOf(side);
    return {
      key: side.object,
      head: <RecordName side={side} type={d.type} />,
      sub: [from.length ? t("from {name}", { name: from.join(` ${t("and")} `) }) : null, side.first_seen ? formatStamp(side.first_seen) : null].filter(Boolean).join(" · "),
    };
  };
  // A record read from one system says which over its column, and only one read from several says it by each value.
  const cell = (side: Side, value: unknown, property: string, row?: string | null) => (
    <>
      <Value value={value} unit={unit(property)} />
      {sourcesOf(side).length > 1 && system(row) ? <div className="source">{t("from {name}", { name: system(row)! })}</div> : null}
    </>
  );

  return (
    <Decision
      data-duplicate={d.id}
      data-state={d.state}
      title={d.title}
      from={<>{eyebrow} · {t("Score {n}%", { n: Math.round(d.score * 100) })}</>}
      yes={mayDecide ? { label: t("Merge"), run: decide("merge") } : undefined}
      no={mayDecide ? { label: t("Not the same"), run: decide("reject") } : undefined}
      said={mayDecide ? undefined : d.state === "open" ? (merge?.possible === false ? t("Records of this type can't be merged") : t("Only a person decides")) : decidedWords(d)}
      note={mayDecide ? t("A merge can be undone. Other systems are unchanged.") : undefined}
      busy={busy}
      problem={problem}
    >
      {a && b && d.compare ? (
        <Compare
          sides={[head(a), head(b)]}
          lines={d.compare.map((row) => {
            const why = d.reasons.find((r) => r.property === row.property);
            return { key: row.property, name: name(row.property), a: cell(a, row.a, row.property, row.from_a), b: cell(b, row.b, row.property, row.from_b), match: why ? reasonWords(why) : undefined };
          })}
        />
      ) : null}
      {merge && a && b ? (
        <section className="section" aria-label={t("What merging does")}>
          <div className="section-head">
            <h2 className="h2">{t("What merging does")}</h2>
          </div>
          <dl className="pairs">
            <dt>{t("Keeps")}</dt>
            <dd>{fill(t("{record}, the older"), { record: <RecordName side={a.object === merge.keeps ? a : b} type={d.type} /> })}</dd>
            <dt>{t("Takes from the other")}</dt>
            <dd>{merge.takes.length ? merge.takes.map(name).join(", ") : t("Nothing it doesn't hold")}</dd>
            {merge.links_move ? (
              <>
                <dt>{t("Links that move")}</dt>
                <dd>{plural(merge.links_move, t("record"), t("records"))}</dd>
              </>
            ) : null}
            {merge.needs ? (
              <>
                <dt>{t("Who can see it")}</dt>
                <dd>{merge.needs}</dd>
              </>
            ) : null}
          </dl>
        </section>
      ) : null}
    </Decision>
  );
}
