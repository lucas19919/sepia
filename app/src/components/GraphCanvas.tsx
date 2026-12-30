// Draws records or types as a graph: colour is type, a ring an open flag, a pill the records not drawn yet. Zooming out
// brings nodes closer and makes them and their names no smaller, until two cards would touch.

import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type MutableRefObject, type PointerEvent } from "react";
import type { Icon } from "@tabler/icons-react";
import { bounds, layered, roomToGrow, settle, type Pos } from "../graphlayout";
import { t } from "../i18n";
import { Button } from "../ui";

export type GNode = {
  id: string;
  label: string;
  type: string;
  /** A second line, on a card. */
  sub?: string;
  card?: boolean;
  /** A card's own mark, such as its type's glyph, and how wide it is, so the cards of a column line up. */
  icon?: Icon;
  wide?: number;
  group?: boolean;
  severity?: string | null;
  faded?: boolean;
  /** A pill for what the reader can't read, drawn dashed. */
  withheld?: boolean;
  /** Drawn stronger, such as the record or type a graph is about. */
  focus?: boolean;
  /** Drawn in grey, such as a type a change leaves as it is. */
  quiet?: boolean;
};
/** `faded` dims an edge that isn't part of what's being shown, such as a path. */
export type GEdge = { from: string; to: string; label: string; highlight?: boolean; locked?: boolean; arrow?: boolean; faded?: boolean };

const SEVERITY: Record<string, string> = { high: "var(--alert)", medium: "var(--decide)", low: "var(--ink-3)" };
const MOST_ZOOM = 2.5;
/** On a frame this narrow, a map too big for it opens at this zoom rather than whole, and is dragged from there. */
const NARROW = 600;
const READABLE = 0.7;
/** How far a finger may slip on a node and still have tapped it. */
const TAP = 8;

export function short(text: string, most = 26): string {
  return text.length > most ? `${text.slice(0, most - 1)}…` : text;
}

/** Half a node's width and height, for where edges stop and how much room the layout leaves. */
export function extent(n: GNode): { w: number; h: number } {
  if (n.card && n.wide) return { w: n.wide / 2, h: n.sub ? 23 : 16 };
  if (n.card) return { w: (n.icon ? 9 : 0) + Math.max(n.label.length * 7.4, (n.sub ?? "").length * 6.4, 60) / 2 + 16, h: n.sub ? 23 : 16 };
  if (n.group) return { w: Math.max(40, n.label.length * 3.4 + 22), h: 12 };
  return { w: 10, h: 10 };
}

/** Where the line from a node's centre towards `to` leaves the node's box. */
function edgeOf(at: { x: number; y: number }, to: { x: number; y: number }, size: { w: number; h: number }, round: boolean): { x: number; y: number } {
  const dx = to.x - at.x;
  const dy = to.y - at.y;
  if (!dx && !dy) return at;
  if (round) {
    const d = Math.hypot(dx, dy);
    return { x: at.x + (dx / d) * size.w, y: at.y + (dy / d) * size.h };
  }
  const t = Math.min(dx ? size.w / Math.abs(dx) : Infinity, dy ? size.h / Math.abs(dy) : Infinity);
  return { x: at.x + dx * t, y: at.y + dy * t };
}

type Point = { x: number; y: number };
type Box = { x0: number; y0: number; x1: number; y1: number };

/** A point on the curve from `s` through control point `c` to `e`. */
function along(s: Point, c: Point, e: Point, t: number): Point {
  const u = 1 - t;
  return { x: u * u * s.x + 2 * u * t * c.x + t * t * e.x, y: u * u * s.y + 2 * u * t * c.y + t * t * e.y };
}

function inside(p: Point, b: Box): boolean {
  return p.x > b.x0 && p.x < b.x1 && p.y > b.y0 && p.y < b.y1;
}

function overlaps(a: Box, b: Box): boolean {
  return a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
}

/** Above this many nodes, lines go straight and labels where they fall, so dragging stays quick. */
const ROUTED = 60;

/**
 * Where each edge runs and where its label sits. An edge that would cross another node bends around it, and a label
 * slides along its edge until it's clear of the nodes and of the labels placed before it.
 */
