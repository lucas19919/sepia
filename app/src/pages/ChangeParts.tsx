// A change's parts, each as a plain diff and as written, the steps it has been through, and the map of what it adds.

import { IconCheck } from "@tabler/icons-react";
import type { Me } from "../api";
import { formatNumber, formatStamp, label, plural, typePlural } from "../format";
import { Button } from "../ui";
import { GraphCanvas, type GEdge, type GNode } from "../components/GraphCanvas";
import { useTypeColours } from "./Graph";
import { t } from "../i18n";
import { type Part, type Change, who } from "./ChangeShared";

/** Who started a change, and the AI they drafted it with, if one did. */
export function startedBy(me: Me, c: Change): string {
  return c.started.with ? t("{with}, as {who}", { with: c.started.with, who: who(me, c.started.by) }) : who(me, c.started.by);
}

/** A pack's writes to other systems that wait for a person: approved here, by someone signed in, never by an AI.
 * Publishing waits until they are. */
export function WritesToReview({ pack, writes, busy, onApprove }: { pack: string; writes: string[]; busy: boolean; onApprove: () => void }) {
  return (
    <div className="writes-row" data-writes={pack}>
      <div className="grow">
        <div className="row-title">{t("Writes to other systems")}</div>
        <div className="row-sub"><code>{writes.join(", ")}</code>{" "}{t("each one approved")}</div>
      </div>
      <span className="kind decide">{t("Needs a person")}</span>
      <Button disabled={busy} onClick={onApprove}>{t("Approve")}</Button>
    </div>
  );
}

/** Where a change has got to, as five steps. */
export function Steps({ me, c }: { me: Me; c: Change }) {
  const by = startedBy(me, c);
  const started = c.how === "rollback" ? t("By {who}", { who: by }) : c.how === "problem" ? t("Data fix") : c.how === "gap" ? t("From a gap · {who}", { who: by }) : c.how === "watch" ? t("Watch · {who}", { who: by }) : c.how === "source" ? t("New source · {who}", { who: by }) : c.how === "types" ? t("New types · {who}", { who: by }) : c.how === "app" ? t("App · {who}", { who: by }) : t("By {who}", { who: by });
  // A watch's rule is written by Sepia from the watch, with no model, and loads nothing, so there's nothing to try.
  // Types Sepia keeps are written out whole, and no source fills them, so there's nothing to try either.
  const watch = c.kind === "watch";
  const adds = c.kind === "add" || c.kind === "app";
  const drafted = c.kind === "rollback" ? t("Restores v{n}", { n: String(c.rolls_back_to) }) : watch ? t("Written from the watch") : adds ? t("Written out whole") : c.drafted.at ? `${formatStamp(c.drafted.at)}` : c.working?.step === "draft" ? t("Drafting…") : c.working ? t("Inspecting sources…") : t("Pending");
  const tried = watch || adds ? t("Applies immediately") : c.tried?.loaded_when_live ? t("Verified in v{n}", { n: c.tried.loaded_when_live }) : c.tried?.at ? formatStamp(c.tried.at) : t("Pending");
  const published = Boolean(c.published);
  const draftedOrPublished = Boolean(c.drafted.at) || c.kind === "rollback" || c.state === "drafted" || published;
  const noApprovalNeeded = draftedOrPublished && c.to_review === 0;
  const all = (c.to_review > 0 && c.reviewed === c.to_review) || noApprovalNeeded;
  const step = (done: boolean, wait: boolean, title: string, text: string, id?: string) => (
    <li className={done ? "done" : wait ? "wait" : ""} id={id}>
      <b>{done ? <IconCheck size={14} aria-hidden="true" /> : null}{title}</b>
      <span className="meta">{text}</span>
    </li>
  );
  return (
    <ol className="change-steps" aria-label={t("Status")}>
      {step(true, false, t("Started"), `${started} · ${formatStamp(c.started.at)}`)}
      {step(draftedOrPublished, false, t("Drafted"), c.drafted.at || c.kind === "rollback" || watch || c.working || !(c.state === "drafted" || c.published) ? drafted : t("Done"))}
      {step(Boolean(c.tried) || watch || (adds && draftedOrPublished), false, t("Trial sync"), tried)}
      {step(all || published, !published && c.state === "drafted" && !all, t("Reviewed"), c.to_review ? t("{done}/{total} reviewed", { done: c.reviewed, total: c.to_review }) : noApprovalNeeded ? t("No approval needed") : t("Pending"))}
      {step(published, false, t("Published"), c.published ? `v${c.published.number} · ${formatStamp(c.published.at)}` : t("Pending"))}
    </ol>
  );
}

