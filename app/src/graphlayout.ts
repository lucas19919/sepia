// Where a graph's nodes sit. Linked nodes pull together, every pair pushes apart, and everything drifts to the middle.
// It's plain force layout, run for a fixed number of steps whenever the nodes change, which is quick enough for the
// few hundred nodes a person can read at once.

export type Pos = { x: number; y: number; vx: number; vy: number; pinned?: boolean };

const SPRING = 90;
const PUSH = 2600;
const PULL = 0.03;
const GRAVITY = 0.012;
const DAMPING = 0.82;

/** Moves `positions` towards rest. New nodes start next to a neighbour that has a place, or near the middle. */
export function settle(
  ids: string[],
  edges: [string, string][],
  positions: Map<string, Pos>,
  steps = 260,
  /** How much room each node needs around its centre, for nodes bigger than a dot. */
  room?: Map<string, number>,
  spring = SPRING,
): void {
  const neighbours = new Map<string, string[]>();
  for (const [a, b] of edges) {
    neighbours.set(a, [...(neighbours.get(a) ?? []), b]);
    neighbours.set(b, [...(neighbours.get(b) ?? []), a]);
  }
  for (const id of ids) {
    if (positions.has(id)) continue;
    const placed = (neighbours.get(id) ?? []).map((n) => positions.get(n)).find(Boolean);
    const angle = Math.random() * Math.PI * 2;
    const at = placed ?? { x: 0, y: 0 };
    positions.set(id, { x: at.x + Math.cos(angle) * spring * 0.7, y: at.y + Math.sin(angle) * spring * 0.7, vx: 0, vy: 0 });
  }
  for (const id of [...positions.keys()]) {
    if (!ids.includes(id)) positions.delete(id);
  }
  const nodes = ids.map((id) => positions.get(id)!);
  const index = new Map(ids.map((id, i) => [id, i]));
  for (let step = 0; step < steps; step++) {
    const cooling = 1 - step / steps;
    for (let i = 0; i < nodes.length; i++) {
      for (let j = i + 1; j < nodes.length; j++) {
        const a = nodes[i];
        const b = nodes[j];
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        let d2 = dx * dx + dy * dy;
        if (d2 < 0.01) {
          dx = Math.random() - 0.5;
          dy = Math.random() - 0.5;
          d2 = 0.5;
        }
        const d = Math.sqrt(d2);
        // Nodes that need room push hard once they'd overlap.
        const need = room ? (room.get(ids[i]) ?? 0) + (room.get(ids[j]) ?? 0) + 24 : 0;
        const force = PUSH / d2 + (d < need ? (need - d) * 0.5 : 0);
        a.vx += (dx / d) * force;
        a.vy += (dy / d) * force;
        b.vx -= (dx / d) * force;
        b.vy -= (dy / d) * force;
      }
    }
    for (const [from, to] of edges) {
      const a = nodes[index.get(from) ?? -1];
      const b = nodes[index.get(to) ?? -1];
      if (!a || !b) continue;
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const d = Math.sqrt(dx * dx + dy * dy) || 1;
      const force = (d - spring) * PULL;
      a.vx += (dx / d) * force;
      a.vy += (dy / d) * force;
      b.vx -= (dx / d) * force;
      b.vy -= (dy / d) * force;
    }
    for (const n of nodes) {
      if (n.pinned) {
        n.vx = 0;
        n.vy = 0;
        continue;
      }
      n.vx = (n.vx - n.x * GRAVITY) * DAMPING;
      n.vy = (n.vy - n.y * GRAVITY) * DAMPING;
      const speed = Math.sqrt(n.vx * n.vx + n.vy * n.vy);
      const most = 30 * cooling + 1;
      if (speed > most) {
        n.vx = (n.vx / speed) * most;
        n.vy = (n.vy / speed) * most;
      }
      n.x += n.vx;
      n.y += n.vy;
    }
  }
}

/** The box around every node, with room for labels. */
export function bounds(positions: Iterable<Pos>, pad = 70): { x: number; y: number; w: number; h: number } {
  let [minX, minY, maxX, maxY] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const p of positions) {
    minX = Math.min(minX, p.x);
    minY = Math.min(minY, p.y);
    maxX = Math.max(maxX, p.x);
    maxY = Math.max(maxY, p.y);
  }
  if (!Number.isFinite(minX)) return { x: -200, y: -150, w: 400, h: 300 };
  return { x: minX - pad, y: minY - pad, w: maxX - minX + pad * 2, h: maxY - minY + pad * 2 };
}

/** Places nodes in rows: each sits one below the lowest it points at, so every arrow points up, and near the middle of
 * its neighbours. */
export function layered(
  ids: string[],
  arrows: [string, string][],
  others: [string, string][],
  widths: Map<string, number>,
  gapX = 64,
  gapY = 112,
): Map<string, { x: number; y: number }> {
  const out = new Map<string, string[]>();
  for (const [from, to] of arrows) if (from !== to) out.set(from, [...(out.get(from) ?? []), to]);
  const rank = new Map<string, number>();
  const visiting = new Set<string>();
  const rankOf = (id: string): number => {
    const known = rank.get(id);
    if (known !== undefined) return known;
    // A cycle is cut where it closes.
    if (visiting.has(id)) return -1;
    visiting.add(id);
    const below = (out.get(id) ?? []).map(rankOf).filter((r) => r >= 0);
    visiting.delete(id);
    const r = below.length ? Math.max(...below) + 1 : 0;
    rank.set(id, r);
    return r;
  };
  ids.forEach(rankOf);

  const rows: string[][] = [];
  for (const id of ids) (rows[rank.get(id) ?? 0] ??= []).push(id);
  const near = new Map<string, string[]>();
  for (const [a, b] of [...arrows, ...others]) {
    near.set(a, [...(near.get(a) ?? []), b]);
    near.set(b, [...(near.get(b) ?? []), a]);
  }
  const place = () => {
    const x = new Map<string, number>();
    for (const row of rows) {
      if (!row) continue;
      const total = row.reduce((n, id) => n + (widths.get(id) ?? 80), 0) + gapX * (row.length - 1);
      let at = -total / 2;
      for (const id of row) {
        const w = widths.get(id) ?? 80;
        x.set(id, at + w / 2);
        at += w + gapX;
      }
    }
    return x;
  };
  // Sweeps down and up, ordering each row by where its neighbours are.
  for (let sweep = 0; sweep < 6; sweep++) {
    const x = place();
    const order = sweep % 2 === 0 ? rows.keys() : [...rows.keys()].reverse();
    for (const r of order) {
      const row = rows[r];
      if (!row) continue;
      const centre = (id: string) => {
        const xs = (near.get(id) ?? []).filter((n) => rank.get(n) !== r).map((n) => x.get(n) ?? 0);
        return xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : (x.get(id) ?? 0);
      };
      row.sort((a, b) => centre(a) - centre(b));
    }
  }
  const x = place();
  return new Map(ids.map((id) => [id, { x: x.get(id) ?? 0, y: (rank.get(id) ?? 0) * gapY }]));
}

/** How many times bigger boxes can be drawn where they sit before two of them touch, and never less than once. `w` and
 * `h` are half a box. */
export function roomToGrow(boxes: { x: number; y: number; w: number; h: number }[], gap = 4): number {
  let most = Infinity;
  for (const [i, a] of boxes.entries()) {
    for (const b of boxes.slice(i + 1)) {
      most = Math.min(most, Math.max(Math.abs(a.x - b.x) / (a.w + b.w + gap), Math.abs(a.y - b.y) / (a.h + b.h + gap)));
    }
  }
  return Math.max(1, most);
}
