// The rows Home and Explore's front share: one of the person's lists, and something opened lately.

import type { ReactNode } from "react";
import type { KeptList } from "../api";
import { formatNumber } from "../format";
import { t } from "../i18n";
import { listHref } from "../listquery";
import { Link } from "../router";
import { Withheld } from "./Value";

/** A kept list opens by its id alone. Its question is read from Sepia, as the reader may read it, never carried in the
 * address, so a list shared with someone is the owner's question and nothing else. */
export const listPath = (l: KeptList) => listHref(l.type ?? "", { list: l.id });

/** One of the reader's lists, or one shared with them, as Home lists those pinned to it: what it is, and how many
 * records it holds for them now. */
export function ListRow({ list }: { list: KeptList }) {
  if (list.withheld) {
    return (
      <div className="row">
        <div className="grow">
          <div className="row-title"><Withheld /></div>
          <div className="row-sub">{t("Shared by {name}", { name: list.owner })}</div>
        </div>
      </div>
    );
  }
  const sub = list.mine
    ? (list.pinned ? t("Pinned to Home") : null)
    : list.pinned ? t("Shared by {name} · Pinned to Home", { name: list.owner }) : t("Shared by {name}", { name: list.owner });
  return (
    <Link className="row" href={listPath(list)}>
      <div className="grow">
        <div className="row-title" data-said>{list.title}</div>
        {sub ? <div className="row-sub">{sub}</div> : null}
      </div>
      <div className="amount">
        <b className="num">{list.total !== undefined ? formatNumber(list.total) : list.problem ? "–" : ""}</b>
        {list.problem ? <div className="meta">{t("Error")}</div> : null}
      </div>
    </Link>
  );
}

/** One line of the card beside the types: an icon, what it is with a quieter line under it, and a count. */
export function Item({ icon, title, sub, count, said = true }: { icon: ReactNode; title: ReactNode; sub?: ReactNode; count?: ReactNode; said?: boolean }) {
  return (
    <>
      <span className="explore-item-icon">{icon}</span>
      <span className="explore-item-what">
        <b data-said={said ? true : undefined}>{title}</b>
        {sub ? <span>{sub}</span> : null}
      </span>
      <span className="small soft num">{count}</span>
    </>
  );
}