/** One part (with optional nested actions belonging to that type), as a plain diff or code, with its review. */
export function PartCard({
  me,
  part,
  nestedActions = [],
  language,
  can,
  busy,
  onApprove,
}: {
  me: Me;
  part: Part;
  nestedActions?: Part[];
  language: boolean;
  can: boolean;
  busy: boolean;
  onApprove: (part: Part) => void;
}) {
  const ok = part.review.state === "approved";
  const tag = part.change === "new" ? t("New") : part.change === "removed" ? t("Removed") : t("Changed");
  const allActionsRemoved = nestedActions.length > 0 && nestedActions.every((a) => a.change === "removed");
  const cleanActionName = (a: Part) => {
    const idx = a.name.indexOf(", on ");
    return idx > 0 ? a.name.slice(0, idx) : a.name;
  };
  return (
    <div className="card change-part" id={`part-${part.part}`} data-part={part.part}>
      <div className="change-part-head">
        <span className="name">{part.name}</span>
        <span className={`kind${part.change === "removed" ? " alert" : part.change === "new" ? " ok" : ""}`}>{tag}</span>
        {part.widens ? <span className="kind decide">{t("Widens access")}</span> : null}
        <span className="grow" />
        {part.change === "removed" ? null : (
          <span className={`kind${ok ? "" : " decide"}`}>
            {ok ? (part.review.kept_from ? t("Approved (v{n})", { n: part.review.kept_from }) : t("Approved by {who}", { who: who(me, part.review.by) })) : part.review.state === "changed_since_approval" ? t("Needs re-review") : t("Unreviewed")}
          </span>
        )}
        {!ok && can && part.change !== "removed" ? <Button size="s" disabled={busy} onClick={() => onApprove(part)}>{t("Approve")}</Button> : null}
      </div>
      {language ? (
        <WrittenDiff draft={part.written.draft} live={part.written.live} />
      ) : (
        <ul className="diff">
          {part.lines.map((l, i) => (
            <li key={i}>
              <span className={`mark ${l.mark === "+" ? "add" : l.mark === "-" ? "del" : "chg"}`} aria-label={l.mark === "+" ? t("Added") : l.mark === "-" ? t("Removed") : t("Changed")}>{l.mark === "-" ? "−" : l.mark}</span>
              <span>{l.text}</span>
              <span className="meta">{l.from ?? ""}</span>
            </li>
          ))}
        </ul>
      )}
      {nestedActions.length > 0 ? (
        allActionsRemoved && !language ? (
          <details className="change-nested-group">
            <summary className="change-nested-summary">
              <span className="mark del">−</span>
              <span>{t("{count} removed: {list}", { count: plural(nestedActions.length, t("action"), t("actions")), list: nestedActions.map(cleanActionName).join(", ") })}</span>
            </summary>
            <ul className="diff change-nested-list">
              {nestedActions.map((a) => (
                <li key={a.part} data-part={a.part}>
                  <span className="mark del">−</span>
                  <span>{cleanActionName(a)}</span>
                  <span className="meta">{t("Clearance: {needs}.", { needs: a.needs })}</span>
                </li>
              ))}
            </ul>
          </details>
        ) : (
          <div className="change-nested-actions">
            <div className="change-nested-label">{t("Actions ({n})", { n: nestedActions.length })}</div>
            {nestedActions.map((a) => {
              const aOk = a.review.state === "approved";
              const aTag = a.change === "new" ? t("New") : a.change === "removed" ? t("Removed") : t("Changed");
              return (
                <div key={a.part} className="change-nested-item" id={`part-${a.part}`} data-part={a.part}>
                  <div className="change-nested-head">
                    <span className="name">{cleanActionName(a)}</span>
                    <span className="kind">{aTag}</span>
                    {a.widens ? <span className="kind decide">{t("Widens access")}</span> : null}
                    <span className="meta">{t("Clearance: {needs}.", { needs: a.needs })}</span>
                    <span className="grow" />
                    {a.change === "removed" ? null : (
                      <span className={`kind${aOk ? "" : " decide"}`}>
                        {aOk ? t("Approved") : a.review.state === "changed_since_approval" ? t("Needs re-review") : t("Unreviewed")}
                      </span>
                    )}
                    {!aOk && can && a.change !== "removed" ? <Button size="s" disabled={busy} onClick={() => onApprove(a)}>{t("Approve")}</Button> : null}
                  </div>
                  {language ? (
                    <WrittenDiff draft={a.written.draft} live={a.written.live} />
                  ) : a.lines.length ? (
                    <ul className="diff">
                      {a.lines.map((l, i) => (
                        <li key={i}>
                          <span className={`mark ${l.mark === "+" ? "add" : l.mark === "-" ? "del" : "chg"}`}>{l.mark === "-" ? "−" : l.mark}</span>
                          <span>{l.text}</span>
                          <span className="meta">{l.from ?? ""}</span>
                        </li>
                      ))}
                    </ul>
                  ) : null}
                </div>
              );
            })}
          </div>
        )
      ) : null}
      <p className="meta change-part-foot">
        {t("Clearance: {needs}.", { needs: part.needs })}
        {part.tried?.records != null
          ? ` ${t("Trial: {records}", { records: plural(part.tried.records, t("record"), t("records")) })}${part.tried.quarantined ? `, ${t("{n} quarantined", { n: formatNumber(part.tried.quarantined) })}` : ""}.`
          : ""}
      </p>
    </div>
  );
}

