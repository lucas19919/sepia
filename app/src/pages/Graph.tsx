// The records around one, drawn as a graph, as a dossier's neighbourhood shows it. Expanding a record shows what it's
// linked to, a link with more records than are drawn shows as a pill that opens the full list, and two records can be
// joined by the shortest path between them. Investigate's canvas is `Case.tsx`. Nothing here knows a business: the shapes and colours come from the model.

import { useEffect, useMemo, useState } from "react";
import { SignedOut, tool, type Me } from "../api";
import { describe } from "../load";
import { openSheet } from "../router";
import { label, plural } from "../format";
import { t } from "../i18n";
import { GraphCanvas, type GEdge, type GNode } from "../components/GraphCanvas";

type Flag = { rule: string; severity?: string | null };
type Shown = { object: string; title: unknown; flags?: Flag[] };
type NbLink = { link: string; to: string; cardinality: string; total?: number; records?: Shown[]; withheld?: boolean };
type Neighbourhood = { object: string; type: string; title: unknown; flags: Flag[]; links: NbLink[]; links_withheld?: number };

type RecordNode = { kind: "record"; object: string; type: string; title: unknown; flags: Flag[]; expanded: boolean };
type GroupNode = { kind: "group"; id: string; from: string; link: string; to: string; remaining: number; withheld?: boolean };
type Edge = { from: string; to: string; link: string; locked?: boolean };

const RANK: Record<string, number> = { high: 3, medium: 2, low: 1 };

function worst(flags: Flag[]): string | null {
  return flags.reduce<string | null>((w, f) => ((RANK[f.severity ?? "low"] ?? 0) > (RANK[w ?? ""] ?? 0) ? f.severity ?? "low" : w), null);
}

function titleText(title: unknown): string {
  if (typeof title === "string") return title;
  if (typeof title === "number") return String(title);
  if (title && typeof title === "object" && "untrusted_text" in title) return String((title as { untrusted_text: unknown }).untrusted_text);
  return "";
}

/** Colour means type, the same colour for a type everywhere. */
export function useTypeColours(me: Me): (type: string) => string {
  return useMemo(() => {
    const order = new Map(me.catalog.types.map((t, i) => [t.name, i]));
    return (type: string) => `var(--type-${((order.get(type) ?? 0) % 8) + 1})`;
  }, [me]);
}

/** The records around one, drawn as a compact neighbourhood graph. */
export function RecordGraph({ me, start, height = 560, onSignedOut }: {
  me: Me;
  start: string;
  height?: number;
  onSignedOut: () => void;
  compact?: boolean;
}) {
  const colourOf = useTypeColours(me);
  const [records, setRecords] = useState<Map<string, RecordNode>>(new Map());
  const [groups, setGroups] = useState<Map<string, GroupNode>>(new Map());
  const [edges, setEdges] = useState<Map<string, Edge>>(new Map());
  const [selected, setSelected] = useState<string>();
  const [problem, setProblem] = useState<string>();
  // Links the person can't read at all, from the records opened so far, which are counted but never named.
  const [unreadable, setUnreadable] = useState<Map<string, number>>(new Map());

  const expand = async (object: string) => {
    setProblem(undefined);
    try {
      const nb: Neighbourhood = await tool("neighbourhood", { object });
      setUnreadable((all) => new Map(all).set(nb.object, nb.links_withheld ?? 0));
      setRecords((all) => {
        const next = new Map(all);
        next.set(nb.object, { kind: "record", object: nb.object, type: nb.type, title: nb.title, flags: nb.flags ?? [], expanded: true });
        for (const l of nb.links) {
          for (const r of l.records ?? []) {
            const had = next.get(r.object);
            next.set(r.object, { kind: "record", object: r.object, type: l.to, title: r.title, flags: r.flags ?? [], expanded: had?.expanded ?? false });
          }
        }
        return next;
      });
      setGroups((all) => {
        const next = new Map(all);
        for (const l of nb.links) {
          const id = `group:${nb.object}:${l.link}`;
          const remaining = (l.total ?? 0) - (l.records?.length ?? 0);
          if (l.withheld) next.set(id, { kind: "group", id, from: nb.object, link: l.link, to: l.to, remaining: 0, withheld: true });
          else if (remaining > 0) next.set(id, { kind: "group", id, from: nb.object, link: l.link, to: l.to, remaining });
        }
        return next;
      });
      setEdges((all) => {
        const next = new Map(all);
        for (const l of nb.links) {
          for (const r of l.records ?? []) {
            const key = [nb.object, r.object].sort().join("|") + `|${l.link}`;
            if (![...next.values()].some((e) => (e.from === r.object && e.to === nb.object) || (e.from === nb.object && e.to === r.object))) {
              next.set(key, { from: nb.object, to: r.object, link: l.link });
            }
          }
          const id = `group:${nb.object}:${l.link}`;
          if (l.withheld || (l.total ?? 0) > (l.records?.length ?? 0)) next.set(id, { from: nb.object, to: id, link: l.link, locked: l.withheld });
        }
        return next;
      });
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    }
  };

  useEffect(() => {
    setRecords(new Map());
    setGroups(new Map());
    setEdges(new Map());
    setSelected(start || undefined);
    if (start) void expand(start);
    // Only when the starting record changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [start]);

  const gNodes: GNode[] = [
    ...[...records.values()].map((r) => ({ id: r.object, label: titleText(r.title) || r.object, type: r.type, severity: worst(r.flags), focus: r.object === start })),
    ...[...groups.values()].filter((g) => records.has(g.from)).map((g) => ({ id: g.id, label: g.withheld ? t("Withheld") : t("{n} more", { n: g.remaining }), type: g.to, group: true })),
  ];
  const ids = new Set(gNodes.map((n) => n.id));
  const gEdges: GEdge[] = [...edges.values()]
    .filter((e) => ids.has(e.from) && ids.has(e.to))
    .map((e) => ({ from: e.from, to: e.to, label: label(e.link), locked: e.locked }));

  const withheldLinks = [...unreadable.entries()].filter(([object]) => records.has(object)).reduce((n, [, count]) => n + count, 0);

  return (
    <div>
      {problem ? <p className="problem">{problem}</p> : null}
      <GraphCanvas
        nodes={gNodes}
        edges={gEdges}
        selected={selected}
        colourOf={colourOf}
        onSelect={(id) => {
          setSelected(id);
          if (id && id !== start && records.has(id)) openSheet(id);
        }}
        onOpen={(id) => (records.has(id) ? void expand(id) : undefined)}
        height={height}
        spring={120}
      />
      {withheldLinks > 0 ? <p className="meta">{plural(withheldLinks, t("withheld link"), t("withheld links"))}</p> : null}
    </div>
  );
}
