// Whether the spaces' own columns are folded to their icons: one choice for every space, kept on this browser as the
// sidebar's is. The frame (Shell) marks itself with it, and each column's title carries the button that changes it.

import { createContext, useContext, useSyncExternalStore, type ReactNode } from "react";
import { IconLayoutSidebar } from "@tabler/icons-react";
import { t } from "../i18n";
import { usePhone } from "../phone";
import { PhoneSections } from "./PhoneFrame";
import { watchers } from "../store";

const KEPT = "sepia.column.folded";
const { tell, subscribe } = watchers();

function read(): boolean {
  try {
    return window.localStorage.getItem(KEPT) === "1";
  } catch {
    return false;
  }
}

let folded = read();

export function useColumnFolded(): boolean {
  return useSyncExternalStore(subscribe, () => folded);
}

function setFolded(next: boolean) {
  folded = next;
  try {
    window.localStorage.setItem(KEPT, next ? "1" : "0");
  } catch {
    // A browser that keeps nothing keeps it folded or open until it reloads.
  }
  tell();
}

/** A page's own fold, for a page that folds its column by default, such as a case's canvas: folded or not, and the
 * way to change it there alone. */
export const PageFold = createContext<{ folded: boolean; toggle: () => void } | null>(null);

/** Whether this column is folded: by its page, when the page folds it, or as the person chose for every space. */
function useFolded(): boolean {
  const page = useContext(PageFold);
  const chosen = useColumnFolded();
  return page ? page.folded : chosen;
}

/** A space's sections: the column beside its pages, or on a phone the sheet the top bar's title opens. */
export function Column({ title, children }: { title: string; children: ReactNode }) {
  if (usePhone()) return <PhoneSections title={title}>{children}</PhoneSections>;
  return (
    <nav className="subnav-rail" aria-label={title}>
      <ColumnTop title={title} />
      {children}
    </nav>
  );
}

/** A column's title row, in its first row's place, level with the rail's first: the button that folds it, its icon on
 * the line the rows' icons are on, and the space's name. */
function ColumnTop({ title }: { title: string }) {
  const page = useContext(PageFold);
  const isFolded = useFolded();
  const name = isFolded ? t("Expand {name}", { name: title }) : t("Collapse {name}", { name: title });
  return (
    <div className="subnav-top">
      <button
        type="button"
        className="subnav-fold"
        data-tip={name}
        aria-label={name}
        aria-pressed={isFolded}
        onClick={() => (page ? page.toggle() : setFolded(!isFolded))}
      >
        {/* The same glyph as the rail's own toggle, beside it. */}
        <IconLayoutSidebar className="icon" aria-hidden="true" />
      </button>
      <p className="subnav-heading">{title}</p>
    </div>
  );
}
