// What a change does, as one table: each thing as it is now and with the change, under the type or action it's part of.

import { IconAdjustments } from "@tabler/icons-react";
import type { Me } from "../api";
import { levelName, plural, typePlural } from "../format";
import { RowsTable, type Col } from "../components/RowsTable";
import { TypeIcon } from "../components/TypeIcon";
import { t } from "../i18n";
import type { Change, Part, Side } from "./ChangeShared";
import { actionName } from "./ChangeParts";
import { typeWords } from "./Model";

type Row = { key: string; part: Part; line: Part["lines"][number] };

/** Every row of a change, a type's own before its actions'. */
export function comparedRows(c: Change): Row[] {
  const changed = c.parts.filter((p) => p.change !== "unchanged");
  const home = (p: Part) => (p.kind === "action" && p.type ? p.type : p.part);
  const homes = [...new Set(changed.map(home))];
  return [...changed]
    .sort((a, b) => homes.indexOf(home(a)) - homes.indexOf(home(b)) || Number(a.kind === "action") - Number(b.kind === "action"))
    .flatMap((part) => part.lines.flatMap((line, i) => (line.about === undefined ? [] : [{ key: `${part.part} ${i}`, part, line }])));
}

/** What a row is about: the model's own word, or what every part has. */
function aboutOf(line: Row["line"]): string {
  if (typeof line.about === "string") return line.about;
  const words: Record<string, string> = {
    meaning: t("What it is"),
    readers: t("Who can read"),
    source: t("Read from"),
    kept: t("Records kept back"),
    written: t("How it's written"),
    runners: t("Who can do it"),
    approval: t("Approval"),
    first: t("Reads first"),
    when: t("When to do it"),
    does: t("What it does"),
    compartment: t("Compartment"),
  };
  return words[line.about?.of ?? ""] ?? "";
}

function said(side: Side): string {
  if (!side) return "";
  if (typeof side === "string") return side;
  if ("needs" in side) return levelName(side.needs);
  if ("link" in side) return t("Link to {type}", { type: typePlural(side.link) });
  return side.values.length ? t("Choice: {values}", { values: side.values.join(", ") }) : typeWords(side.kind);
}

/** Where a row's value is read from, when that's a system: "erp · clients.name". */
function readFrom({ line }: Row): string {
  const from = line.read ?? line.from;
  return from?.includes(" · ") ? from.replace("worked out in its query", t("worked out in its query")) : "";
}

const NONE = <span className="soft">–</span>;

export function Compared({ me, c, rows, onOpen }: { me: Me; c: Change; rows: Row[]; onOpen: (part: string) => void }) {
  const settled = Boolean(c.published) || c.state === "abandoned";
  const now = (r: Row) => {
    const words = said(r.line.now ?? null);
    if (!words) return r.line.mark === "-" ? <span className="soft">{t("Removed")}</span> : t("Changed");
    const wider = r.part.widens && typeof r.line.now === "object" && r.line.now && "needs" in r.line.now && r.line.was;
    return wider ? <span className="kind decide" title={t("More people can read this than before.")}>{words}</span> : <span title={words}>{words}</span>;
  };
  const cols: Col<Row>[] = [
    { key: "what", label: t("What"), said: true, cell: (r) => aboutOf(r.line) },
    ...(rows.some((r) => r.line.was) ? [{ key: "was", label: t("Now"), cell: (r: Row) => { const words = said(r.line.was ?? null); return words ? <span title={words}>{words}</span> : NONE; } }] : []),
    { key: "now", label: t("With this change"), cell: now },
    ...(rows.some(readFrom) ? [{ key: "from", label: t("Read from"), cell: (r: Row) => readFrom(r) || null }] : []),
  ];
  const heading = (_: string, [{ part }]: Row[]) => {
    const did = part.change === "new" ? t("New") : part.change === "removed" ? t("Removed") : t("Changed");
    const records = part.tried?.records;
    return (
      <span className="compared-head" data-part={part.part}>
        <span className="glyph">{part.type ? <TypeIcon me={me} type={part.type} /> : <IconAdjustments size={16} aria-hidden="true" />}</span>
        <button type="button" onClick={() => onOpen(part.part)}>{part.kind === "type" ? typePlural(part.part) : part.kind === "action" ? actionName(part) : part.name}</button>
        <small>{[part.kind === "action" ? t("Action") : undefined, did, records != null ? plural(records, t("record"), t("records")) : undefined].filter(Boolean).join(" · ")}</small>
        {settled || part.change === "removed" ? null : part.review.state === "approved" ? <span className="kind ok push">{t("Approved")}</span> : <span className="kind decide push">{part.review.state === "changed_since_approval" ? t("Needs re-review") : t("To approve")}</span>}
      </span>
    );
  };
  return (
    <div className="compared">
      <RowsTable
        label={t("Changes")}
        rows={rows}
        cols={cols}
        rowKey={(r) => r.key}
        rowName={(r) => `${r.part.name}, ${aboutOf(r.line)}`}
        group={(r) => r.part.part}
        renderHeading={heading}
        onOpen={(r) => onOpen(r.part.part)}
        empty={t("Nothing here")}
      />
    </div>
  );
}
