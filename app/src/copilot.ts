// The copilot panel and search, which open over any screen. What's open is kept here rather than in the address, so
// moving between screens keeps a conversation going. What's on screen is worked out from the address, unless the
// screen says better (a decision open in Decisions, or a board's title), and goes to the engine apart from the
// question, which reads it again at what the copilot's model may receive.

import { useEffect, useState } from "react";
import type { Me, QueryArgs } from "./api";
import { readState, stateQuery, typeNamed } from "./listquery";

/** What the copilot can be asked about: a record, a set of records, a board or a decision. */
export type About =
  | { kind: "record"; object: string }
  /** Records picked or found, by their addresses' ids, or a list, by what `query` would be asked for it. */
  | { kind: "set"; type: string; ids?: string[]; query?: Omit<QueryArgs, "type"> }
  | { kind: "board"; board: string; object?: string; title?: string }
  | { kind: "decision"; work: number; title?: string }
  /** Build itself: Ask with Build's tools, for whoever's role gives them Build. */
  | { kind: "build" };

type Panel = {
  open: boolean;
  /** What it's asked about, when that's one thing, as Ask on a record gives it. `null` for nothing in particular, and
   * left out to follow what's on screen as the person moves. */
  about?: About | null;
  /** A question to put in the box, for the person to finish. */
  draft?: string;
  /** A question to ask as soon as the panel opens. */
  ask?: string;
  /** An earlier conversation to open. */
  session?: number;
  /** Starts a new conversation, as Ask on something does. */
  fresh?: boolean;
  /** Counts each time the panel is opened with something new, so it takes that in. */
  round: number;
};

let panel: Panel = { open: false, round: 0 };
let palette = false;
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((listener) => listener());

function useStore<T>(read: () => T): T {
  const [, redraw] = useState(0);
  useEffect(() => {
    const listener = () => redraw((n) => n + 1);
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }, []);
  return read();
}

export function usePanel(): Panel {
  return useStore(() => panel);
}

/** Opens the copilot over the screen, about what it's given, nothing in particular (`null`), or, left out, whatever
 * is on screen as the person moves. */
export function openCopilot(opening: { about?: About | null; draft?: string; ask?: string; session?: number; fresh?: boolean } = {}) {
  palette = false;
  panel = { open: true, ...opening, round: panel.round + 1 };
  tell();
}

export function closeCopilot() {
  panel = { ...panel, open: false };
  tell();
}

/** Ctrl+J and Ask in the top bar: opens the copilot on what's on screen, or closes it. */
export function toggleCopilot() {
  if (panel.open) closeCopilot();
  else openCopilot();
}

export function usePalette(): boolean {
  return useStore(() => palette);
}

export function openPalette() {
  palette = true;
  tell();
}

export function closePalette() {
  palette = false;
  tell();
}

// What a screen says it shows, which the address alone can't tell. Only the last screen to say counts.
let declared: About | undefined;

/** A screen says what it shows, for as long as it shows it. */
export function useOnScreen(about: About | undefined) {
  const key = JSON.stringify(about ?? null);
  useEffect(() => {
    declared = about;
    tell();
    return () => {
      if (JSON.stringify(declared ?? null) === key) declared = undefined;
      tell();
    };
    // The key holds all of `about`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
}

/** What's on screen now: a record open in the side sheet, then what the screen says, then what its address shows. */
export function onScreen(me: Me): About | undefined {
  const search = new URLSearchParams(window.location.search);
  const sheet = search.get("open");
  if (sheet) return { kind: "record", object: sheet };
  if (declared) return declared;
  const parts = window.location.pathname.split("/").filter(Boolean).map(decodeURIComponent);
  if (parts[0] === "explore" && parts[1]) {
    if (parts[2]) return { kind: "record", object: `${parts[1]}/${parts[2]}` };
    const type = typeNamed(me, parts[1]);
    if (!type) return undefined;
    const state = readState(search);
    if (state.ids?.length) return { kind: "set", type: type.name, ids: state.ids };
    // What `query` would be asked for the list. Its conditions are the person's own, which the engine keeps from a
    // model unless they're the model's names alone.
    const asked = stateQuery(me, type, state);
    const query = { filter: asked.filter, via: asked.via, flagged: asked.flagged, text: asked.text };
    return { kind: "set", type: type.name, query: Object.fromEntries(Object.entries(query).filter(([, v]) => v !== undefined)) };
  }
  return undefined;
}

/** The engine's own form of what's on screen: only what picks it out, never a title read for the screen. */
export function aboutArg(about: About): Record<string, unknown> {
  switch (about.kind) {
    case "record":
      return { kind: "record", object: about.object };
    case "set":
      return about.ids ? { kind: "set", type: about.type, ids: about.ids } : { kind: "set", type: about.type, query: about.query ?? {} };
    case "board":
      return { kind: "board", board: about.board, object: about.object };
    case "decision":
      return { kind: "decision", work: about.work };
    case "build":
      return { kind: "build" };
  }
}
