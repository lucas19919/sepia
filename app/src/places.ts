// Where each page was scrolled. The box that scrolls stays while the pages in it change, so another page starts at its
// top, and going back finds the one before where it was left.

/** Whether another page is shown, rather than the same one filtered, or with something open beside it. */
export function turnsPage(from: string, to: string): boolean {
  const [a, b] = [from, to].map((address) => new URL(address, "http://sepia"));
  return a.pathname !== b.pathname || ["view", "tab"].some((name) => a.searchParams.get(name) !== b.searchParams.get(name));
}

const LEFT = new Map<string, number>();
/** How many pages' places are kept. The oldest goes first. */
const MOST = 50;
/** How long a page may take to be long enough again to go back down it. */
const WAIT_MS = 1500;

const box = () => document.querySelector<HTMLElement>("main.scroll");

let next: { address: string; back: boolean } | undefined;
let stop: (() => void) | undefined;

/** The address changes from `from` to `to`, by going `back` or forward in the history or by a link. Called before the
 * new page is drawn. */
export function leaving(from: string, to: string, back: boolean) {
  if (!turnsPage(from, to)) return;
  stop?.();
  LEFT.delete(from);
  LEFT.set(from, box()?.scrollTop ?? 0);
  if (LEFT.size > MOST) LEFT.delete(LEFT.keys().next().value!);
  next = { address: to, back };
}

/** Puts the page just drawn where it belongs, before it's painted. What's still being read makes a page shorter, so it
 * goes down as far as it can and the rest of the way as the page grows, unless the person scrolls first. */
export function arrive() {
  const page = box();
  if (!page || !next) return;
  const to = next.back ? (LEFT.get(next.address) ?? 0) : 0;
  next = undefined;
  page.scrollTop = to;
  if (!to || page.scrollTop >= to - 1 || !page.firstElementChild) return;
  const grown = new ResizeObserver(() => {
    page.scrollTop = to;
    if (page.scrollTop >= to - 1) stop?.();
  });
  const timer = window.setTimeout(() => stop?.(), WAIT_MS);
  const hands = ["wheel", "touchstart", "keydown", "pointerdown"] as const;
  stop = () => {
    grown.disconnect();
    window.clearTimeout(timer);
    for (const kind of hands) page.removeEventListener(kind, stop!);
    stop = undefined;
  };
  for (const kind of hands) page.addEventListener(kind, stop, { passive: true });
  grown.observe(page.firstElementChild);
}
