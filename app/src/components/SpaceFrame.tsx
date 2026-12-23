// The frame a space's pages sit in, as Build and Settings have it: a column on the left with the space's name and its
// sections, grouped, each with what it holds or what waits on it, and the page beside it. It stays mounted while the
// person moves between the space's pages, so the column doesn't load again. A page inside it can ask whether it's
// framed, to leave out a trail the column already shows.

import { createContext, useContext, useState, type ReactNode } from "react";
import { Link } from "../router";
import { ColumnTop, PageFold, useColumnFolded } from "./ColumnFold";

export type SpaceSection = {
  href: string;
  label: ReactNode;
  /** An icon, or the type's colour mark, before the label. */
  lead?: ReactNode;
  /** What it holds, or what waits on it, at the row's end. */
  count?: ReactNode;
  on: boolean;
  /** Names the row for tests and links, as `data-nav`. */
  id?: string;
  /** The row's name on hover while the column is folded, when its label isn't plain text. */
  tip?: string;
};

export type SpaceGroup = { label?: string; sections: SpaceSection[] };

const Framed = createContext(false);

/** Whether the page is inside a space's frame, whose column already says where it is. */
export function useFramed(): boolean {
  return useContext(Framed);
}

export function SpaceNav({ title, groups }: { title: string; groups: SpaceGroup[] }) {
  return (
    <nav className="subnav-rail" aria-label={title}>
      <ColumnTop title={title} />
      {groups.map((group, i) => (
        <div key={group.label ?? i} className="subnav-group" role="group" aria-label={group.label}>
          {group.label ? <p className="subnav-group-label" aria-hidden="true">{group.label}</p> : null}
          {group.sections.map((s) => (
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
            </Link>
          ))}
        </div>
      ))}
    </nav>
  );
}

/** A space's column and its page. `routeKey` names the page, so moving to another plays the page's entrance, and the
 * column stays as it is. `folded` starts the column folded on this page, whatever the person chose, for a page
 * that needs the width; its button then opens it on this page alone. */
export function SpaceFrame({ nav, routeKey, folded, children }: { nav: ReactNode; routeKey: string; folded?: boolean; children: ReactNode }) {
  const chosen = useColumnFolded();
  // A page that folds its column starts folded, and its button opens it on that page alone.
  const [openHere, setOpenHere] = useState(false);
  const isFolded = folded ? !openHere : chosen;
  const shell = (
    <div className={`subnav-shell${isFolded ? " folded" : ""}`}>
        {nav}
        <div className="subnav-main min-w-0">
          <div key={routeKey} className="page-enter">
            {children}
          </div>
        </div>
      </div>
  );
  return (
    <Framed.Provider value={true}>
      {folded ? <PageFold.Provider value={{ folded: isFolded, toggle: () => setOpenHere((o) => !o) }}>{shell}</PageFold.Provider> : shell}
    </Framed.Provider>
  );
}
