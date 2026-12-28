// Search from anywhere (Ctrl+K), through the engine's `find`. A new kind of result is one more entry in KINDS and one
// more source in the engine.

import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { IconBolt, IconFileText, IconListSearch, IconMail, IconSearch } from "@tabler/icons-react";
import { tool } from "../api";
import { describe } from "../load";
import { closePalette, openPalette, usePalette } from "../copilot";
import { formatStamp, label, typeLabel, typePlural, idOf, typeOf } from "../format";
import { k, t } from "../i18n";
import { closePhoneSheet, isPhone, togglePhoneSheet, usePhone, usePhoneFrame } from "../phone";
import { navigate, openSheet } from "../router";
import { Popover } from "../ui";
import { DocumentReader, type DocToRead } from "./Documents";
import { PhoneDrawer } from "./PhoneFrame";
import { plainText } from "../values";

type Found = Record<string, unknown>;
type Group = { kind: string; found: Found[] };

type Kind = {
  group: string;
  /** What one result reads as: its name, and what it is. */
  shows: (found: Found) => { icon?: ReactNode; name: string; what: string };
  /** Opens it. A document has no page of its own, so it opens in the reader, through `read`. */
  go: (found: Found, read: (doc: DocToRead) => void) => void;
};

const KINDS: Record<string, Kind> = {
  record: {
    group: k("Records"),
    shows: (r) => {
      const object = String(r.object);
      const type = typeOf(object);
      return { name: plainText(r.title) || idOf(object), what: typeLabel(type) };
    },
    go: (r) => openSheet(String(r.object)),
  },
  document: {
    group: k("Documents"),
    shows: (d) => ({ icon: <IconFileText className="icon" aria-hidden="true" />, name: String(d.title || d.filename), what: t("Page {n}", { n: Number(d.page) }) }),
    go: (d, read) => read({ id: String(d.document_id), filename: String(d.filename), title: String(d.title), source: String(d.source), page_count: Number(d.page_count) }),
  },
  email: {
    group: k("Email"),
    shows: (m) => ({ icon: <IconMail className="icon" aria-hidden="true" />, name: plainText(m.title) || t("Email"), what: m.at ? formatStamp(String(m.at)) : "" }),
    go: (m) => openSheet(String(m.object)),
  },
  action: {
    group: k("Actions"),
    shows: (a) => ({ icon: <IconBolt className="icon" aria-hidden="true" />, name: label(String(a.action)), what: t("Action on {name}", { name: typePlural(String(a.type)).toLowerCase() }) }),
    // An action runs on records, which are picked in their list.
    go: (a) => navigate(`/explore/${encodeURIComponent(String(a.type))}`),
  },
};

/** How long typing has to stop before it's searched. */
const PAUSE_MS = 120;

/** Opens search, from its button or with Ctrl+K. */
export const openSearch = () => (isPhone() ? togglePhoneSheet("search") : openPalette());

/** The top row's search button, and what it opens: the question, and what it finds under it. Beside a mouse it drops from
 * the button as a menu does. On a phone the page's card slides down off it, as off a space's sections. */
