// What a thread's messages say about who's in it, as the thread view (pages/ThreadPlace.tsx) reads them: an outsider's
// words unwrapped, lists of addresses, the firm's own addresses, and who else a Reply all goes to.

import { t } from "./i18n";

/** Text as a person reads it: an outsider's words unwrapped, a withheld value said so. */
export function plain(v: unknown): string {
  if (v == null) return "";
  if (typeof v === "string") return v;
  if (typeof v === "object" && "untrusted_text" in v) return plain((v as { untrusted_text: unknown }).untrusted_text);
  if (typeof v === "object" && "withheld" in v) return t("Withheld");
  return String(v);
}

export const isWithheld = (v: unknown) => typeof v === "object" && v !== null && (v as { withheld?: unknown }).withheld === true;

/** A list of addresses, from a list or from text separated by commas. A withheld list has none. */
export function addresses(v: unknown): string[] {
  if (Array.isArray(v)) return v.map(plain).map((a) => a.trim()).filter(Boolean);
  if (typeof v === "string") return v.split(",").map((a) => a.trim()).filter(Boolean);
  return [];
}

/** The firm's own addresses in a thread: its mailbox's, whoever sent the firm's messages, and, with neither known,
 * the addresses every message from outside was sent to, not copied to. */
export function ownAddresses(mailbox: string, messages: { direction: string; from?: unknown; to?: unknown; cc?: unknown }[]): Set<string> {
  const lower = (list: string[]) => list.map((a) => a.toLowerCase());
  const own = new Set(lower([mailbox, ...messages.filter((m) => m.direction === "out").map((m) => plain(m.from))].filter(Boolean)));
  const incoming = messages.filter((m) => m.direction !== "out");
  if (own.size === 0 && incoming.length) {
    const toOf = (m: { to?: unknown; cc?: unknown }) => {
      const cc = new Set(lower(addresses(m.cc)));
      return lower(addresses(m.to)).filter((a) => !cc.has(a));
    };
    for (const a of toOf(incoming[0])) if (incoming.every((m) => toOf(m).includes(a))) own.add(a);
  }
  return own;
}

/** Who else a Reply all goes to: the latest message from outside's To and CC, without the firm's own addresses and
 * whoever the reply goes to anyway. */
export function replyAllCc(incoming: { from?: unknown; to?: unknown; cc?: unknown }[], own: Set<string>, correspondent: string): string {
  const latest = incoming[incoming.length - 1];
  if (!latest) return "";
  const skip = new Set([...own, correspondent.toLowerCase(), plain(latest.from).toLowerCase()]);
  const seen = new Set<string>();
  for (const a of [...addresses(latest.to), ...addresses(latest.cc)]) {
    const lower = a.toLowerCase();
    if (!skip.has(lower)) seen.add(lower);
  }
  return [...seen].join(", ");
}
