// Something that's connected or can be: a source, a provider, a channel, an app, a system. A board of them is a `.bento`:
// what's in use is a wide tile, with how it is and a line about it, and what can still be added is a small one, its mark
// and its name.

import type { ReactNode } from "react";

/** How a tile's thing is, at its top. `as` is well unless something's wrong, waits for a person, or is only said. */
export type TileState = { text: ReactNode; as?: "alert" | "decide" | "quiet" };

type Data = { [name: `data-${string}`]: string | undefined };

export function Tile({ mark, name, label, sub, state, size, add, onOpen, title, ...data }: Data & {
  mark: ReactNode;
  name: string;
  /** What pressing it does, where that's more than its name. */
  label?: string;
  sub?: ReactNode;
  state?: TileState;
  size?: "wide" | "big";
  /** The last of a board, for what's not on it. */
  add?: boolean;
  /** Left out where there's nothing to open. */
  onOpen?: () => void;
  title?: string;
}) {
  const inside = (
    <>
      {mark}
      {state ? <span className={`bento-on${state.as ? ` ${state.as}` : ""}`}>{state.text}</span> : null}
      <span className="bento-text">
        <span className="bento-name">{name}</span>
        {sub ? <span className="bento-sub">{sub}</span> : null}
      </span>
    </>
  );
  const className = ["bento-tile", size ?? "", add ? "add" : "", onOpen ? "" : "still"].filter(Boolean).join(" ");
  if (!onOpen) return <div className={className} title={title} {...data}>{inside}</div>;
  return <button type="button" className={className} aria-label={label ?? name} title={title} onClick={onOpen} {...data}>{inside}</button>;
}
