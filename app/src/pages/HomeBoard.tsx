// Home's board: tiles on four columns, small, medium or large. A tile is moved by dragging its head, or from its menu,
// which also resizes it and takes it off; Add puts it back. Where a person leaves their tiles is kept for them
// (`home_layout`). Until they change it, Sepia lays it out itself, and a tile that's new since joins at the end.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconArrowDown, IconArrowUp, IconDots, IconLayoutGrid, IconMinus, IconPlus, IconRotate } from "@tabler/icons-react";
import { tool } from "../api";
import { describe } from "../load";
import { k, t } from "../i18n";
import { Button, Menu, type MenuItem } from "../ui";

export type Size = "s" | "m" | "l";
export type Kept = { id: string; size: Size | "off" };
export type TileSpec = {
  id: string;
  name: string;
  /** Whether a person wrote its name, as a pinned chart's. */
  said?: boolean;
  size: Size;
  count?: string;
  end?: ReactNode;
  body: ReactNode;
  /** Whether its rows go to the tile's edges. */
  flush?: boolean;
  /** Whether it's on the board until the person says. */
  on?: boolean;
};

export const homeLayout = (): Promise<{ tiles: Kept[] | null }> => tool("home_layout", {});

const SIZES: [Size, string][] = [["s", k("Small")], ["m", k("Medium")], ["l", k("Large")]];
/** The board's columns, and how many columns and rows each size takes. */
const COLUMNS = 4;
const SHAPES: Record<Size, [number, number]> = { s: [1, 1], m: [2, 1], l: [2, 2] };

/** The tiles in the order kept, with those Sepia has since at the end. */
export function arranged(tiles: { id: string; size: Size; on?: boolean }[], kept: Kept[] | null): Kept[] {
  const here = (kept ?? []).filter((x) => tiles.some((tile) => tile.id === x.id));
  const fresh = tiles.filter((tile) => !here.some((x) => x.id === tile.id)).map((tile): Kept => ({ id: tile.id, size: tile.on === false ? "off" : tile.size }));
  return [...here, ...fresh];
}

/** How the last tile of Sepia's own layout fills what's left, so the board ends straight: two columns, two columns and
 * two rows, or the whole row. The tiles are placed as the grid places them, each in the first gap it fits. */
export function filling(sizes: Size[]): "row" | "wide" | "big" | undefined {
  const taken = new Set<number>();
  const place = (wide: number, tall: number) => {
    for (let at = 0; ; at++) {
      if ((at % COLUMNS) + wide > COLUMNS) continue;
      const cells = Array.from({ length: wide * tall }, (_, i) => at + (i % wide) + Math.floor(i / wide) * COLUMNS);
      if (cells.some((c) => taken.has(c))) continue;
      cells.forEach((c) => taken.add(c));
      return cells;
    }
  };
  const straight = () => taken.size === (Math.floor(Math.max(...taken) / COLUMNS) + 1) * COLUMNS;
  const last = sizes[sizes.length - 1];
  if (!last) return undefined;
  for (const s of sizes.slice(0, -1)) place(...SHAPES[s]);
  const ways: [undefined | "wide" | "big" | "row", [number, number]][] = [[undefined, SHAPES[last]], ["wide", [2, 1]], ["big", [2, 2]], ["row", [4, 1]]];
  for (const [name, shape] of ways) {
    const cells = place(...shape);
    if (straight()) return name;
    cells.forEach((c) => taken.delete(c));
  }
  return undefined;
}

