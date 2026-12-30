// What opens on the card's right, beside the page: a record's sheet, the copilot, and a page's own sheets, such as an
// app's, a system to connect or an external tool. Each is a column of the card, so the page narrows and reflows beside
// it rather than lying under it. Its left edge drags to make it wider or narrower, which this browser remembers for each
// kind, and it can fill the card and go back.

import { createContext, useContext, useLayoutEffect, useRef, useState, type HTMLAttributes, type KeyboardEvent, type PointerEvent, type ReactNode, type Ref } from "react";
import { createPortal } from "react-dom";
import { IconArrowsDiagonal, IconArrowsDiagonalMinimize2 } from "@tabler/icons-react";
import { Button } from "../ui";
import { Beside } from "../ui/Beside";
import { t } from "../i18n";
import { usePhone } from "../phone";

/** Sheets share one width. What's read in one, such as a thread, is wider, and the copilot has its own. */
type DockKind = "sheet" | "read" | "ask";

const WIDTH = { sheet: 460, read: 640, ask: 400 };
const NARROWEST = 320;
/** What's left of the page beside the widest sheet. */
const PAGE_LEFT = 320;
const stored = (kind: DockKind) => `sepia.dock.${kind}`;

type Dock = { width: number; full: boolean; toggle: () => void; grip: ReactNode };
const DockContext = createContext<Dock | null>(null);

/** A docked column's width, its grip and whether it fills the card. */
export function useDock(kind: DockKind): Dock {
  const [width, setWidth] = useState(() => Number(localStorage.getItem(stored(kind))) || WIDTH[kind]);
  const [full, setFull] = useState(false);
  const live = useRef(width);
  live.current = width;
  const widest = (card: Element | null) => Math.max(NARROWEST, (card?.getBoundingClientRect().width ?? window.innerWidth) - PAGE_LEFT);
  const set = (next: number, card: Element | null) => {
    const clamped = Math.round(Math.min(widest(card), Math.max(NARROWEST, next)));
    setWidth(clamped);
    return clamped;
  };
  const keep = (value: number) => localStorage.setItem(stored(kind), String(value));
  const drag = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const grip = event.currentTarget;
    const card = grip.closest(".main");
    const right = (card ?? document.body).getBoundingClientRect().right;
    grip.setPointerCapture(event.pointerId);
    document.body.classList.add("dock-dragging");
    const move = (e: globalThis.PointerEvent) => set(right - e.clientX, card);
    const up = () => {
      grip.removeEventListener("pointermove", move);
      grip.removeEventListener("pointerup", up);
      grip.removeEventListener("pointercancel", up);
      document.body.classList.remove("dock-dragging");
      keep(live.current);
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("pointerup", up);
    grip.addEventListener("pointercancel", up);
  };
  const key = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? 80 : 20;
    const by = event.key === "ArrowLeft" ? step : event.key === "ArrowRight" ? -step : 0;
    if (!by) return;
    event.preventDefault();
    keep(set(live.current + by, event.currentTarget.closest(".main")));
  };
  const reset = () => {
    setWidth(WIDTH[kind]);
    localStorage.removeItem(stored(kind));
  };
  const handle = full ? null : (
    <div
      className="dock-grip"
      role="separator"
      aria-orientation="vertical"
      aria-label={t("Drag to resize")}
      aria-valuenow={width}
      tabIndex={0}
      title={t("Drag to resize")}
      onPointerDown={drag}
      onKeyDown={key}
      onDoubleClick={reset}
    />
  );
  return { width, full, toggle: () => setFull((on) => !on), grip: <><Beside />{handle}</> };
}

/** The button in a docked column's head that fills the card with it, or puts it back. */
export function DockFull({ dock }: { dock?: Dock | null }) {
  const own = useContext(DockContext);
  const phone = usePhone();
  const d = dock ?? own;
  // On a phone a sheet has the whole width already.
  if (!d || phone) return null;
  return (
    <Button
      variant="ghost"
      icon={d.full ? <IconArrowsDiagonalMinimize2 size={16} aria-hidden="true" /> : <IconArrowsDiagonal size={16} aria-hidden="true" />}
      label={d.full ? t("Back to the side") : t("Full screen")}
      aria-pressed={d.full}
      data-dock-full={d.full ? "" : undefined}
      onClick={d.toggle}
    />
  );
}

/** A page's sheet, docked in the card as a column of its own, as the copilot is. */
export function DockedSheet({ className, style, children, ref, wide, ...rest }: HTMLAttributes<HTMLElement> & { ref?: Ref<HTMLElement>; wide?: boolean }) {
  const dock = useDock(wide ? "read" : "sheet");
  const [card, setCard] = useState<Element | null>(() => document.querySelector(".app .main"));
  // The card found while drawing may be the last frame's, on its way out, as when a new language draws every screen again.
  useLayoutEffect(() => {
    if (!card?.isConnected) setCard(document.querySelector(".app .main"));
  }, [card]);
  const aside = (
    <DockContext.Provider value={dock}>
      <aside ref={ref} className={`${className ?? ""} docked${dock.full ? " full" : ""}`} style={{ ...style, ...(dock.full ? {} : { width: dock.width }) }} {...rest}>
        {dock.grip}
        {children}
      </aside>
    </DockContext.Provider>
  );
  // Outside the frame, as on a page of its own, it stays where it's drawn.
  return card ? createPortal(aside, card) : aside;
}
