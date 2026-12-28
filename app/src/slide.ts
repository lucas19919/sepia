// On a phone a page doesn't appear, it slides in: from the side its tab lies on, or from the right when it's further into
// a space, while the last one leaves the other way. The frame stands still. The browser moves the two pictures
// (`::view-transition` in ui/ui.css), and where it can't, or the person asked for less movement, the page is just there.
// So is one chosen from behind the card or from the sheet at the bottom: the card or the sheet moves then, and one thing
// moves at a time.

import { flushSync } from "react-dom";
import { holdFor, isPhone } from "./phone";
import { onMove } from "./router";

const space = (address: string) => address.split(/[/?]/)[1] ?? "";

/** How far into its space an address is: a record beside a list, `?open=`, or a setting's sheet is one further in. */
function depth(address: string): number {
  const url = new URL(address, "http://sepia");
  return url.pathname.split("/").filter(Boolean).length + (url.searchParams.has("open") || url.searchParams.has("sheet") ? 1 : 0);
}

/** Which way the page moves on: 1 comes from the right, -1 from the left, and 0 stays where it is. `tabs` are the spaces
 * along the bottom, in order. What has no tab lies past the last one, under More. */
export function wayBetween(from: string, to: string, tabs: string[]): 1 | 0 | -1 {
  if (space(from) === space(to)) return Math.sign(depth(to) - depth(from)) as 1 | 0 | -1;
  const place = (address: string) => (tabs.includes(space(address)) ? tabs.indexOf(space(address)) : tabs.length);
  return place(to) >= place(from) ? 1 : -1;
}

const calm = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

const chosenFrom = ".phone-drawer[data-open], .ui-bottom[data-state='open']";

let last = 0;

/** Slides every move from here on, for as long as the window is a phone's. */
export function slideMoves() {
  onMove((from, to, draw) => {
    const tabs = Array.from(document.querySelectorAll<HTMLAnchorElement>(".phone-tabs a"), (a) => space(a.pathname));
    const way = wayBetween(from, to, tabs);
    if (!way || !isPhone() || calm() || !document.startViewTransition || document.querySelector(chosenFrom)) return draw();
    const root = document.documentElement;
    const mine = ++last;
    root.dataset.way = String(way);
    const over = () => {
      if (mine === last) delete root.dataset.way;
    };
    holdFor(document.startViewTransition(() => flushSync(draw)).finished.then(over, over));
  });
}
