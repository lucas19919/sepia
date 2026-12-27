// Whether the window is a phone's, where Sepia has a frame of its own: a bar on top, the spaces along the bottom, and
// sheets that come up from the bottom edge. A space's column opens as one of them, so it says here what it's called,
// which makes the top bar's title the button that opens it.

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
    () => narrow?.matches ?? false,
  );
}

type PhoneFrame = {
  /** The space whose sections the title opens, when the space has a column. */
  column?: string;
  open?: "sections" | "more";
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

export const openPhoneSheet = (open: PhoneFrame["open"]) => set({ open });
export const closePhoneSheet = () => frame.open && set({ open: undefined });

/** Says the page is in a space with a column, for as long as it is. */
export function usePhoneColumn(title: string) {
  useEffect(() => {
    set({ column: title });
    return () => set({ column: undefined, open: undefined });
  }, [title]);
}
