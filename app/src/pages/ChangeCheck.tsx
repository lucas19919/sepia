// What a person should look at before a change goes live: who sees more, what breaks, rows left out, and what Sepia guessed.

import type { ReactNode } from "react";
import { plural, typePlural, andList } from "../format";
import { Button } from "../ui";
import { t } from "../i18n";
import { type Change, type Part, Capital } from "./ChangeShared";
import { WritesToReview } from "./ChangeParts";
import { BREAKS_ABOVE, formatGuess } from "./ChangeTouches";

/** Parts a person has to look at first: ones more people would see, and ones that changed since they were approved. */
function lookAgain(c: Change): Part[] {
  return c.parts.filter((p) => p.change !== "unchanged" && p.change !== "removed" && p.review.state !== "approved" && (p.widens || p.review.state === "changed_since_approval"));
}

/** What keeps a change from being published until somebody has approved it on its own. */
export function mustApprove(c: Change): number {
  return lookAgain(c).filter((p) => p.widens).length + (c.writes_to_review?.length ? 1 : 0);
}

/** How many things there are to check. */
export function countChecks(c: Change): number {
  return lookAgain(c).length + (c.writes_to_review?.length ? 1 : 0) + (c.touches?.breaks.length ?? 0) + (c.touches?.above ? 1 : 0) + (c.tried?.quarantine?.length ?? 0) + (c.drafted.guesses?.length ?? 0);
}

export function ToCheck({ c, can, busy, onApprove, onWrites, onOpen }: { c: Change; can: boolean; busy: boolean; onApprove: (parts: Part[]) => void; onWrites: () => void; onOpen: (type: string) => void }) {
  const row = (key: string, title: ReactNode, sub: ReactNode, end: ReactNode) => (
    <div key={key} className="row" data-check={key}>
      <div className="grow min-w-0">
        <div className="row-title">{title}</div>
        {sub ? <div className="row-sub">{sub}</div> : null}
      </div>
      {end}
    </div>
  );
  return (
    <div className="card rows" aria-label={t("To check")}>
      {lookAgain(c).map((p) => {
        const sees = p.lines.find((l) => l.mark === "~" && /needs? |Who may/.test(l.text))?.text;
        const title = p.type ? <button type="button" className="link-button" onClick={() => onOpen(p.type!)}>{p.name}</button> : p.name;
        return row(
          p.part,
          title,
          p.widens ? sees ?? t("More people can read this than before.") : t("Changed since it was approved"),
          can ? <Button disabled={busy} onClick={() => onApprove([p])}>{t("Approve")}</Button> : null,
        );
      })}
      {c.installs_pack && c.writes_to_review?.length ? <WritesToReview pack={c.installs_pack} writes={c.writes_to_review} busy={busy} onApprove={onWrites} /> : null}
      {c.touches?.breaks.map((b) => row(`${b.kind} ${b.id} ${b.name}`, b.name, <Capital text={andList(b.why)} />, <span className="kind alert">{t("Breaks")}</span>))}
      {c.touches?.above ? <div className="row" data-breaks-above><span className="grow">{t(BREAKS_ABOVE)}</span></div> : null}
      {c.tried?.quarantine?.map((q, i) => row(`left ${i}`, plural(q.rows, t("row"), t("rows")) + ` · ${typePlural(q.type)}`, q.reason, <span className="kind decide">{t("Left out")}</span>))}
      {c.drafted.guesses?.map((g, i) => row(`guess ${i}`, formatGuess(g), null, <span className="kind">{t("Assumed")}</span>))}
    </div>
  );
}
