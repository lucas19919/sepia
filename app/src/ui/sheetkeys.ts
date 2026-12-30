// A sheet's keyboard: focus goes in as it opens, and Escape closes it, unless something over it is open, which Escape
// closes first.

import { useLayoutEffect, useRef } from "react";

const OVER = "[role=menu], [role=listbox], .ui-dialog, .ui-popover, .panel";

/** Gives the sheet's `ref`. `first` picks what takes focus. The key is listened for before the sheet is drawn, so one
 * pressed as it appears isn't missed. */
export function useSheetKeys(onClose: () => void, first = "input:not([readonly], [type=checkbox]), button.primary") {
  const panel = useRef<HTMLElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useLayoutEffect(() => {
    panel.current?.querySelector<HTMLElement>(first)?.focus({ preventScroll: true });
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || document.querySelector(OVER)) return;
      // With two open, the last one closes.
      const docked = document.querySelectorAll(".main > .sheet");
      if (docked.length && docked[docked.length - 1] !== panel.current) return;
      event.preventDefault();
      close.current();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
    // Focus goes in once, whatever the sheet draws after.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return panel;
}
