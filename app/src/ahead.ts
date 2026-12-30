// A link pointed at, or reached with Tab, starts the reads of the screen it opens, so moving feels instant. They're the
// requests that screen makes, at the person's clearance, and all are forgotten when who's signed in changes.

import { settings, setups, type Me } from "./api";
import { prefetch, recall } from "./load";
import { SPACES } from "./spaces";
import { readState, stateQuery } from "./listquery";
import { sourcesRead } from "./components/DataNow";
import { assignedRead, decidedRead, groupRead, waitingRead, type Waiting } from "./decisions";
import { exploreCounts } from "./components/ExploreFrame";
import { dossierRead, exploreLately, exploreLists, firstRows, homeBoard, homeLately, homeMentions, homePinned, homeValue, listPage, modelChanges, modelGaps, modelMap } from "./reads";
import { screenAt } from "./screens";

/** What decides what the person may read, as one string: who they are, their kind, level, compartments and role. */
export function standingOf(me: Me): string {
  return JSON.stringify([me.id, me.kind, me.level, [...me.compartments].sort(), me.role?.id ?? null, Boolean(me.may_manage)]);
}

// Tabs of Sepia in this browser tell each other when someone signs in or out.
const SESSION = "sepia.session";
const channel = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel(SESSION);

/** Tells the other tabs that this one signed in or out. */
export function announceSession() {
  channel?.postMessage("changed");
}

/** Hears another tab sign in or out. */
export function onSessionChange(heard: () => void): () => void {
  if (!channel) return () => undefined;
  channel.addEventListener("message", heard);
  return () => channel.removeEventListener("message", heard);
}

/** How many of the lists that wait are read ahead. */
const LISTS_AHEAD = 3;

/** Reads what's likely opened next: the other spaces, then the first lists that wait for the person, one after another. A
 * list's rows wait until it's opened: what they add up can take a second, which would hold up what's asked for meanwhile. */
export async function readAhead(me: Me) {
  for (const { id, href } of SPACES) if (!me.spaces || me.spaces.includes(id)) fetchAhead(href, me);
  if (me.kind !== "person") return;
  await prefetch(waitingRead);
  const waiting = recall(waitingRead.key)?.data as Waiting | undefined;
  for (const { key } of waiting?.groups?.slice(0, LISTS_AHEAD) ?? []) {
    await prefetch(groupRead(key));
  }
}

/** Starts what the screen at `href` reads first, as `me`, and loads its code. Anything else is left alone. */
export function fetchAhead(href: string, me: Me) {
  let url: URL;
  try {
    url = new URL(href, window.location.origin);
  } catch {
    return;
  }
  if (url.origin !== window.location.origin) return;
  const parts = url.pathname.split("/").filter(Boolean).map(decodeURIComponent);
  const search = url.searchParams;
  screenAt(url.pathname)?.load().catch(() => undefined);
  // A link to the screen already open reads nothing ahead: the screen has what it shows.
  if (url.pathname === window.location.pathname && url.search === window.location.search) return;
  const person = me.kind === "person";
  const types = me.catalog.types;
  switch (parts[0]) {
    case undefined:
      if (person) prefetch(waitingRead, homeBoard, homeMentions, homePinned, homeValue, homeLately);
      return;
    case "decisions":
      prefetch(waitingRead, decidedRead, ...(!parts[1] && person ? [assignedRead] : []));
      if (parts[2] && parts[1] !== "signals") prefetch(groupRead(`${parts[1]}/${parts[2]}`));
      return;
    case "explore": {
      prefetch(exploreCounts);
      if (!parts[1]) {
        if (search.get("search")) return;
        if (person) prefetch(exploreLists, exploreLately);
        return;
      }
      if (parts[3]) return;
      if (parts[2]) {
        if (!search.has("report")) prefetch(() => dossierRead(`${parts[1]}/${parts[2]}`, search.get("as_of") ?? undefined));
        return;
      }
      // A list's first page, as its table reads it. A kept list's question comes from Sepia, so it's read when opened.
      const type = types.find((t) => t.name === parts[1]);
      const state = readState(search);
      if (!type || state.list !== undefined) return;
      prefetch(() => listPage(stateQuery(me, type, state), firstRows(me, type, state.columns)));
      return;
    }
    case "settings":
      if (me.may_manage) prefetch(settings.read, setups.read);
      return;
    case "build": {
      const ontology = parts[1] === "model" && !parts[2];
      if (ontology || !parts[1] || parts[1] === "data") prefetch(...(ontology ? [modelMap, modelChanges, modelGaps] : [sourcesRead]));
      return;
    }
    default:
      return;
  }
}
