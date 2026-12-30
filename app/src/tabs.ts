// The tabs across the frame's top, each with its own back and forward, kept on this browser for each person.

import { useEffect, useSyncExternalStore } from "react";
import { movedInPlace, navigate, onAddress, onNewTab } from "./router";
import { movedTo } from "./spaces";
import { watchers } from "./store";

export type Tab = {
  id: string;
  url: string;
  back: string[];
  forward: string[];
  /** What the page calls itself, when it says, for the path it was said on. */
  title?: { path: string; text: string };
};

type State = { tabs: Tab[]; active: string };

/** How far back a tab remembers. */
const DEPTH = 50;
const KEPT = (person: string) => `sepia.tabs:${person}`;

let state: State = { tabs: [], active: "" };
let person: string | undefined;
let next = 0;
const { tell, subscribe } = watchers();

/** Setup is a frame of its own over the tabs, not a page in one, so there the open tab is on Home. */
const paged = (url: string) => (pathOf(url) === "/setup" ? "/" : url);
const here = () => paged(window.location.pathname + window.location.search);
const pathOf = (url: string) => url.split("?")[0] ?? url;
/** A kept address as it reads now: one from a space that has since moved, such as a case or a board, where it went. */
const current = (url: string) => {
  if (pathOf(url) === "/setup") return "/";
  const at = url.indexOf("?");
  return movedTo(at < 0 ? url : url.slice(0, at), at < 0 ? "" : url.slice(at)) ?? url;
};
const fresh = (url: string): Tab => ({ id: `tab${Date.now().toString(36)}${(next++).toString(36)}`, url, back: [], forward: [] });

function emit() {
  state = { ...state, tabs: [...state.tabs] };
  if (person) {
    try {
      const kept = { active: state.active, tabs: state.tabs.map(({ id, url, back, forward }) => ({ id, url, back, forward })) };
      window.localStorage.setItem(KEPT(person), JSON.stringify(kept));
    } catch {
      // A browser that keeps nothing keeps the tabs until it reloads.
    }
  }
  tell();
}

function read(who: string): State | undefined {
  try {
    const kept = JSON.parse(window.localStorage.getItem(KEPT(who)) ?? "null") as State | null;
    const urls = (list: unknown) => (Array.isArray(list) ? list.filter((u): u is string => typeof u === "string" && u.startsWith("/")).map(current).slice(-DEPTH) : []);
    const tabs = (kept?.tabs ?? [])
      .filter((t) => t && typeof t.id === "string" && typeof t.url === "string" && t.url.startsWith("/"))
      .map((t) => ({ id: t.id, url: current(t.url), back: urls(t.back), forward: urls(t.forward) }));
    if (!tabs.length) return undefined;
    return { tabs, active: tabs.some((t) => t.id === kept?.active) ? kept!.active : tabs[0]!.id };
  } catch {
    return undefined;
  }
}

const open = () => state.tabs.find((t) => t.id === state.active);

/** Starts the tabs for whoever is signed in: theirs as they left them on this browser, with the window's address in
 * the open tab, or in a tab of its own when it came from a link no tab holds. */
export function startTabs(who: string) {
  if (person === who && state.tabs.length) return;
  person = who;
  const url = here();
  const kept = read(who);
  if (!kept) {
    const tab = fresh(url);
    state = { tabs: [tab], active: tab.id };
  } else {
    state = kept;
    const holding = kept.tabs.find((t) => t.url === url);
    if (holding) state.active = holding.id;
    else {
      const tab = fresh(url);
      const at = kept.tabs.findIndex((t) => t.id === kept.active);
      state.tabs.splice(at + 1, 0, tab);
      state.active = tab.id;
    }
  }
  emit();
}

/** Forgets the tabs in memory, as signing out does. What's kept on the browser stays for that person's next sign-in. */
export function stopTabs() {
  person = undefined;
  state = { tabs: [], active: "" };
  tell();
}

// The window's address changed: the open tab moved there. Back to the address before is back in its history, on to
// the one after is forward, and anywhere else is a new step, which clears forward, as a browser's tab does. Closing a
// sheet goes back in the window's history, which lands on the address before, so it's back here too. An address that took
// the old one's place, as a page's own tabs do, is no step, so back leaves the page.
onAddress(() => {
  const tab = open();
  const url = here();
  if (!tab || tab.url === url) return;
  if (tab.back.at(-1) === url && !movedInPlace()) {
    tab.back.pop();
    tab.forward.push(tab.url);
  } else if (tab.forward.at(-1) === url && !movedInPlace()) {
    tab.forward.pop();
    tab.back.push(tab.url);
  } else if (!movedInPlace()) {
    tab.back.push(tab.url);
    tab.back = tab.back.slice(-DEPTH);
    tab.forward = [];
  }
  if (tab.title && tab.title.path !== pathOf(url)) tab.title = undefined;
  tab.url = url;
  emit();
});

/** Opens a tab on an address: after the open one, and in front unless asked to open behind it. */
export function openTab(url: string, behind = false) {
  const tab = fresh(url);
  const at = state.tabs.findIndex((t) => t.id === state.active);
  state.tabs.splice(at + 1, 0, tab);
  if (behind) emit();
  else showTab(tab.id);
}

// A link opened with Ctrl, or a middle click, opens in a tab behind this one, as a browser's link does.
onNewTab((href) => openTab(href, true));

/** Opens a tab that's already there, on the address it holds. */
export function showTab(id: string) {
  const tab = state.tabs.find((t) => t.id === id);
  if (!tab) return;
  state.active = id;
  emit();
  navigate(tab.url);
}

/** Closes a tab. Closing the open one opens the one after it, or before it at the end; closing the last opens Home. */
export function closeTab(id: string) {
  const at = state.tabs.findIndex((t) => t.id === id);
  if (at < 0) return;
  state.tabs.splice(at, 1);
  if (!state.tabs.length) {
    openTab("/");
    return;
  }
  if (state.active === id) showTab((state.tabs[at] ?? state.tabs[at - 1])!.id);
  else emit();
}

/** Moves a tab to another place in the strip. */
export function moveTab(id: string, to: number) {
  const at = state.tabs.findIndex((t) => t.id === id);
  if (at < 0 || at === to) return;
  const [tab] = state.tabs.splice(at, 1);
  state.tabs.splice(Math.max(0, Math.min(to, state.tabs.length)), 0, tab!);
  emit();
}

/** Back and forward in the open tab's own history. */
export function tabBack() {
  const to = open()?.back.at(-1);
  if (to) navigate(to);
}

export function tabForward() {
  const to = open()?.forward.at(-1);
  if (to) navigate(to);
}

export function useTabs(): State {
  return useSyncExternalStore(subscribe, () => state);
}

/** Names the open tab after what the page shows, such as a record's title, for as long as the page is on this path. */
export function useTabTitle(text: string | undefined) {
  useEffect(() => {
    const tab = open();
    if (!tab || !text) return;
    const path = window.location.pathname;
    if (tab.title?.path === path && tab.title.text === text) return;
    tab.title = { path, text };
    emit();
  }, [text]);
}
