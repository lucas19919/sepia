// How the screen moves. A change is drawn once, and the browser slides the pictures of before and after
// (`::view-transition` in ui/ui.css), so nothing is laid out again on the way. Where it can't, or the person asked for
// less movement, the change is just there.
// - On a phone a page slides in: from the side its tab lies on, or from the right when it's further into a space, while
//   the last one leaves the other way. The frame stands still.
// - On a wider window one page turns into the next in its place, and what opens beside it slides in from the right as
//   the page makes room, and out again as it takes the room back. On a phone that comes up from the bottom.
// What's chosen from behind the card or from the sheet at the bottom only appears: the card or the sheet moves then, and
// one thing moves at a time.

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

/** Whether another page is shown, rather than the same one filtered, or with something open beside it. */
export function turnsPage(from: string, to: string): boolean {
  const [a, b] = [from, to].map((address) => new URL(address, "http://sepia"));
  return a.pathname !== b.pathname || ["view", "tab"].some((name) => a.searchParams.get(name) !== b.searchParams.get(name));
}

/** What an address opens beside its page: a record, a setting or something to connect. */
const besides = (address: string) => ["open", "sheet", "setup"].map((name) => new URL(address, "http://sepia").searchParams.get(name) ?? "").join("\n");

const still = () => !document.startViewTransition || window.matchMedia("(prefers-reduced-motion: reduce)").matches;

const chosenFrom = ".phone-drawer[data-open], .ui-bottom[data-state='open']";

/** How long the page before waits for what the next one reads, so what's nearly there never shows its empty layout. */
const WAIT_MS = 140;

let last = 0;
let drawing = false;

/** Draws a change as one move. `mark` says on the root which it is, for the styles, and `then` is waited for before it
 * starts. */
function move(mark: "way" | "glide", value: string, draw: () => void, then?: () => Promise<void>): Promise<void> {
  const root = document.documentElement;
  const mine = ++last;
  delete root.dataset.way;
  delete root.dataset.glide;
  root.dataset[mark] = value;
  const over = () => {
    if (mine === last) delete root.dataset[mark];
  };
  const moved = document.startViewTransition(async () => {
    drawing = true;
    try {
      flushSync(draw);
    } finally {
      drawing = false;
    }
    await then?.();
  });
  // One that another move cuts short never gets ready, which isn't a fault.
  moved.ready.catch(() => undefined);
  return moved.finished.then(over, over);
}

/** Waits until the page has what it reads, though never longer than `WAIT_MS`. */
function arrived(): Promise<void> {
  const main = document.querySelector(".main");
  const waiting = () => main?.querySelector("[data-loading]");
  if (!main || !waiting()) return Promise.resolve();
  return new Promise((done) => {
    const finish = () => {
      window.clearTimeout(timer);
      watch.disconnect();
      done();
    };
    const timer = window.setTimeout(finish, WAIT_MS);
    const watch = new MutationObserver(() => waiting() || finish());
    watch.observe(main, { childList: true, subtree: true });
  });
}

/** A change to the frame itself, such as the rail opening: the page slides to where it's then. */
export function glide(draw: () => void) {
  if (still() || drawing || isPhone()) draw();
  else void move("glide", "side", draw);
}

/** Moves every change of address from here on. */
export function slideMoves() {
  onMove((from, to, draw) => {
    if (still()) return draw();
    if (!isPhone()) {
      if (turnsPage(from, to)) void move("glide", "page", draw, arrived);
      else if (besides(from) !== besides(to)) void move("glide", "side", draw);
      else draw();
      return;
    }
    const tabs = Array.from(document.querySelectorAll<HTMLAnchorElement>(".phone-tabs a"), (a) => space(a.pathname));
    const way = wayBetween(from, to, tabs);
    if (!way || document.querySelector(chosenFrom)) return draw();
    holdFor(move("way", String(way), draw));
  });
}

// What opens beside the page: a panel says it's there once it's drawn, and it's kept out of the page's way until the
// browser has its picture of before. One that's closed leaves a picture of itself, for the browser to slide out. Those of
// one moment move together, and one that takes another's place is just there.

let waiting: { comes: boolean; draw: () => void }[] = [];

function together(comes: boolean, draw: () => void) {
  waiting.push({ comes, draw });
  if (waiting.length > 1) return;
  queueMicrotask(() => {
    const all = waiting;
    waiting = [];
    const run = () => all.forEach((one) => one.draw());
    if (new Set(all.map((one) => one.comes)).size > 1) run();
    else void move("glide", "side", run);
  });
}

let named = 0;

/** Slides `panel` in. `opens` is what makes room for it, and gives how to take the room back. What this returns slides
 * it out, as it's taken away. */
export function slideIn(panel: HTMLElement, opens: () => () => void): () => void {
  let closes: (() => void) | undefined;
  let gone = false;
  const show = () => {
    // Named only now, so the picture of before has nothing of it, and it slides in whole.
    panel.style.setProperty("view-transition-name", `beside-${++named}`);
    delete panel.dataset.arriving;
    if (!gone) closes = opens();
  };
  if (still() || drawing) show();
  else {
    panel.dataset.arriving = "";
    together(true, show);
  }
  return () => {
    gone = true;
    if (!closes) return;
    if (still() || drawing || !panel.isConnected) return closes();
    const picture = panel.cloneNode(true) as HTMLElement;
    picture.inert = true;
    picture.dataset.leaving = "";
    panel.after(picture);
    const close = closes;
    together(false, () => {
      picture.remove();
      close();
    });
  };
}