function route(nodes: GNode[], edges: GEdge[], at: (id: string) => Pos | undefined, sizes: Map<string, { w: number; h: number }>, labelKey: (e: GEdge) => string | null) {
  // Many edges of one link from one node, such as a vessel's eleven shipments, are named once.
  const named = new Set<string>();
  const boxes = new Map<string, Box>();
  for (const n of nodes) {
    const p = at(n.id);
    const s = sizes.get(n.id);
    if (p && s) boxes.set(n.id, { x0: p.x - s.w - 6, y0: p.y - s.h - 6, x1: p.x + s.w + 6, y1: p.y + s.h + 6 });
  }
  const routed = nodes.length <= ROUTED;
  // Only lines between cards bend: between dots a straight line reads better, even across another dot.
  const bends = routed && nodes.some((n) => n.card);
  const placedLabels: Box[] = [];
  return edges.map((e) => {
    const a = at(e.from);
    const b = at(e.to);
    const na = nodes.find((n) => n.id === e.from);
    const nb = nodes.find((n) => n.id === e.to);
    if (!a || !b || !na || !nb) return null;
    const others = bends ? [...boxes].filter(([id]) => id !== e.from && id !== e.to).map(([, box]) => box) : [];
    const mid = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    const clear = (c: Point) => {
      for (let t = 0.05; t < 0.96; t += 0.05) {
        const p = along(a, c, b, t);
        if (others.some((box) => inside(p, box))) return false;
      }
      return true;
    };
    let c = mid;
    if (bends && !clear(mid)) {
      const d = Math.hypot(b.x - a.x, b.y - a.y) || 1;
      const side = { x: -(b.y - a.y) / d, y: (b.x - a.x) / d };
      const tries = [90, -90, 150, -150, 220, -220, 300, -300].map((k) => ({ x: mid.x + side.x * k, y: mid.y + side.y * k }));
      c = tries.find(clear) ?? tries[0];
    }
    const start = edgeOf(a, c === mid ? b : c, sizes.get(e.from)!, !na.card && !na.group);
    const end = edgeOf(b, c === mid ? a : c, sizes.get(e.to)!, !nb.card && !nb.group);
    const control = c === mid ? { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 } : c;
    let text: Point | undefined;
    const key = e.label ? labelKey(e) : null;
    if (key !== null && !named.has(key)) {
      named.add(key);
      const w = e.label.length * 5.6 + 8;
      const boxAt = (p: Point): Box => ({ x0: p.x - w / 2, y0: p.y - 8, x1: p.x + w / 2, y1: p.y + 6 });
      const tries = routed ? [0.5, 0.38, 0.62, 0.28, 0.72, 0.2, 0.8] : [0.5];
      const allBoxes = [...boxes.values()];
      text = tries.map((t) => along(start, control, end, t)).find((p) => !allBoxes.some((box) => overlaps(boxAt(p), box)) && !placedLabels.some((box) => overlaps(boxAt(p), box)));
      // On a map of cards with no room for it, a link's name is left to the card's own page rather than put over another.
      if (!text && !bends) text = along(start, control, end, 0.5);
      if (text) placedLabels.push(boxAt(text));
    }
    const d = c === mid ? `M ${start.x} ${start.y} L ${end.x} ${end.y}` : `M ${start.x} ${start.y} Q ${control.x} ${control.y} ${end.x} ${end.y}`;
    return { d, text };
  });
}

/** An edge from one card's side to another's, leaving and arriving level, for cards in columns. */
function sideways(a: Pos | undefined, b: Pos | undefined, from: { w: number }, to: { w: number }): { d: string; text?: Point } | null {
  if (!a || !b) return null;
  const way = b.x < a.x ? -1 : 1;
  const start = a.x + way * from.w;
  const end = b.x - way * to.w;
  const mid = (start + end) / 2;
  return { d: `M ${start} ${a.y} C ${mid} ${a.y} ${mid} ${b.y} ${end} ${b.y}` };
}

const plain = () => "var(--rule-2)";

