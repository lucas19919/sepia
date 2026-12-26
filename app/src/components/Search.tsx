// Search from anywhere: a window in the middle of the screen, which the search button in the frame's top row or Ctrl+K
// opens. What it finds is listed under the question. It finds records and actions by title or key, and documents and
// email by the words in them, at the searcher's clearance, through the engine's `find`. Each kind it finds has one entry
// in KINDS, saying what its group is called, how a result reads and where it leads, so a new kind is one more entry here
// and one more source in the engine. A kind this screen doesn't know yet isn't shown.

import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { IconBolt, IconFileText, IconListSearch, IconMail, IconSearch } from "@tabler/icons-react";
import { tool } from "../api";
import { describe } from "../load";
import { closePalette, openPalette, usePalette } from "../copilot";
import { formatStamp, label, typeLabel, typePlural } from "../format";
import { k, t } from "../i18n";
import { navigate, openSheet } from "../router";
import { DocumentReader, type DocToRead } from "./Documents";

type Found = Record<string, unknown>;
type Group = { kind: string; found: Found[] };

/** A value's words, or nothing when it's withheld or isn't text. */
function text(value: unknown): string {
  if (typeof value === "string") return value;
  if (value && typeof value === "object" && "untrusted_text" in value) return String((value as { untrusted_text: unknown }).untrusted_text);
  return "";
}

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
      const type = object.slice(0, object.indexOf("/"));
      return { name: text(r.title) || object.slice(object.indexOf("/") + 1), what: typeLabel(type) };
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
    shows: (m) => ({ icon: <IconMail className="icon" aria-hidden="true" />, name: text(m.title) || t("Email"), what: m.at ? formatStamp(String(m.at)) : "" }),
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

/** The top row's search button, and the window it opens: the question, and what it finds under it. The button or
 * Ctrl+K opens it; Escape, a choice or a click outside closes it and empties it. */
export function TopSearch({ keys: keyName }: { keys: string }) {
  const open = usePalette();
  const [typed, setTyped] = useState("");
  const [groups, setGroups] = useState<Group[]>([]);
  const [problem, setProblem] = useState<string>();
  const [at, setAt] = useState(0);
  const [reading, setReading] = useState<{ doc: DocToRead; asked: string } | null>(null);
  const asked = useRef(0);
  const input = useRef<HTMLInputElement>(null);

  // Opened, the cursor goes in the question. Closed, the question empties.
  useEffect(() => {
    if (open) input.current?.focus();
    else setTyped("");
  }, [open]);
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
            <span className="palette-name">{shown.name}</span>
            <span className="muted">{shown.what}</span>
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
          <span className="palette-name">{t("Search records for “{name}” in Explore", { name: wanted })}</span>
        </>
      ),
    });
  }
  const choose = (index: number) => {
    const item = items[index];
    if (!item) return;
    closePalette();
    item.go();
  };
  const keys = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closePalette();
    } else if (event.key === "ArrowDown") {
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
  return (
    <>
      <button type="button" className="frame-btn square" data-tip={t("Search")} data-tip-below aria-label={t("Search")} aria-keyshortcuts={keyName} onClick={openPalette}>
        <IconSearch className="icon" aria-hidden="true" />
      </button>
      {open ? (
        // A click on the dimmed page, outside the window, closes it.
        <div className="search-window" onMouseDown={(e) => e.target === e.currentTarget && closePalette()}>
          <div className="search-box" role="dialog" aria-label={t("Search")} onKeyDown={keys}>
            <label className="search">
              <IconSearch className="icon" aria-hidden="true" />
              <input
                ref={input}
                type="search"
                value={typed}
                onChange={(e) => setTyped(e.target.value)}
                placeholder={t("Search records, documents and email")}
                aria-label={t("Search")}
                aria-keyshortcuts={keyName}
                role="combobox"
                aria-expanded={showing}
                aria-controls="search-results"
                aria-activedescendant={showing && items[at] ? `search-${at}` : undefined}
              />
            </label>
            {showing ? (
              <div className="search-results" id="search-results" role="listbox" aria-label={t("Found")}>
                {problem ? <p className="problem palette-problem">{problem}</p> : null}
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
            ) : null}
          </div>
        </div>
      ) : null}
      {reading ? <DocumentReader doc={reading.doc} asked={reading.asked} onClose={() => setReading(null)} /> : null}
    </>
  );
}
