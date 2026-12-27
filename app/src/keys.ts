// Keys for the page as a whole, such as A to approve.

import { useEffect, useRef } from "react";

/** Whether a key press is meant for the page, not for something being typed or a dialog open over it. */
function forThePage(event: KeyboardEvent): boolean {
  if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return false;
  const target = event.target as HTMLElement | null;
  if (target && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))) return false;
  return !document.querySelector("[role=dialog], [role=menu], [role=listbox]");
}

/** Gives `press` each key meant for the page, in lower case. It says whether it took it. */
export function usePageKeys(press: (key: string) => boolean) {
  const latest = useRef(press);
  latest.current = press;
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (forThePage(event) && latest.current(event.key.toLowerCase())) event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
