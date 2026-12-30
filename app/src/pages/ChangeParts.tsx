// What a change's parts say, in words and as written, and the map of what it adds.

import type { Me } from "../api";
import { formatNumber, label, lower, plural, typePlural } from "../format";
import { Button } from "../ui";
import { GraphCanvas, type GEdge, type GNode } from "../components/GraphCanvas";
import { useTypeGlyphs } from "../components/TypeIcon";
import { t } from "../i18n";
import { type Part, type Change, who } from "./ChangeShared";

/** Who started a change, and the AI they drafted it with, if one did. */
export function startedBy(me: Me, c: Change): string {
  return c.started.with ? t("{with}, as {who}", { with: c.started.with, who: who(me, c.started.by) }) : who(me, c.started.by);
}

/** A pack's writes to other systems that wait for a person: approved here, by someone signed in, never by an AI.
 * Publishing waits until they are. */
export function WritesToReview({ pack, writes, busy, onApprove }: { pack: string; writes: string[]; busy: boolean; onApprove: () => void }) {
  return (
    <div className="row wrap" data-writes={pack}>
      <div className="grow">
        <div className="row-title">{t("Writes to other systems")}</div>
        <div className="row-sub"><code>{writes.join(", ")}</code>{" "}{t("each one approved")}</div>
      </div>
      <span className="kind decide">{t("Needs a person")}</span>
      <Button disabled={busy} onClick={onApprove}>{t("Approve")}</Button>
    </div>
  );
}

/** An action's name without the type it's on: "Chase, on orders" is "Chase". */
export function actionName(a: Part): string {
  const at = a.name.indexOf(", on ");
  return at > 0 ? a.name.slice(0, at) : a.name;
}

/** Lines of a plain diff, each marked as added, removed or changed. */
export function DiffLines({ lines }: { lines: Part["lines"] }) {
  return (
    <ul className="diff">
      {lines.map((l, i) => (
        <li key={i}>
          <span className={`mark ${l.mark === "+" ? "add" : l.mark === "-" ? "del" : "chg"}`} aria-label={l.mark === "+" ? t("Added") : l.mark === "-" ? t("Removed") : t("Changed")}>{l.mark === "-" ? "−" : l.mark}</span>
          <span>{l.text}</span>
          <span className="meta">{l.from?.replace("worked out in its query", t("worked out in its query")) ?? ""}</span>
        </li>
      ))}
    </ul>
  );
}

const NEWLINE = String.fromCharCode(10);

type DiffOp = { kind: "ctx" | "add" | "del"; line: string };

/** Interleaved unified diff between `was` and `now` via LCS. */
function unifiedDiff(was: string[], now: string[]): DiffOp[] {
  const m = was.length;
  const n = now.length;
  const table = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      table[i][j] = was[i] === now[j] ? table[i + 1][j + 1] + 1 : Math.max(table[i + 1][j], table[i][j + 1]);
    }
  }
  const out: DiffOp[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (was[i] === now[j]) {
      out.push({ kind: "ctx", line: now[j] });
      i++;
      j++;
    } else if (table[i + 1][j] >= table[i][j + 1]) {
      out.push({ kind: "del", line: was[i] });
      i++;
    } else {
      out.push({ kind: "add", line: now[j] });
      j++;
    }
  }
  while (i < m) out.push({ kind: "del", line: was[i++] });
  while (j < n) out.push({ kind: "add", line: now[j++] });
  return out;
}

/** A part rendered as an interleaved unified diff. */
export function WrittenDiff({ draft, live }: { draft?: string | null; live?: string | null }) {
  const lines = (text?: string | null) => (text ? text.trimEnd().split(NEWLINE) : []);
  const ops = unifiedDiff(lines(live), lines(draft));
  return (
    <pre className="language">
      {ops.map((op, i) => (
        <span key={i} className={op.kind}>
          {op.kind === "add" ? "+ " : op.kind === "del" ? "- " : "  "}
          {op.line}
          {NEWLINE}
        </span>
      ))}
    </pre>
  );
}


/** What a change does to a part, in a few words. */
export function doneTo(part: Part): string {
  if (part.change === "new") return t("New");
  if (part.change === "removed") return t("Removed");
  const fields = part.lines.filter((l) => l.field).length;
  const links = part.lines.filter((l) => l.member?.of === "link").length;
  if (fields) return `+${plural(fields, t("property"), t("properties"))}`;
  if (links) return `+${plural(links, t("link"), t("links"))}`;
  return t("Changed");
}

/** What a change does to a type, under its name on the map. */
function underName(c: Change, ty: Change["map"]["types"][number]): string | undefined {
  const records = ty.records != null ? formatNumber(ty.records) : undefined;
  if (ty.change === "unchanged") return records;
  if (ty.change === "removed") return t("Removed");
  const part = c.parts.find((p) => p.part === ty.name);
  return ty.change === "new" ? [t("New"), records].filter(Boolean).join(" · ") : part ? doneTo(part) : t("Changed");
}

/** The model as it will be: what the change adds or changes, and the rest in grey. */
export function ChangeMap({ me, c, selected, onSelect, height = 480 }: { me: Me; c: Change; selected?: string; onSelect: (type?: string) => void; height?: number }) {
  const glyphOf = useTypeGlyphs(me);
  const nodes: GNode[] = c.map.types.map((ty) => ({
    id: ty.name,
    label: typePlural(ty.name),
    sub: underName(c, ty),
    type: ty.name,
    icon: glyphOf(ty.name),
    card: true,
    quiet: ty.change === "unchanged" || ty.change === "removed",
    faded: ty.change === "removed",
  }));
  const edges: GEdge[] = c.map.links.map((l) => ({ from: l.from, to: l.to, label: lower(label(l.name)), arrow: true }));
  return <GraphCanvas nodes={nodes} edges={edges} selected={selected} onSelect={(id) => onSelect(id)} onOpen={onSelect} height={height} labelEdges={edges.length <= 16} rows label={t("The model with this change")} />;
}
