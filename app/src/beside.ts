// What's open beside the page: its own sheets and the copilot, or a dialog, which takes their place. A space's column
// folds to its icons while they leave it and its page too little room (ColumnFold).

import { watchers } from "./store";

const { tell, subscribe } = watchers();

/** What each takes of the window with the gap before it, and the least the column and its page need. */
const SHEET = 472;
const DIALOG = { narrow: SHEET, wide: 732 };
const ROOM = 860;

/** Up to this width a dialog lies over the page instead (ui.css). */
const OVER = 1100;

let sheets = 0;
const dialogs: (keyof typeof DIALOG)[] = [];

export function crowded(): boolean {
  const dialog = dialogs.length && window.innerWidth > OVER ? DIALOG[dialogs[dialogs.length - 1]] : 0;
  const taken = Math.max(sheets * SHEET, dialog);
  return taken > 0 && window.innerWidth - taken < ROOM;
}

/** Two of the page's own sheets are open, as an app's and what it needs connected, so the rail folds too. */
export const packed = (): boolean => sheets > 1;

/** Tells `changed` when something opens or closes beside the page, or the window's width changes. */
export function onCrowd(changed: () => void) {
  window.addEventListener("resize", changed);
  const stop = subscribe(changed);
  return () => {
    window.removeEventListener("resize", changed);
    stop();
  };
}

/** A sheet of the page's own opens. What it returns closes it. */
export function sheetOpens() {
  sheets += 1;
  tell();
  return () => {
    sheets -= 1;
    tell();
  };
}

/** A dialog opens, and the page makes room for the last one opened (ui.css). What it returns closes it. */
export function dialogOpens(size: keyof typeof DIALOG) {
  const mark = () => {
    const { dataset } = document.documentElement;
    if (dialogs.length) dataset.beside = dialogs[dialogs.length - 1];
    else delete dataset.beside;
    tell();
  };
  const { style } = document.documentElement;
  const docked = document.querySelector<HTMLElement>(".main > .docked:not(.full)");
  if (!dialogs.length && docked) style.setProperty("--docked", `${docked.offsetWidth}px`);
  dialogs.push(size);
  mark();
  return () => {
    dialogs.splice(dialogs.lastIndexOf(size), 1);
    if (!dialogs.length) style.removeProperty("--docked");
    mark();
  };
}
