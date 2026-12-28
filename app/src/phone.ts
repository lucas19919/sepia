// Whether the window is a phone's, where Sepia has a frame of its own: a bar on top, the spaces along the bottom, and the
// page as a card between them. A space's column is on the frame behind the card, so it says here what it's called, which
// makes the top bar's title the button that slides the card down off it.

import { useEffect, useSyncExternalStore } from "react";
import { watchers } from "./store";

const narrow = typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(max-width: 760px)") : undefined;

/** Whether the window is as narrow as a phone's. The styles ask the same width. */
export function usePhone(): boolean {
  return useSyncExternalStore(
    (listener) => {
      narrow?.addEventListener("change", listener);
      return () => narrow?.removeEventListener("change", listener);
    },
    isPhone,
  );
}

export const isPhone = () => narrow?.matches ?? false;

let sliding: Promise<void> | undefined;

/** Says a page is sliding until `done` (slide.ts). */
export function holdFor(done: Promise<void>) {
  const mine = done.then(() => {
    if (sliding === mine) sliding = undefined;
  });
  sliding = mine;
}

/** Does something once no page is sliding, at once if none is: what arrives halfway would redraw the page as it moves. */
export function afterSlide(work: () => void) {
  if (sliding) void sliding.then(work);
  else work();
}

type PhoneFrame = {
  /** The space whose sections the title opens, when the space has a column. */
  column?: string;
  /** What's open: search, the space's sections or the account behind the card, or More from the bottom. */
  open?: "search" | "sections" | "account" | "more";
};

let frame: PhoneFrame = {};
const { tell, subscribe } = watchers();

function set(next: PhoneFrame) {
  frame = { ...frame, ...next };
  tell();
}

export function usePhoneFrame(): PhoneFrame {
  return useSyncExternalStore(subscribe, () => frame);
}

export const togglePhoneSheet = (open: PhoneFrame["open"]) => set({ open: frame.open === open ? undefined : open });
export const closePhoneSheet = () => frame.open && set({ open: undefined });

/** Says the page is in a space with a column, for as long as it is. */
export function usePhoneColumn(title: string) {
  useEffect(() => {
    set({ column: title });
    return () => set({ column: undefined, open: undefined });
  }, [title]);
}
