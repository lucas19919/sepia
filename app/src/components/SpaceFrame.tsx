// The frame every space's pages sit in, and Settings' too: a column on the left with the space's name and its
// sections, grouped, each with what it holds or what waits on it, and the page beside it. It stays mounted while the
// person moves between the space's pages, so the column doesn't load again.

import type { ReactNode } from "react";
import { t } from "../i18n";
import { Link } from "../router";
import { Column, useColumnFolded } from "./ColumnFold";
import { FoldButton, type Fold } from "./Fold";

export type SpaceSection = {
  href: string;
  label: ReactNode;
  /** An icon, or the type's colour mark, before the label. */
  lead?: ReactNode;
  /** What it holds, or what waits on it, at the row's end. */
  count?: ReactNode;
  /** How many things there need someone, which stands out where a count doesn't. */
  waits?: number;
  on: boolean;
  /** Names the row for tests and links, as `data-nav`. */
  id?: string;
  /** The row's name on hover while the column is folded, when its label isn't plain text. */
  tip?: string;
};

type SpaceGroup = { label?: string; sections: SpaceSection[]; /** Its label opens and closes it, as what's empty in Explore. */ fold?: Fold };

export function SpaceNav({ title, top, groups }: { title: string; /** What stands over the sections, such as a search. */ top?: ReactNode; groups: SpaceGroup[] }) {
  return (
    <Column title={title}>
      {top}
      {groups.map((group, i) => (
        <div key={group.label ?? i} className="subnav-group" role="group" aria-label={group.label}>
          {group.label ? <p className="subnav-group-label" aria-hidden={group.fold ? undefined : "true"}>{group.fold ? <FoldButton name={group.label} fold={group.fold} /> : group.label}</p> : null}
          {(group.fold && !group.fold.open ? [] : group.sections).map((s) => (
            <Link
              key={s.href}
              href={s.href}
              className={`subnav-item${s.on ? " active" : ""}`}
              aria-current={s.on ? "page" : undefined}
              data-nav={s.id}
              data-tip={s.tip ?? (typeof s.label === "string" ? s.label : undefined)}
            >
              {s.lead}
              <span className="subnav-label">{s.label}</span>
              {s.count !== undefined && s.count !== null ? <span className="subnav-count num">{s.count}</span> : null}
              {s.waits ? <span className="subnav-wait" data-waiting={s.waits} aria-label={t("{n} waiting", { n: s.waits })}>{s.waits}</span> : null}
            </Link>
          ))}
        </div>
      ))}
    </Column>
  );
}

/** A space's column and its page. `routeKey` names the page, so moving to another plays the page's entrance, and the
 * column stays as it is. */
export function SpaceFrame({ nav, routeKey, children }: { nav: ReactNode; routeKey: string; children: ReactNode }) {
  return (
    <div className={`subnav-shell${useColumnFolded() ? " folded" : ""}`}>
      {nav}
      <div className="subnav-main min-w-0">
        <div key={routeKey}>{children}</div>
      </div>
    </div>
  );
}
