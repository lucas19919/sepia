// A possible duplicate: what matched, the two records side by side, and what merging does. The score is worked out from
// what the reader may read, and a merge can be undone.

import { Fragment, useEffect, type ReactNode } from "react";
import { IconCheck } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad, useTry } from "../load";
import { formatStamp, label, lower, memberOf, plural, typeLabel } from "../format";
import { t, fill } from "../i18n";
import { Button } from "../ui";
import { SheetLink, Value } from "./Value";
import { usePageKeys } from "../keys";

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

function RecordName({ side, type }: { side?: Side | string; type: string }) {
  if (!side) return null;
  const object = typeof side === "string" ? side : side.object;
  return (
    <SheetLink object={object}>
      {lower(typeLabel(type))} <Value value={typeof side === "string" ? object : (side.title ?? object)} />
    </SheetLink>
  );
}

export function DuplicateView({ id, me, eyebrow, onDecided, onSignedOut }: { id: number; me: Me; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<DuplicateRead>(() => tool("duplicate", { id }), [id], onSignedOut);
  const { busy, problem, setProblem, attempt } = useTry();
  useEffect(() => setProblem(undefined), [id]);
  const d = read.data;
  const mayDecide = d?.state === "open" && d.you_can_decide === true && d.merge?.possible !== false;

  const decide = (decision: "merge" | "reject") =>
    attempt(async () => {
      await tool("decide_duplicate", { id, decision });
      onDecided();
    }, () => read.reload());

  // A merges, and D says they're not the same.
  usePageKeys((key) => {
    if (busy || !mayDecide || !["a", "d"].includes(key)) return false;
    void decide(key === "a" ? "merge" : "reject");
    return true;
  });

  if (read.problem) return <div className="detail-inner"><p className="problem">{read.problem}</p></div>;
  if (!d) return <div className="detail-inner"><div className="skeleton tall" aria-label={t("Loading")} /></div>;
  const type = me.catalog.types.find((x) => x.name === d.type);
  const [a, b] = sides(d);
  const name = (property: string) => label(property, memberOf(type, property)?.unit);
  const merge = d.merge;
  const keeps = merge ? (a?.object === merge.keeps ? a : b) : undefined;
  const folds = merge ? (a?.object === merge.folds ? a : b) : undefined;

  return (
    <div className="detail-inner decision-view duplicate-view" data-duplicate={d.id} data-state={d.state}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">{d.title}</h1>
      <p className="lead">
        {fill(t("{a} and {b} may be one {type}.", { type: lower(typeLabel(d.type)) }), { a: <RecordName side={a ?? d.records[0]} type={d.type} />, b: <RecordName side={b ?? d.records[1]} type={d.type} /> })}
        {" "}{t("Score {n}%.", { n: Math.round(d.score * 100) })}
      </p>

      <div className="btn-row decision-buttons">
        {mayDecide ? (
          <>
            <Button variant="primary" disabled={busy} onClick={() => decide("merge")} data-tip="A" data-tip-below>
              <IconCheck size={16} aria-hidden="true" />
              {t("Merge")}
            </Button>
            <Button disabled={busy} onClick={() => decide("reject")} data-tip="D" data-tip-below>
              {t("Not the same")}
            </Button>
          </>
        ) : (
          <span className="meta">
            {d.state === "open"
              ? merge?.possible === false
                ? t("Records of this type can't be merged")
                : t("Only a person decides")
              : d.decided?.by
                ? t("{state} by {name}", { state: label(d.state), name: d.decided.by })
                : label(d.state)}
            {d.decided?.at ? `, ${formatStamp(d.decided.at)}` : ""}
          </span>
        )}
      </div>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}

      <section className="section" aria-label={t("What matches")}>
        <div className="section-head">
          <h2 className="h2">{t("What matches")}</h2>
        </div>
        <dl className="pairs">
          {d.reasons.map((r) => (
            <Fragment key={`${r.kind}:${r.property}`}>
              <dt>{name(r.property)}</dt>
              <dd>{reasonWords(r)}</dd>
            </Fragment>
          ))}
        </dl>
      </section>

      {a && b && d.compare ? (
        <section className="section" aria-label={t("Side by side")}>
          <div className="section-head">
            <h2 className="h2">{t("Side by side")}</h2>
          </div>
          <div className="table-wrap">
            <table className="table duplicate-compare">
              <thead>
                <tr>
                  <th />
                  <th><RecordName side={a} type={d.type} /></th>
                  <th><RecordName side={b} type={d.type} /></th>
                </tr>
              </thead>
              <tbody>
                {d.compare.map((row) => (
                  <tr key={row.property} data-property={row.property} data-same={row.same === undefined ? undefined : String(row.same)}>
                    <td className="meta">
                      {name(row.property)}
                      {row.kind ? <div className="small">{t("matched")}</div> : null}
                    </td>
                    <td>
                      <Value value={row.a} unit={memberOf(type, row.property)?.unit} />
                      {system(row.from_a) ? <div className="source">{t("from {name}", { name: system(row.from_a) ?? "" })}</div> : null}
                    </td>
                    <td>
                      <Value value={row.b} unit={memberOf(type, row.property)?.unit} />
                      {system(row.from_b) ? <div className="source">{t("from {name}", { name: system(row.from_b) ?? "" })}</div> : null}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      ) : null}

      {merge && keeps && folds ? (
        <div className="section columns">
          <section aria-label={t("What merging does")}>
            <div className="section-head">
              <h2 className="h2">{t("What merging does")}</h2>
            </div>
            <dl className="pairs">
              <dt>{t("Keeps")}</dt>
              <dd>{fill(t("{record}, the older"), { record: <RecordName side={keeps} type={d.type} /> })}</dd>
              <dt>{t("Folds in")}</dt>
              <dd><RecordName side={folds} type={d.type} /></dd>
              <dt>{t("Takes from it")}</dt>
              <dd>{merge.takes.length ? merge.takes.map(name).join(", ") : t("Nothing it doesn't hold")}</dd>
              <dt>{t("Links that move")}</dt>
              <dd>{merge.links_move ? plural(merge.links_move, t("record"), t("records")) : t("None")}</dd>
              <dt>{t("Sepia's own")}</dt>
              <dd>{t("{signals} and {proposals} follow it", { signals: plural(merge.own_move.signals, t("signal"), t("signals")), proposals: plural(merge.own_move.proposals, t("proposal"), t("proposals")) })}</dd>
              {merge.needs ? (
                <>
                  <dt>{t("Clearance")}</dt>
                  <dd>{merge.needs}</dd>
                </>
              ) : null}
              <dt>{t("Undo")}</dt>
              <dd>{t("Yes. Other systems are unchanged.")}</dd>
            </dl>
          </section>
          <section aria-label={t("Before")}>
            <div className="section-head">
              <h2 className="h2">{t("Before")}</h2>
            </div>
            <ul className="timeline">
              {[a, b].map((side) => (
                <li key={side.object}>
                  <span className="dot data" />
                  <span>
                    {fill(t("{record} read from {sources}", { sources: [...new Set((side.source_records ?? []).map((s) => s.source))].join(` ${t("and")} `) || t("its source") }), { record: <RecordName side={side} type={d.type} /> })}
                  </span>
                  <span className="when">{side.first_seen ? formatStamp(side.first_seen) : ""}</span>
                </li>
              ))}
              <li>
                <span className="dot data" />
                <span>{t("Sepia suggested they may be one.")}</span>
                <span className="when">{formatStamp(d.found_at)}</span>
              </li>
            </ul>
          </section>
        </div>
      ) : null}
    </div>
  );
}