export function HomeBoard({ title, count, tiles, kept, ready, problem }: { title: string; count: string; tiles: TileSpec[]; kept: Kept[] | null; ready: boolean; problem?: string }) {
  const [mine, setMine] = useState<Kept[] | null>(kept);
  const [dragged, setDragged] = useState<string>();
  const [failed, setFailed] = useState<string>();
  // The layout as a drag began, and the tile it last moved past, so a tile that lands under the pointer isn't moved back.
  const before = useRef<Kept[] | null>(null);
  const passed = useRef<string>(undefined);
  useEffect(() => setMine(kept), [kept]);

  const all = arranged(tiles, mine);
  const on = all.filter((x): x is { id: string; size: Size } => x.size !== "off");
  const off = all.filter((x) => x.size === "off");
  const keep = (next: Kept[] | null, was = mine) => {
    setMine(next);
    setFailed(undefined);
    // A tile that has nothing now, such as a list no longer pinned, keeps its place for when it does.
    const gone = (was ?? []).filter((x) => !tiles.some((tile) => tile.id === x.id));
    tool("home_layout", { tiles: next === null ? [] : [...next, ...gone].slice(0, 80) }).catch((error) => {
      setMine(was);
      setFailed(describe(error));
    });
  };
  const set = (id: string, size: Size | "off") => keep(all.map((x) => (x.id === id ? { ...x, size } : x)));
  const moved = (id: string, to: string): Kept[] => {
    const at = all.findIndex((x) => x.id === to);
    const rest = all.filter((x) => x.id !== id);
    return [...rest.slice(0, at), all.find((x) => x.id === id)!, ...rest.slice(at)];
  };
  const add = (id: string) => {
    const spec = tiles.find((tile) => tile.id === id)!;
    keep([...all.filter((x) => x.id !== id), { id, size: spec.size }]);
  };
  const addItems: MenuItem[] = [
    ...off.map((x): MenuItem => ({ label: tiles.find((tile) => tile.id === x.id)!.name, icon: <IconPlus size={16} aria-hidden="true" />, onSelect: () => add(x.id) })),
    ...(off.length && mine ? (["divider"] as MenuItem[]) : []),
    ...(mine ? [{ label: t("Reset layout"), icon: <IconRotate size={16} aria-hidden="true" />, onSelect: () => keep(null) } as MenuItem] : []),
  ];
  const fill = mine ? undefined : filling(on.map((x) => x.size));

  return (
    <>
      <div className="pv-head">
        <h1>{title}</h1>
        <span className="pv-count">{count}</span>
        <span className="pv-grow" />
        {addItems.length ? <Menu label={t("Tiles")} trigger={<Button variant="ghost" icon={<IconLayoutGrid size={16} aria-hidden="true" />}>{t("Tiles")}</Button>} items={addItems} /> : null}
      </div>
      {problem || failed ? <p className="problem" role="alert">{problem ?? failed}</p> : null}
      {!ready ? (
        <div className="hb" aria-label={t("Loading")}>
          {(["l", "l", "l", "l"] as Size[]).map((s, i) => <div key={i} className="hb-tile skeleton" data-size={s} />)}
        </div>
      ) : (
        <div className="hb" data-dragging={dragged ? "" : undefined}>
          {on.map((x, i) => {
            const tile = tiles.find((spec) => spec.id === x.id)!;
            const items: MenuItem[] = [
              ...SIZES.map(([size, words]): MenuItem => ({ label: t(words), disabled: x.size === size, onSelect: () => set(x.id, size) })),
              "divider",
              { label: t("Move earlier"), icon: <IconArrowUp size={16} aria-hidden="true" />, disabled: i === 0, onSelect: () => keep(moved(x.id, on[i - 1].id)) },
              { label: t("Move later"), icon: <IconArrowDown size={16} aria-hidden="true" />, disabled: i === on.length - 1, onSelect: () => keep(moved(x.id, on[i + 1].id)) },
              "divider",
              { label: t("Take off Home"), icon: <IconMinus size={16} aria-hidden="true" />, onSelect: () => set(x.id, "off") },
            ];
            return (
              <section
                key={x.id}
                className="hb-tile"
                data-tile={x.id}
                data-size={x.size}
                data-fill={i === on.length - 1 ? fill : undefined}
                data-dragged={dragged === x.id ? "" : undefined}
                aria-label={tile.name}
                onDragOver={(e) => {
                  if (!dragged) return;
                  e.preventDefault();
                  if (dragged === x.id || passed.current === x.id) return;
                  passed.current = x.id;
                  setMine(moved(dragged, x.id));
                }}
                onDrop={(e) => {
                  if (!dragged) return;
                  e.preventDefault();
                  setDragged(undefined);
                  if (mine && mine !== before.current) keep(mine, before.current);
                }}
              >
                <header
                  className="hb-head"
                  draggable
                  onDragStart={(e) => {
                    e.dataTransfer.effectAllowed = "move";
                    e.dataTransfer.setData("text/plain", tile.name);
                    const box = e.currentTarget.parentElement!;
                    const at = box.getBoundingClientRect();
                    e.dataTransfer.setDragImage(box, e.clientX - at.left, e.clientY - at.top);
                    before.current = mine;
                    passed.current = undefined;
                    setDragged(x.id);
                  }}
                  onDragEnd={(e) => {
                    setDragged(undefined);
                    // Let go outside the board, it goes back to where it was.
                    if (e.dataTransfer.dropEffect === "none") setMine(before.current);
                  }}
                >
                  <h2 data-said={tile.said ? "" : undefined}>{tile.name}</h2>
                  {tile.count ? <span className="hb-count">{tile.count}</span> : null}
                  <span className="hb-end">{tile.end}</span>
                  <Menu label={tile.name} trigger={<Button variant="ghost" className="hb-menu" icon={<IconDots size={16} />} label={t("Change {name}", { name: tile.name })} />} items={items} />
                </header>
                <div className={`hb-body${tile.flush ? " flush" : ""}`} data-scrolls>{tile.body}</div>
              </section>
            );
          })}
        </div>
      )}
    </>
  );
}
