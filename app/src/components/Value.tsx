// One value from Sepia, shown the same way on every screen. A value someone can't see never looks like an empty one.

import { createContext, Fragment, useContext, useEffect, useState, type AnchorHTMLAttributes, type MouseEvent, type ReactNode } from "react";
import { IconLock } from "@tabler/icons-react";
import { tool } from "../api";
import { openSheet } from "../router";
import { formatAmount, formatDate, formatNumber, formatUtc, isDateLike, isRecordRef, label, recordPath, idOf } from "../format";
import { t } from "../i18n";
import { plainText } from "../values";

// Titles are asked for together, a moment after the first link needs one, and kept for the rest of the visit.
const titles = new Map<string, string | null>();
const waiting = new Map<string, Array<() => void>>();
let asking: number | undefined;
// Which sign-in the titles belong to. A reply asked for under one is dropped if it arrives under the next.
let generation = 0;

/** What one person could read isn't for the next, so signing in or out starts over, and replies already on their way
 * for the last person are dropped when they arrive. */
export function forgetTitles() {
  generation += 1;
  titles.clear();
  waiting.clear();
  if (asking !== undefined) window.clearTimeout(asking);
  asking = undefined;
}

function askForTitles() {
  asking = undefined;
  const objects = [...waiting.keys()];
  const done = new Map(waiting);
  waiting.clear();
  const askedIn = generation;
  tool("titles", { objects })
    .then((reply: { titles: Record<string, unknown> }) => {
      if (askedIn !== generation) return;
      for (const object of objects) {
        titles.set(object, plainText(reply.titles[object]) || null);
      }
    })
    .catch(() => askedIn === generation && objects.forEach((object) => titles.set(object, null)))
    .finally(() => askedIn === generation && done.forEach((callbacks) => callbacks.forEach((callback) => callback())));
}

/** A record's title as the reader may read it: `null` when they can't, and `undefined` until it's known. */
export function useTitle(object: string): string | null | undefined {
  const [, redraw] = useState(0);
  useEffect(() => {
    if (titles.has(object)) return;
    const callbacks = waiting.get(object) ?? [];
    callbacks.push(() => redraw((n) => n + 1));
    waiting.set(object, callbacks);
    if (asking === undefined) asking = window.setTimeout(askForTitles, 20);
  }, [object]);
  return titles.get(object);
}

/** A link to a record that opens it in the side sheet, over the screen as it is. Opened in a new tab, it's the record's
 * own page. */
export function SheetLink({ object, onClick, ...rest }: AnchorHTMLAttributes<HTMLAnchorElement> & { object: string }) {
  const open = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(event);
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    openSheet(object);
  };
  return <a href={recordPath(object)} onClick={open} {...rest} />;
}

/** A link to a record, by its title once that's known. */
export function RecordLink({ object }: { object: string }) {
  const title = useTitle(object);
  return <SheetLink object={object}>{title ?? idOf(object)}</SheetLink>;
}

/** A record's title, or that it's withheld, for a condition or a path that names a record. */
export function RecordTitle({ object }: { object: string }) {
  const title = useTitle(object);
  if (title === undefined) return <span>…</span>;
  return title === null ? <Withheld /> : <span>{title}</span>;
}

export function Withheld() {
  return (
    <span className="withheld" title={t("Above your clearance")}>
      <IconLock size={14} stroke={1.75} aria-hidden="true" />
      {t("Withheld")}
    </span>
  );
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Whether the values inside are read in UTC, as on an export, rather than in the reader's own zone. */
export const InUtc = createContext(false);

export function Value({ value, unit, values }: { value: unknown; unit?: string; values?: string[] }) {
  const utc = useContext(InUtc);
  if (value === null || value === undefined || value === "") {
    return <span className="quiet">—</span>;
  }
  if (isObject(value)) {
    if (value.withheld === true) return <Withheld />;
    if ("untrusted_text" in value) return <Value value={value.untrusted_text} unit={unit} />;
    if ("amount" in value && "currency" in value) {
      return <span>{formatAmount(value.amount as number, String(value.currency))}</span>;
    }
    if (Array.isArray(value.first)) {
      return <ValueList items={value.first} more={value.more === true} />;
    }
    if (Array.isArray(value.records)) {
      return <ValueList items={value.records} more={value.more === true} />;
    }
    if (typeof value.object === "string") {
      return <SheetLink object={value.object}>{String(value.title ?? value.object)}</SheetLink>;
    }
    return <span className="soft">{JSON.stringify(value)}</span>;
  }
  if (Array.isArray(value)) {
    return <ValueList items={value} more={false} />;
  }
  if (typeof value === "boolean") {
    return <span>{value ? t("Yes") : t("No")}</span>;
  }
  if (typeof value === "number") {
    return <span>{formatNumber(value)}{unit ? ` ${unit}` : ""}</span>;
  }
  if (typeof value === "string") {
    if (isRecordRef(value)) {
      return <RecordLink object={value} />;
    }
    if (isDateLike(value)) return <span>{utc ? formatUtc(value) : formatDate(value)}</span>;
    // An enum's value is a name from the model, so it reads as words.
    if (values?.includes(value)) return <span className="enum">{label(value)}</span>;
    return <span>{breaking(value)}{unit ? ` ${unit}` : ""}</span>;
  }
  return <span>{String(value)}</span>;
}

/** An address or a path, which has no spaces, may go onto a second line after its @ or a slash rather than mid-word. */
function breaking(text: string): ReactNode {
  const parts = /\s/.test(text) ? [text] : text.split(/(?<=[@/])/);
  return parts.length === 1 ? text : parts.map((part, i) => <Fragment key={i}>{i > 0 ? <wbr /> : null}{part}</Fragment>);
}

function ValueList({ items, more }: { items: unknown[]; more: boolean }) {
  if (items.length === 0) return <span className="quiet">{t("None")}</span>;
  return (
    <span>
      {items.slice(0, 3).map((item, i) => (
        <span key={i}>
          {i > 0 ? ", " : ""}
          <Value value={item} />
        </span>
      ))}
      {items.length > 3 || more ? <span className="quiet"> {t("and more")}</span> : null}
    </span>
  );
}

/** A comment's words, with the colleagues it mentions picked out. Comments are text people wrote, shown as text. */
export function Said({ text }: { text: unknown }) {
  const parts = plainText(text).split(/(?<![\w.@-])(@[A-Za-z0-9_.-]*[A-Za-z0-9_])/);
  return (
    <span className="break pre-wrap">
      {parts.map((part, n) => (n % 2 === 1 ? <b key={n} className="dossier-strong" data-mention>{part}</b> : part))}
    </span>
  );
}
