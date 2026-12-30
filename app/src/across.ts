// How wide a table is drawn: as wide as its box is with nothing open beside the page. What opens beside it slides over
// the table's right side, which then scrolls sideways, and no column moves or changes width.

import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";

const beside = () => document.querySelector<HTMLElement>(".app:not(.phone) > .main > .docked:not(.full, [data-leaving])");

/** The width, measured again when the box changes size. `again` is what may put another box there. */
export function useAcross(box: RefObject<HTMLElement | null>, again: string): number {
  const [across, setAcross] = useState(0);
  const alone = useRef({ window: 0, width: 0 });
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return undefined;
    const inside = () => el.clientWidth - (Number.parseFloat(getComputedStyle(el).paddingRight) || 0);
    const width = () => {
      const docked = beside();
      if (!docked && !document.documentElement.dataset.beside) alone.current = { window: window.innerWidth, width: inside() };
      else if (alone.current.window !== window.innerWidth) return inside() + (docked?.offsetWidth ?? 0);
      return alone.current.width;
    };
    let last = width();
    setAcross(last);
    const sized = new ResizeObserver(() => {
      const next = width();
      if (next === last) return;
      last = next;
      // Drawn before this frame is painted, so the old widths are never seen in the new box.
      flushSync(() => setAcross(next));
    });
    sized.observe(el);
    return () => sized.disconnect();
  }, [box, again]);
  return across;
}
