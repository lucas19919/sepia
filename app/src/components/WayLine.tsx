// One line of a space's front, as Explore's and Ontology's types and Decisions' groups are: what it leads to, the signals open in it,
// each of which leads to just those, and a figure. The whole line opens it.

import type { ReactNode } from "react";
import { formatNumber, label, lower } from "../format";
import { Link } from "../router";

/** From the gravest. */
export const SEVERITIES = ["high", "medium", "low"];
const TONES: Record<string, string> = { high: " alert", medium: " decide" };
/** How many signals a line names. */
const MOST_SIGNALS = 4;
const NONE: WaySignal[] = [];

/** `words` says what it counts where that isn't a signal, such as a type's rules. */
export type WaySignal = { rule: string; count: number; words?: string; severity?: string | null; meaning?: string; href: string };

export function WayLine({ icon, href, name, said, title, sub, note, signals = NONE, tag, end, ...data }: {
  icon: ReactNode;
  /** Nothing where the reader may not open it. */
  href?: string;
  name: string;
  /** Whether its name is somebody's own words. */
  said?: boolean;
  title?: string;
  sub?: ReactNode;
  /** What it means, in the line itself, and under its name on a phone. */
  note?: string;
  signals?: WaySignal[];
  /** What else is worth knowing before it's opened. */
  tag?: ReactNode;
  end?: ReactNode;
} & Record<`data-${string}`, string>) {
  return (
    <div className="way-line" {...data}>
      {icon}
      <span className="way-what">
        {href ? <Link href={href} title={title} data-said={said ? true : undefined}>{name}</Link> : <span>{name}</span>}
        {sub ? <span>{sub}</span> : null}
      </span>
      {note === undefined ? null : <span className="way-note" title={note} data-said>{note}</span>}
      {signals.length || tag ? (
        <span className="way-signals">
          {signals.slice(0, MOST_SIGNALS).map((s) => (
            <Link key={s.rule} className={`tag${TONES[s.severity ?? "low"] ?? ""}`} href={s.href} title={s.meaning}>
              <b className="num">{formatNumber(s.count)}</b> {s.words ?? <span data-said>{lower(label(s.rule))}</span>}
            </Link>
          ))}
          {href && signals.length > MOST_SIGNALS ? <Link className="tag" href={href}>+{signals.length - MOST_SIGNALS}</Link> : null}
          {tag}
        </span>
      ) : null}
      <span className="way-end num">{end}</span>
    </div>
  );
}