const NEWLINE = String.fromCharCode(10);

type DiffOp = { kind: "ctx" | "add" | "del"; line: string };

/** Interleaved unified diff between `was` and `now` via LCS. */
function unifiedDiff(was: string[], now: string[]): DiffOp[] {
  const m = was.length;
  const n = now.length;
  const table = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      table[i][j] = was[i] === now[j] ? table[i + 1][j + 1] + 1 : Math.max(table[i + 1][j], table[i][j + 1]);
    }
  }
  const out: DiffOp[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (was[i] === now[j]) {
      out.push({ kind: "ctx", line: now[j] });
      i++;
      j++;
    } else if (table[i + 1][j] >= table[i][j + 1]) {
      out.push({ kind: "del", line: was[i] });
      i++;
    } else {
      out.push({ kind: "add", line: now[j] });
      j++;
    }
  }
  while (i < m) out.push({ kind: "del", line: was[i++] });
  while (j < n) out.push({ kind: "add", line: now[j++] });
  return out;
}

/** A part rendered as an interleaved unified diff. */
function WrittenDiff({ draft, live }: { draft?: string | null; live?: string | null }) {
  const lines = (text?: string | null) => (text ? text.trimEnd().split(NEWLINE) : []);
  const ops = unifiedDiff(lines(live), lines(draft));
  return (
    <pre className="language">
      {ops.map((op, i) => (
        <span key={i} className={op.kind}>
          {op.kind === "add" ? "+ " : op.kind === "del" ? "- " : "  "}
          {op.line}
          {NEWLINE}
        </span>
      ))}
    </pre>
  );
}

/** The change on the map: what it adds and changes, and the types they link to. Picking one goes to its part. */
export function ChangeMap({ me, c }: { me: Me; c: Change }) {
  const colourOf = useTypeColours(me);
  if (c.map.types.length === 0) return null;
  const nodes: GNode[] = c.map.types.map((ty) => ({
    id: ty.name,
    label: typePlural(ty.name),
    sub: ty.change === "new" ? `${t("New")}${ty.records != null ? ` · ${formatNumber(ty.records)}` : ""}` : ty.change === "changed" ? t("Changed") : ty.change === "removed" ? t("Removed") : ty.records != null ? formatNumber(ty.records) : t("Unchanged"),
    type: ty.name,
    card: true,
    focus: ty.change !== "unchanged",
    faded: ty.change === "removed",
  }));
  const edges: GEdge[] = c.map.links.map((l) => ({ from: l.from, to: l.to, label: label(l.name).toLowerCase(), arrow: true, highlight: l.new }));
  const go = (id?: string) => id && document.getElementById(`part-${id}`)?.scrollIntoView({ behavior: "smooth", block: "center" });
  return (
    <section className="section" aria-label={t("Affected types")}>
      <div className="section-head"><h2 className="section-title">{t("Affected types")}</h2></div>
      <div className="map-wrap" data-said>
        <GraphCanvas nodes={nodes} edges={edges} colourOf={colourOf} onSelect={go} onOpen={go} height={280} labelEdges rows label={t("Affected model types")} />
      </div>
    </section>
  );
}
