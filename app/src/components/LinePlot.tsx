// The one line chart a board and an app's page draw: a scale, a line, and the point nearest the pointer with its value.
// Pressing a point opens its records. It's drawn at the width it has, so its words are the size they are elsewhere.

import { useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";

export type PlotPoint = { at: string; /** The point's place in time, in words. */ label: string; value: number; /** Its value as people read it. */ text: string; open?: () => void };
/** A second line, quieter, is what the first is compared with. */
export type PlotLine = { name?: string; points: PlotPoint[] };

const [HIGH, TOP, BOTTOM, END] = [176, 10, 26, 12];

/** A round step for a scale: 1, 2 or 5 times a power of ten. */
export function niceStep(range: number): number {
  const rough = Math.max(range / 4, 1e-9);
  const power = 10 ** Math.floor(Math.log10(rough));
  return [1, 2, 5, 10].map((m) => m * power).find((s) => s >= rough) ?? 10 * power;
}

export function LinePlot({ label, lines, scale }: { label: string; lines: PlotLine[]; /** A number on the scale, in words. */ scale: (v: number) => string }) {
  const box = useRef<HTMLDivElement>(null);
  const [wide, setWide] = useState(0);
  const [at, setAt] = useState<number>();
  useLayoutEffect(() => {
    const el = box.current!;
    const seen = new ResizeObserver(() => setWide(el.clientWidth));
    setWide(el.clientWidth);
    seen.observe(el);
    return () => seen.disconnect();
  }, []);

  const points = lines[0].points;
  const values = lines.flatMap((l) => l.points.map((p) => p.value));
  const [low, high] = [Math.min(0, ...values), Math.max(0, ...values)];
  const step = Math.max(niceStep(high - low || 1), values.every(Number.isInteger) ? 1 : 0);
  const [from, to] = [Math.floor(low / step) * step, Math.max(Math.ceil(high / step) * step, step)];
  const ticks = Array.from({ length: Math.round((to - from) / step) + 1 }, (_, i) => from + i * step);
  const start = Math.max(...ticks.map((v) => scale(v).length)) * 7 + 10;
  const x = (i: number) => start + (i / Math.max(1, points.length - 1)) * Math.max(0, wide - start - END);
  const y = (v: number) => TOP + (1 - (v - from) / (to - from)) * (HIGH - TOP - BOTTOM);
  const path = (ps: PlotPoint[]) => ps.map((p, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(p.value).toFixed(1)}`).join(" ");
  // As many names under it as stand clear of each other, and always the first.
  const room = Math.max(...points.map((p) => p.label.length)) * 7 + 16;
  const every = Math.max(1, Math.ceil((room * (points.length - 1)) / Math.max(1, wide - start - END)));

  const point = (e: PointerEvent) => {
    const px = e.clientX - box.current!.getBoundingClientRect().left;
    const near = Math.round(((px - start) / Math.max(1, wide - start - END)) * (points.length - 1));
    setAt(Math.max(0, Math.min(points.length - 1, near)));
  };
  const key = (e: KeyboardEvent) => {
    const by = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (!by) return;
    setAt((was) => Math.max(0, Math.min(points.length - 1, was === undefined ? (by > 0 ? 0 : points.length - 1) : was + by)));
    e.preventDefault();
  };
  const now = at === undefined ? undefined : points[at];
  return (
    <div ref={box} className="plot" data-opens={now?.open ? "" : undefined}>
      <button type="button" aria-label={label} onKeyDown={key} onPointerMove={point} onPointerDown={point} onPointerLeave={(e) => { if (e.pointerType === "mouse") setAt(undefined); }} onBlur={() => setAt(undefined)} onClick={() => now?.open?.()}>
        <svg className="chart" width={wide} height={HIGH} aria-hidden="true">
          {ticks.map((v) => (
            <g key={v}>
              <line className="grid" x1={start} y1={y(v)} x2={Math.max(start, wide - END)} y2={y(v)} />
              <text x={start - 8} y={y(v) + 4} textAnchor="end">{scale(v)}</text>
            </g>
          ))}
          {points.map((p, i) => (i % every === 0 ? <text key={p.at} x={x(i)} y={HIGH - 6} textAnchor={i === 0 ? "start" : x(i) + room / 2 > wide ? "end" : "middle"}>{p.label}</text> : null))}
          {lines.slice(1).map((l) => <path key={l.name ?? "second"} className="line" d={path(l.points)} />)}
          <path className="line on" d={path(points)} />
          {at === undefined ? null : (
            <>
              <line className="grid at" x1={x(at)} y1={TOP} x2={x(at)} y2={HIGH - BOTTOM} />
              {lines.map((l, i) => (l.points[at] ? <circle key={l.name ?? "value"} className={i ? "pt" : "pt on"} cx={x(at)} cy={y(l.points[at].value)} r={4} /> : null))}
            </>
          )}
        </svg>
      </button>
      {at === undefined || !now ? null : (
        <output className="plot-at" style={x(at) > wide / 2 ? { right: wide - x(at) + 10 } : { left: x(at) + 10 }}>
          <span className="meta">{now.label}</span>
          {lines.map((l, i) => (l.points[at] ? <span key={l.name ?? "value"} className={i ? "soft" : "strong"}>{l.name ? `${l.name} ` : ""}{l.points[at].text}</span> : null))}
        </output>
      )}
    </div>
  );
}
