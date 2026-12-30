// Screens are addresses, so a record can be linked to and the back button works.

import { useSyncExternalStore, type AnchorHTMLAttributes, type FocusEvent, type MouseEvent, type PointerEvent } from "react";
import { leaving } from "./places";
import { watchers } from "./store";

const { tell, subscribe } = watchers();

const address = () => window.location.pathname + window.location.search;

let shown = address();
/** The address the screen is drawn at. It follows the browser's own only once a move is drawn, so a page that's being
 * left is never drawn at the address of the next one. */
let drawn = { path: window.location.pathname, search: window.location.search };

function draw() {
  drawn = { path: window.location.pathname, search: window.location.search };
  tell();
}

let carry: ((from: string, to: string, draw: () => void) => void) | undefined;

/** Who carries the screen from one address to the next, as a phone's frame does by sliding it (`slide.ts`). */
export function onMove(by: typeof carry) {
  carry = by;
}

/** Whether the address being told of took the old one's place, rather than being a step on from it. */
let inPlace = false;
export const movedInPlace = () => inPlace;

function moved(back = false, same = false) {
  const from = shown;
  shown = address();
  if (from !== shown) leaving(from, shown, back);
  const told = () => {
    inPlace = same;
    draw();
    inPlace = false;
  };
  if (carry && from !== shown) carry(from, shown, told);
  else told();
}

export function navigate(path: string) {
  if (path !== address()) window.history.pushState(null, "", path);
  moved();
}

/** Changes screen without leaving the old address in the history, for an address that's moved. */
export function replace(path: string) {
  window.history.replaceState(null, "", path);
  moved(false, true);
}

window.addEventListener("popstate", () => moved(true));

/** Hears every change of address: a move, a sheet opening or closing, back and forward. */
export const onAddress = subscribe;

let newTab: ((href: string) => void) | undefined;

/** Who opens a link in a tab of its own, when it's opened with Ctrl or a middle click: the frame's tabs. */
export function onNewTab(open: (href: string) => void) {
  newTab = open;
}

export function usePath(): string {
  return useSyncExternalStore(subscribe, () => drawn.path);
}

/** The address's query, such as a list's filter, which changes without the screen changing. */
export function useSearch(): URLSearchParams {
  return new URLSearchParams(useSyncExternalStore(subscribe, () => drawn.search));
}

// The side sheet is part of the address, as `?open=Type/id` on whatever screen it opens over, so back and forward open
// and close it, and a link to it opens it. The screen under it keeps its own address, so it isn't opened again.

const SHEET = "open";

/** What the history keeps for an address with the sheet open: the address it opened over, and how many sheets deep. */
type SheetState = { sheet: true; over: string; depth: number };

/** The address as it is, without the sheet. */
function withoutSheet(): string {
  const search = new URLSearchParams(window.location.search);
  search.delete(SHEET);
  const rest = search.toString();
  return `${window.location.pathname}${rest ? `?${rest}` : ""}`;
}

function sheetState(): SheetState | undefined {
  const state = window.history.state as Partial<SheetState> | null;
  return state?.sheet === true && typeof state.over === "string" && typeof state.depth === "number" ? (state as SheetState) : undefined;
}

/** The record open in the side sheet, as `Type/id`, if there is one. */
export function useSheet(): string | undefined {
  return useSearch().get(SHEET) || undefined;
}

/** Opens a record in the side sheet, over the screen as it is. Another record opened from the sheet goes one deeper. */
export function openSheet(object: string) {
  if (new URLSearchParams(window.location.search).get(SHEET) === object) return;
  const over = withoutSheet();
  const before = sheetState();
  // The address keeps a record's slash and colon as they are, so it reads like the record's own.
  const named = encodeURIComponent(object).replace(/%2F/gi, "/").replace(/%3A/gi, ":");
  const to = `${over}${over.includes("?") ? "&" : "?"}${SHEET}=${named}`;
  const fromLink = new URLSearchParams(window.location.search).has(SHEET) && !(before && before.over === over);
  if (fromLink) {
    // A sheet that came with the address, from a link, has nothing under it to go back to, so the next one takes its
    // place, and closing leaves the screen it was over.
    window.history.replaceState(null, "", to);
  } else {
    window.history.pushState({ sheet: true, over, depth: before && before.over === over ? before.depth + 1 : 1 } satisfies SheetState, "", to);
  }
  moved(false, fromLink);
}

/** Puts another record in the side sheet in place of the one there, as stepping through a queue does, so back and
 * Close still go to where the sheet was first opened. */
export function swapSheet(object: string) {
  if (new URLSearchParams(window.location.search).get(SHEET) === object) return;
  const over = withoutSheet();
  const named = encodeURIComponent(object).replace(/%2F/gi, "/").replace(/%3A/gi, ":");
  window.history.replaceState(window.history.state, "", `${over}${over.includes("?") ? "&" : "?"}${SHEET}=${named}`);
  moved(false, true);
}

/** Closes the side sheet, back to exactly where it was opened from. Opened here, that's going back past every sheet
 * opened since, so forward opens it again. Opened from a link, the address loses the sheet instead. */