export function TopSearch({ keys: keyName }: { keys: string }) {
  const phone = usePhone();
  const palette = usePalette();
  const frame = usePhoneFrame();
  const open = phone ? frame.open === "search" : palette;
  const close = phone ? closePhoneSheet : closePalette;
  const [typed, setTyped] = useState("");
  const [groups, setGroups] = useState<Group[]>([]);
  const [problem, setProblem] = useState<string>();
  const [at, setAt] = useState(0);
  const [reading, setReading] = useState<{ doc: DocToRead; asked: string } | null>(null);
  const asked = useRef(0);
  const input = useRef<HTMLInputElement>(null);

  // Opened, the last question is gone and the cursor is in the next. On a phone it keeps its words while the card slides
  // back over it.
  useLayoutEffect(() => {
    if (!open) return;
    setTyped("");
    setGroups([]);
    if (phone) input.current?.focus();
  }, [open, phone]);
  useEffect(() => {
    const wanted = typed.trim();
    const mine = ++asked.current;
    if (!wanted) {
      setGroups([]);
      setProblem(undefined);
      return;
    }
    const wait = window.setTimeout(() => {
      tool("find", { text: wanted }).then(
        (reply: { groups: Group[] }) => {
          if (mine !== asked.current) return;
          setGroups(reply.groups.filter((g) => KINDS[g.kind]));
          setProblem(undefined);
          setAt(0);
        },
        (error) => mine === asked.current && setProblem(describe(error)),
      );
    }, PAUSE_MS);
    return () => window.clearTimeout(wait);
  }, [typed]);

  // Every result in order, then the full search in Explore, which is always last.
  const wanted = typed.trim();
  const items: { key: string; go: () => void; row: ReactNode; group?: string }[] = [];
  for (const group of groups) {
    const kind = KINDS[group.kind];
    group.found.forEach((found, i) => {
      const shown = kind.shows(found);
      items.push({
        key: `${group.kind} ${i}`,
        group: i === 0 ? t(kind.group) : undefined,
        go: () => kind.go(found, (doc) => setReading({ doc, asked: wanted })),
        row: (
          <>
            {shown.icon}
            <span className="truncate">{shown.name}</span>
            <span className="quiet">{shown.what}</span>
          </>
        ),
      });
    });
  }
  if (wanted) {
    items.push({
      key: "explore",
      go: () => navigate(`/explore?search=${encodeURIComponent(wanted)}`),
      row: (
        <>
          <IconListSearch className="icon" aria-hidden="true" />
          <span className="truncate">{t("Search records for “{name}” in Explore", { name: wanted })}</span>
        </>
      ),
    });
  }
  const choose = (index: number) => {
    const item = items[index];
    if (!item) return;
    close();
    item.go();
  };
  const keys = (event: KeyboardEvent) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setAt((n) => Math.min(n + 1, items.length - 1));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setAt((n) => Math.max(n - 1, 0));
    } else if (event.key === "Enter") {
      event.preventDefault();
      choose(at);
    }
  };

  const showing = open && (items.length > 0 || Boolean(problem));
  const field = (
    <label className={phone ? "phone-search" : "ui-combobox-search"}>
      <IconSearch className="icon" aria-hidden="true" />
      <input
        ref={input}
        type="search"
        value={typed}
        onChange={(e) => setTyped(e.target.value)}
        onKeyDown={keys}
        placeholder={t("Search records, documents and email")}
        aria-label={t("Search")}
        aria-keyshortcuts={keyName}
        role="combobox"
        aria-expanded={showing}
        aria-controls="search-results"
        aria-activedescendant={showing && items[at] ? `search-${at}` : undefined}
      />
    </label>
  );
  const found = problem || items.length > 0 ? (
    // A finger that starts to scroll wants the room the keyboard takes.
    <div className="search-results" id="search-results" role="listbox" aria-label={t("Found")} onTouchMove={() => input.current?.blur()}>
      {problem ? <p className="problem">{problem}</p> : null}
      {items.map((item, i) => (
        <div key={item.key} role="presentation">
          {item.group ? <div className="palette-group" role="presentation">{item.group}</div> : null}
          <div
            id={`search-${i}`}
            role="option"
            aria-selected={i === at}
            className={`palette-item${i === at ? " on" : ""}`}
            onMouseEnter={() => setAt(i)}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => choose(i)}
          >
            {item.row}
          </div>
        </div>
      ))}
    </div>
  ) : null;
  const button = (
    <button type="button" className="frame-btn square" data-tip={t("Search")} data-tip-below aria-label={t("Search")} aria-keyshortcuts={keyName} aria-expanded={open} onClick={phone ? openSearch : undefined}>
      <IconSearch className="icon" aria-hidden="true" />
    </button>
  );
  return (
    <>
      {phone ? (
        <>
          {button}
          <PhoneDrawer id="search" label={t("Search")} tall={Boolean(typed)}>
            {field}
            {found}
          </PhoneDrawer>
        </>
      ) : (
        <Popover list align="end" width={420} open={open} onOpenChange={(on) => (on ? openPalette() : closePalette())} trigger={button}>
          {field}
          {found}
        </Popover>
      )}
      {reading ? <DocumentReader doc={reading.doc} asked={reading.asked} onClose={() => setReading(null)} /> : null}
    </>
  );
}