export function GraphCanvas({ nodes, edges, selected, colourOf = plain, onSelect, onOpen, height: given = 560, labelEdges = false, rows = false, columns = false, label = t("Graph of records and their links"), places }: {
  nodes: GNode[];
  edges: GEdge[];
  selected?: string;
  /** More nodes picked beside the selected one, drawn the same way. */
  colourOf?: (type: string) => string;
  /** `adding` is true when the node was picked with Shift, Ctrl or Cmd held, to add it to what's picked. */
  onSelect: (id: string | undefined, adding?: boolean) => void;
  onOpen?: (id: string) => void;
  /** In pixels, or `fill` for all its frame has. */
  height?: number | "fill";
  /** Name every edge, not only those next to the selected node. */
  labelEdges?: boolean;
  /** In rows, with every arrow pointing up, rather than by force. For a small graph with a direction. */
  rows?: boolean;
  /** Placed in columns, so lines run from side to side. */
  columns?: boolean;
  label?: string;
  /** Where each node sits, kept by whoever draws the graph, so a saved layout comes back exactly and can be saved
   * again. A node with a place is pinned there. */
  places?: MutableRefObject<Map<string, Pos>>;
}) {
  const marker = `arrow-${useId().replace(/:/g, "")}`;
  const own = useRef(new Map<string, Pos>());
  const positions = places ?? own;
  const frame = useRef<HTMLDivElement>(null);
  const svg = useRef<SVGSVGElement>(null);
  const moved = useRef(false);
  const [width, setWidth] = useState(800);
  const [tall, setTall] = useState(560);
  const height = given === "fill" ? tall : given;
  const [, setVersion] = useState(0);
  // The card a mouse is over in a map in columns, whose lines are drawn stronger.
  const [over, setOver] = useState<string>();
  const [view, setView] = useState({ x: -400, y: -height / 2, w: 800, h: height });
  const drag = useRef<{ kind: "pan" | "node"; id?: string; x: number; y: number; tapped?: Point } | null>(null);
  const fingers = useRef(new Map<number, Point>());
  const pinch = useRef<{ apart: number; mid: Point } | null>(null);

  const sizes = useMemo(() => new Map(nodes.map((n) => [n.id, extent(n)])), [nodes]);
  // Drawing units to a pixel on screen, never below one: what's drawn at this scale keeps its size on screen however
  // far out the view is, and grows when the view zooms in past the drawing's own size.
  const cards = nodes.filter((n) => n.card);
  const outward = Math.max(1, view.w / Math.max(1, width));
  const room = () => roomToGrow(cards.flatMap((n) => {
    const p = positions.current.get(n.id);
    // One dragged close to another doesn't make the rest smaller. A finger drags the map, so there all of them count.
    return p && (!p.pinned || width < NARROW) ? [{ x: p.x, y: p.y, ...sizes.get(n.id)! }] : [];
  }));
  // Cards in columns keep the space between them, which their lines run through.
  const scale = columns ? 1 : outward > 1 && cards.length ? Math.min(outward, room()) : outward;
  const drawn = useMemo(() => new Map([...sizes].map(([id, z]) => [id, { w: z.w * scale, h: z.h * scale }])), [sizes, scale]);

  /** The whole graph in the frame, at its own size or smaller. On a narrow frame, a map of cards that would be too
   * small to read opens at what isn't grey in it instead, unless it's `all` that's asked for. */
  const fitted = (w = width, all = false) => {
    if (columns && given === "fill") {
      // One that takes its page's room starts at the page's top left, as the table it stands in for does.
      const cardsAt = nodes.flatMap((n) => {
        const p = positions.current.get(n.id);
        const s = sizes.get(n.id)!;
        return p ? [{ x0: p.x - s.w, y0: p.y - s.h, x1: p.x + s.w, y1: p.y + s.h }] : [];
      });
      const x = Math.min(...cardsAt.map((c) => c.x0)) - 1;
      const y = Math.min(...cardsAt.map((c) => c.y0)) - 1;
      const zoom = cardsAt.length ? Math.min(1, w / (Math.max(...cardsAt.map((c) => c.x1)) + 1 - x), height / (Math.max(...cardsAt.map((c) => c.y1)) + 1 - y)) : 1;
      return { x: cardsAt.length ? x : 0, y: cardsAt.length ? y : 0, w: w / zoom, h: height / zoom };
    }
    const box = bounds(positions.current.values(), 40);
    let pad = { w: 0, h: 0 };
    for (const s of sizes.values()) pad = { w: Math.max(pad.w, s.w), h: Math.max(pad.h, s.h + 14) };
    const bw = box.w + pad.w * 2;
    const bh = box.h + pad.h * 2;
    const whole = Math.min(1, w / bw, height / bh);
    const near = !all && w < NARROW && cards.length > 0 && whole < READABLE;
    const zoom = near ? READABLE : whole;
    const loud = near ? cards.filter((n) => !n.quiet).flatMap((n) => positions.current.get(n.id) ?? []) : [];
    const middle = loud.length ? bounds(loud, 40) : box;
    const cx = middle.x + middle.w / 2;
    const cy = middle.y + middle.h / 2;
    return { x: cx - w / zoom / 2, y: cy - height / zoom / 2, w: w / zoom, h: height / zoom };
  };

  useEffect(() => {
    const el = frame.current;
    if (!el) return;
    const watch = new ResizeObserver(([entry]) => {
      const w = Math.round(entry.contentRect.width);
      if (w > 0) setWidth(w);
      const h = Math.round(entry.contentRect.height);
      if (h > 0) setTall(h);
    });
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  const shape = useMemo(() => JSON.stringify([nodes.map((n) => n.id), edges.map((e) => [e.from, e.to])]), [nodes, edges]);
  useEffect(() => {
    if (rows) {
      const placed = layered(
        nodes.map((n) => n.id),
        edges.filter((e) => e.arrow).map((e) => [e.from, e.to]),
        edges.filter((e) => !e.arrow).map((e) => [e.from, e.to]),
        new Map([...sizes].map(([id, s]) => [id, s.w * 2])),
      );
      for (const id of [...positions.current.keys()]) if (!placed.has(id)) positions.current.delete(id);
      for (const [id, p] of placed) {
        const had = positions.current.get(id);
        if (!had?.pinned) positions.current.set(id, { ...p, vx: 0, vy: 0 });
      }
    } else {
      const room = new Map(nodes.map((n) => [n.id, n.card || n.group ? Math.max(sizes.get(n.id)!.w, sizes.get(n.id)!.h) : Math.min(short(n.label).length * 3.3, 44)]));
      settle(nodes.map((n) => n.id), edges.map((e) => [e.from, e.to]), positions.current, 260, room);
    }
    if (!moved.current) setView(fitted());
    setVersion((v) => v + 1);
    // The layout only moves when the nodes or edges change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shape]);

  useEffect(() => {
    if (!moved.current) setView(fitted(width));
    else setView((v) => ({ ...v, h: (v.w * height) / width }));
    // Only when the frame changes size.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [width, height]);

  /** Where a pointer is, in the drawing's own units. */
  const toDrawing = (clientX: number, clientY: number) => {
    const box = svg.current?.getBoundingClientRect();
    if (!box) return { x: 0, y: 0 };
    return { x: view.x + ((clientX - box.left) / box.width) * view.w, y: view.y + ((clientY - box.top) / box.height) * view.h };
  };

  const down = (event: PointerEvent<SVGElement>, id?: string) => {
    event.stopPropagation();
    (event.target as Element).setPointerCapture?.(event.pointerId);
    const here = { x: event.clientX, y: event.clientY };
    fingers.current.set(event.pointerId, here);
    pinch.current = null;
    if (event.pointerType === "touch") {
      // A finger moves the map wherever it lands, and picks a node only by a tap. Two of them zoom.
      drag.current = fingers.current.size === 1 ? { kind: "pan", id, ...here, tapped: here } : null;
      return;
    }
    drag.current = { kind: id ? "node" : "pan", id, ...here };
    onSelect(id, id ? event.shiftKey || event.ctrlKey || event.metaKey : undefined);
  };
  /** Zooms by how far two fingers moved apart, and keeps what's between them there. */
  const pinched = (box: DOMRect) => {
    const [a, b] = [...fingers.current.values()];
    const now = { apart: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)), mid: { x: (a.x + b.x) / 2 - box.left, y: (a.y + b.y) / 2 - box.top } };
    const was = pinch.current;
    pinch.current = now;
    if (!was) return;
    moved.current = true;
    setView((v) => {
      const f = Math.max(was.apart / now.apart, width / MOST_ZOOM / v.w);
      const unit = v.w / box.width;
      return { x: v.x + (was.mid.x - now.mid.x * f) * unit, y: v.y + (was.mid.y - now.mid.y * f) * unit, w: v.w * f, h: v.h * f };
    });
  };
  const move = (event: PointerEvent<SVGSVGElement>) => {
    const box = svg.current?.getBoundingClientRect();
    if (!box) return;
    const here = { x: event.clientX, y: event.clientY };
    if (fingers.current.has(event.pointerId)) fingers.current.set(event.pointerId, here);
    if (fingers.current.size === 2) return pinched(box);
    const d = drag.current;
    if (!d) return;
    if (d.tapped) {
      if (Math.hypot(here.x - d.tapped.x, here.y - d.tapped.y) < TAP) return;
      d.tapped = undefined;
    }
    const scale = view.w / box.width;
    const dx = (event.clientX - d.x) * scale;
    const dy = (event.clientY - d.y) * scale;
    d.x = event.clientX;
    d.y = event.clientY;
    if (d.kind === "pan") {
      moved.current = true;
      setView((v) => ({ ...v, x: v.x - dx, y: v.y - dy }));
    } else if (d.id) {
      const p = positions.current.get(d.id);
      if (p) {
        p.x += dx;
        p.y += dy;
        p.pinned = true;
        setVersion((v) => v + 1);
      }
    }
  };
  const up = (event: PointerEvent<SVGSVGElement>) => {
    fingers.current.delete(event.pointerId);
    pinch.current = null;
    const was = drag.current;
    drag.current = null;
    if (was?.tapped && event.type === "pointerup") onSelect(was.id);
  };
  const wheel = (event: WheelEvent) => {
    const at = toDrawing(event.clientX, event.clientY);
    let factor = event.deltaY > 0 ? 1.12 : 1 / 1.12;
    if (view.w * factor < width / MOST_ZOOM) factor = width / MOST_ZOOM / view.w;
    moved.current = true;
    setView((v) => ({ x: at.x - (at.x - v.x) * factor, y: at.y - (at.y - v.y) * factor, w: v.w * factor, h: v.h * factor }));
  };
  // The wheel zooms the graph and never scrolls the page under it. React's `onWheel` is passive, so it can't stop the
  // page; the listener is added here instead, and reads the latest view through a ref.
  const zoom = useRef(wheel);
  zoom.current = wheel;
  useEffect(() => {
    const canvas = svg.current;
    if (!canvas) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      zoom.current(event);
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });
    return () => canvas.removeEventListener("wheel", onWheel);
  }, []);
  const fit = () => {
    moved.current = false;
    setView(fitted(width, true));
  };
  /** Zooms about the middle of the frame, as the wheel does about the pointer. */
  const zoomBy = (factor: number) => {
    moved.current = true;
    setView((v) => {
      let f = factor;
      if (v.w * f < width / MOST_ZOOM) f = width / MOST_ZOOM / v.w;
      const cx = v.x + v.w / 2;
      const cy = v.y + v.h / 2;
      return { x: cx - (v.w * f) / 2, y: cy - (v.h * f) / 2, w: v.w * f, h: v.h * f };
    });
  };
  const key = (event: KeyboardEvent<SVGGElement>, id: string) => {
    if (event.key === "Enter") onOpen?.(id);
    if (event.key === " ") {
      event.preventDefault();
      onSelect(id);
    }
  };

  const at = (id: string) => positions.current.get(id);
  const ways = columns ? edges.map((e) => sideways(at(e.from), at(e.to), drawn.get(e.from)!, drawn.get(e.to)!)) : route(nodes, edges, at, drawn, (e) => {
    if (selected && (e.from === selected || e.to === selected)) return `${selected}|${e.label}`;
    return labelEdges || e.highlight ? `${e.from}|${e.to}|${e.label}` : null;
  });
  const near = new Set(selected ? edges.filter((e) => e.from === selected || e.to === selected).flatMap((e) => [e.from, e.to]) : []);

  return (
    <div className="card graph-frame" ref={frame}>
      <div className="graph-tools" role="group" aria-label={t("Zoom")}>
        <Button className="square" aria-label={t("Zoom out")} data-tip={t("Zoom out")} data-tip-below onClick={() => zoomBy(1.25)}>−</Button>
        <Button className="square" aria-label={t("Zoom in")} data-tip={t("Zoom in")} data-tip-below onClick={() => zoomBy(1 / 1.25)}>+</Button>
        <Button onClick={fit}>{t("Fit")}</Button>
      </div>
      <svg
        ref={svg}
        className="graph-canvas"
        style={{ height: given === "fill" ? "100%" : height }}
        viewBox={`${view.x} ${view.y} ${view.w} ${view.h}`}
        onPointerDown={(e) => down(e)}
        onPointerMove={move}
        onPointerUp={up}
        onPointerLeave={up}
        onPointerCancel={up}
        role="group"
        aria-label={label}
      >
        <defs>
          <marker id={marker} viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
            <path d="M 0 1 L 9 5 L 0 9 z" className="graph-arrow" />
          </marker>
        </defs>
        {edges.map((e, i) => {
          const way = ways[i];
          if (!way) return null;
          const touching = e.from === selected || e.to === selected || (over !== undefined && (e.from === over || e.to === over));
          const faded = e.faded || (selected !== undefined && near.size > 0 && !touching);
          return (
            <g key={i} className={faded ? "faded" : undefined}>
              <path
                d={way.d}
                className={`graph-edge${e.highlight ? " highlight" : touching ? " near" : ""}${e.locked ? " locked" : ""}`}
                markerEnd={e.arrow ? `url(#${marker})` : undefined}
              />
              {way.text ? (
                <text transform={`translate(${way.text.x} ${way.text.y}) scale(${scale})`} y={3.5} className="graph-edge-label" textAnchor="middle">{e.label}</text>
              ) : null}
            </g>
          );
        })}
        {nodes.map((n) => {
          const p = at(n.id);
          if (!p) return null;
          const faded = n.faded || (selected !== undefined && n.id !== selected && !near.has(n.id) && near.size > 0);
          const size = sizes.get(n.id)!;
          return (
            <g
              key={n.id}
              transform={`translate(${p.x} ${p.y}) scale(${scale})`}
              className={`graph-node${n.id === selected ? " selected" : ""}${faded ? " faded" : ""}${n.focus ? " focus" : ""}${n.quiet ? " quiet-node" : ""}${n.group ? " graph-pill" : ""}`}
              onPointerDown={(e) => down(e, n.id)}
              onPointerEnter={columns ? () => setOver(n.id) : undefined}
              onPointerLeave={columns ? () => setOver(undefined) : undefined}
              onDoubleClick={() => onOpen?.(n.id)}
              onKeyDown={(e) => key(e, n.id)}
              tabIndex={0}
              role="button"
              aria-label={n.sub ? `${n.label}, ${n.sub}` : n.label}
              aria-pressed={n.id === selected}
            >
              {n.card ? (
                <>
                  <rect x={-size.w} y={-size.h} width={size.w * 2} height={size.h * 2} rx={4} className="graph-card" />
                  {n.icon ? <n.icon x={-size.w + 12} y={-8} size={16} className="graph-card-icon" /> : <rect x={-size.w} y={-size.h} width={4} height={size.h * 2} rx={2} fill={n.quiet ? "var(--rule-2)" : colourOf(n.type)} />}
                  <text x={-size.w + (n.icon ? 38 : 14)} y={n.sub ? -3 : 4} className="graph-card-label">{n.label}</text>
                  {n.sub ? <text x={-size.w + (n.icon ? 38 : 14)} y={13} className="graph-card-sub">{n.sub}</text> : null}
                  {n.severity ? <circle cx={size.w - 9} cy={-size.h + 9} r={3.5} fill={SEVERITY[n.severity] ?? SEVERITY.low} /> : null}
                </>
              ) : n.group ? (
                <>
                  <rect x={-size.w} y={-size.h} width={size.w * 2} height={size.h * 2} rx={4} className="graph-pill-box" stroke={n.withheld ? "var(--rule-2)" : colourOf(n.type)} strokeDasharray={n.withheld ? "3 3" : undefined} />
                  {n.withheld ? null : <text x={-size.w + 10} y={4} className="graph-pill-plus">+</text>}
                  <text x={n.withheld ? 0 : 6} y={4} textAnchor="middle" className="graph-group-label">{n.label}</text>
                </>
              ) : (
                <>
                  {n.id === selected ? <circle r={18} className="graph-halo" /> : null}
                  {n.severity ? <circle r={13} fill="none" stroke={SEVERITY[n.severity] ?? SEVERITY.low} strokeWidth={2} /> : null}
                  <circle r={n.focus ? 10 : 9} fill={colourOf(n.type)} className="graph-dot" />
                  <text y={n.focus ? 26 : 24} textAnchor="middle" className="graph-label">{short(n.label)}</text>
                </>
              )}
            </g>
          );
        })}
      </svg>
    </div>
  );
}