export function closeSheet() {
  const state = sheetState();
  const over = withoutSheet();
  if (state && state.over === over) window.history.go(-state.depth);
  else replace(over);
}

// What a page needs set up, such as a system to connect, opens beside it and is in its address too, as
// `?beside=connect/imap`, so the page stays where it is and back closes it.

const BESIDE = "beside";

/** The address as it is, without what's set up beside it. */
function withoutBeside(): string {
  const search = new URLSearchParams(window.location.search);
  if (search.has(BESIDE)) for (const name of [BESIDE, "source", "new", "signed_in", "sign_in_problem"]) search.delete(name);
  const rest = search.toString();
  return `${window.location.pathname}${rest ? `?${rest}` : ""}`;
}

/** This page's address with `what` beside it, and `more` that goes with it. */
export function besideHref(what: string, more = ""): string {
  const over = withoutBeside();
  return `${over}${over.includes("?") ? "&" : "?"}${BESIDE}=${what}${more ? `&${more}` : ""}`;
}

/** What's being set up beside the page, if something is. */
export function useBeside(): string | undefined {
  return useSearch().get(BESIDE) || undefined;
}

const besideDepth = () => (window.history.state as { beside?: number } | null)?.beside ?? 0;

export function openBeside(what: string, more?: string) {
  window.history.pushState({ beside: besideDepth() + 1 }, "", besideHref(what, more));
  moved();
}

/** Closes it, back to the page as it was before the first one opened. */
export function closeBeside() {
  const depth = besideDepth();
  if (depth) window.history.go(-depth);
  else replace(withoutBeside());
}

let hover: ((href: string) => void) | undefined;

/** Who starts a link's screen ahead when the link is pointed at or reached with Tab (see `ahead.ts`). */
export function onLinkHover(start: (href: string) => void): () => void {
  hover = start;
  return () => {
    if (hover === start) hover = undefined;
  };
}

/** How long a pointer rests on a link before its screen is started, so passing over links on the way starts nothing. */
const HOVER_MS = 80;

let resting: { href: string; timer: number } | undefined;

function pointedAt(href: string) {
  if (resting?.href === href) return;
  if (resting) window.clearTimeout(resting.timer);
  resting = {
    href,
    timer: window.setTimeout(() => {
      resting = undefined;
      hover?.(href);
    }, HOVER_MS),
  };
}

/** A press starts the screen at once: the click that follows comes a moment later. */
function pressed(href: string) {
  if (resting) window.clearTimeout(resting.timer);
  resting = undefined;
  hover?.(href);
}

function pointedAway(href: string) {
  if (resting?.href !== href) return;
  window.clearTimeout(resting.timer);
  resting = undefined;
}

type Pointing<E> = {
  onPointerEnter?: (event: PointerEvent<E>) => void;
  onPointerLeave?: (event: PointerEvent<E>) => void;
  onPointerDown?: (event: PointerEvent<E>) => void;
  onFocus?: (event: FocusEvent<E>) => void;
  onBlur?: (event: FocusEvent<E>) => void;
};

/** What makes anything that opens `href`, a link or a button, start that screen's reads ahead: resting on it, reaching
 * it with Tab, or pressing it. Handlers it's given still run first. */
export function aheadOn<E>(href: string, own: Pointing<E> = {}): Required<Pointing<E>> {
  return {
    onPointerEnter: (event) => {
      own.onPointerEnter?.(event);
      pointedAt(href);
    },
    onPointerLeave: (event) => {
      own.onPointerLeave?.(event);
      pointedAway(href);
    },
    onPointerDown: (event) => {
      own.onPointerDown?.(event);
      if (event.button === 0) pressed(href);
    },
    onFocus: (event) => {
      own.onFocus?.(event);
      pointedAt(href);
    },
    onBlur: (event) => {
      own.onBlur?.(event);
      pointedAway(href);
    },
  };
}

/** A link that changes screen without reloading. With Ctrl, or a middle click, it opens in a tab of the frame's own,
 * behind this one; with Shift, in a window of the browser's. Pointed at or reached with Tab, it starts its screen's
 * reads ahead. */
export function Link({ href, onClick, onAuxClick, onPointerEnter, onPointerLeave, onPointerDown, onFocus, onBlur, ...rest }: AnchorHTMLAttributes<HTMLAnchorElement> & { href: string }) {
  const go = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(event);
    if (event.defaultPrevented || event.button !== 0 || event.shiftKey || event.altKey) return;
    if ((event.metaKey || event.ctrlKey) && !newTab) return;
    event.preventDefault();
    if (event.metaKey || event.ctrlKey) newTab!(href);
    else navigate(href);
  };
  const middle = (event: MouseEvent<HTMLAnchorElement>) => {
    onAuxClick?.(event);
    if (event.defaultPrevented || event.button !== 1 || !newTab) return;
    event.preventDefault();
    newTab(href);
  };
  const ahead = aheadOn(href, { onPointerEnter, onPointerLeave, onPointerDown, onFocus, onBlur });
  return <a href={href} onClick={go} onAuxClick={middle} {...ahead} {...rest} />;
}
