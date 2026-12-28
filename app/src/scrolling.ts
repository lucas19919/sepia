// Sepia draws no scrollbars, so whatever scrolls says so another way: its content fades out at each edge it has more
// beyond, and only there. This keeps `data-more` on every box that scrolls, listing the edges with more past them (up,
// down, left, right), and system.css fades those edges. It watches the boxes the system knows scroll, and any other
// box as soon as it's scrolled.

/** The boxes that scroll: the page's card, the sheet and the copilot, dialogs, menus, search's results and lists of
 * records wider than their room. */
const SCROLLERS = [
  ".scroll",
  ".scroll-x",
  ".connect-chips",
  ".dossier-moves",
  ".sheet-moves > .btn-row",
  ".table-wrap",
  ".subnav-rail",
  ".main > .sheet",
  ".panel-body",
  ".ui-dialog-body",
  ".search-results",
  ".ui-menu",
  ".ui-listbox",
  ".ui-combobox-list",
  "[data-scrolls]",
].join(", ");

/** A few pixels past an edge aren't more to see, and a box scrolled to its end by a fraction is at its end. */
const HARDLY = 4;

/** What's past each edge, in the order the attribute lists it. */
function more(el: Element): string {
  const box = el as HTMLElement;
  const edges: string[] = [];
  if (box.scrollTop > HARDLY) edges.push("up");
  if (box.scrollTop + box.clientHeight < box.scrollHeight - HARDLY) edges.push("down");
  if (box.scrollLeft > HARDLY) edges.push("left");
  if (box.scrollLeft + box.clientWidth < box.scrollWidth - HARDLY) edges.push("right");
  return edges.join(" ");
}

function mark(el: Element) {
  const now = more(el);
  if (now) {
    if (el.getAttribute("data-more") !== now) el.setAttribute("data-more", now);
  } else if (el.hasAttribute("data-more")) {
    el.removeAttribute("data-more");
  }
}

let started = false;

/** Starts keeping every scrolling box's edges marked, for as long as the page is open. */
export function watchScrolling() {
  if (started || typeof window === "undefined") return;
  started = true;
  // A box's size changes when its content or the window does, so each one known is watched for both.
  // A box's first child is watched for its size too, and its change marks the box it's in: the child doesn't scroll.
  const sized = new ResizeObserver((entries) => entries.forEach((entry) => mark(entry.target.matches(SCROLLERS) ? entry.target : entry.target.parentElement ?? entry.target)));
  const known = new WeakSet<Element>();
  const look = () => {
    for (const el of Array.from(document.querySelectorAll(SCROLLERS))) {
      if (!known.has(el)) {
        known.add(el);
        sized.observe(el);
        // What's inside grows without the box growing, so the first child is watched as well.
        if (el.firstElementChild) sized.observe(el.firstElementChild);
      }
      mark(el);
    }
  };
  // Screens, sheets and menus come and go, so what's on the page is looked at again once a frame at most.
  let waiting = false;
  const soon = () => {
    if (waiting) return;
    waiting = true;
    requestAnimationFrame(() => {
      waiting = false;
      look();
    });
  };
  new MutationObserver(soon).observe(document.body, { childList: true, subtree: true });
  // A scroll anywhere marks the box that scrolled, whether or not it's one of the known kinds.
  document.addEventListener("scroll", (event) => {
    const target = event.target;
    if (target instanceof Element) mark(target);
  }, { capture: true, passive: true });
  window.addEventListener("resize", soon);
  look();
}
