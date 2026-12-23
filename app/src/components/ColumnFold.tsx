// Whether the spaces' own columns are folded to their icons: one choice for every space, kept on this browser as the
// sidebar's is. The frame (Shell) marks itself with it, and each column's title carries the button that changes it.

import { createContext, useContext, useEffect, useRef, useState } from "react";
import { IconLayoutSidebar } from "@tabler/icons-react";
import { t } from "../i18n";
import { usePath } from "../router";
import { keepInView } from "../slide";

const KEPT = "sepia.column.folded";
const listeners = new Set<() => void>();

function read(): boolean {
  try {
    return window.localStorage.getItem(KEPT) === "1";
  } catch {
    return false;
  }
}

let folded = read();

export function useColumnFolded(): boolean {
  const [, redraw] = useState(0);
  useEffect(() => {
    const listener = () => redraw((n) => n + 1);
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }, []);
  return folded;
}

function setFolded(next: boolean) {
  folded = next;
  try {
    window.localStorage.setItem(KEPT, next ? "1" : "0");
  } catch {
    // A browser that keeps nothing keeps it folded or open until it reloads.
  }
  listeners.forEach((listener) => listener());
}

/** A page's own fold, for a page that folds its column by default, such as a case's canvas: folded or not, and the
 * way to change it there alone. */
export const PageFold = createContext<{ folded: boolean; toggle: () => void } | null>(null);

/** Whether this column is folded: by its page, when the page folds it, or as the person chose for every space. */
export function useFolded(): boolean {
  const page = useContext(PageFold);
  const chosen = useColumnFolded();
  return page ? page.folded : chosen;
}

/** A column's title row, in its first row's place, level with the rail's first: the button that folds it, its icon on
 * the line the rows' icons are on, and the space's name. */
export function ColumnTop({ title }: { title: string }) {
  const page = useContext(PageFold);
  const isFolded = useFolded();
  const top = useRef<HTMLDivElement>(null);
  const path = usePath();
  // On a phone the column is a row that slides, so the open section is brought into it.
  useEffect(() => keepInView(top.current?.parentElement, ".subnav-item.active"), [path]);
  const name = isFolded ? t("Expand {name}", { name: title }) : t("Collapse {name}", { name: title });
  return (
    <div ref={top} className="subnav-top">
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
