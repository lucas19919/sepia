// What the page of one thing is made of, whether that's a record, a type, a person or the firm: its frame, a card with
// its name on its first line or with tabs there, a line of what's known, the row that shows more of a card, a line about
// the record's state, and how much of it is withheld from the reader.

import type { ReactNode } from "react";
import { IconLock } from "@tabler/icons-react";
import { formatNumber } from "../format";
import { t } from "../i18n";
import { Link } from "../router";
import { BackButton, Button } from "../ui";

type Data = { [data: `data-${string}`]: string | number | boolean | undefined };

/** The page of one thing: its name and what can be done with it, what needs someone, then its main cards beside what's
 * known about it. On a wide window it ends where the window does, and its cards scroll. */
export function RecordFrame({ inside, title, tags, sub, moves, above, main, side, children, ...rest }: {
  /** The list it's in, when its address doesn't say. */
  inside?: string;
  /** Its name, or the heading that says it. */
  title: ReactNode;
  tags?: ReactNode;
  /** What it is, under its name. */
  sub?: ReactNode;
  moves?: ReactNode;
  /** What needs someone, and its main numbers, over the full width. */
  above?: ReactNode;
  main: ReactNode;
  side?: ReactNode;
  /** The dialogs it opens. */
  children?: ReactNode;
} & Data) {
  return (
    <div className="page record-page" {...rest}>
      <header className="record-head">
        <BackButton inside={inside} />
        <div className="record-who">
          <div className="record-line">
            {typeof title === "string" ? <h1 className="h1">{title}</h1> : title}
            {tags}
          </div>
          {sub ? <p className="meta record-sub">{sub}</p> : null}
        </div>
        <div className="record-moves">{moves}</div>
      </header>
      <div className="record">
        {above}
        <div className="record-grid">
          <div className="record-main">{main}</div>
          {side ? <aside className="record-side">{side}</aside> : null}
        </div>
      </div>
      {children}
    </div>
  );
}

export type CardTab = { id: string; name: ReactNode; count?: number; /** What it means, on hover. */ meaning?: string; className?: string } & Data;

/** The main card of a page: a tab for each thing it can show, on its first line, and the open one's content, which
 * scrolls inside it. */
export function TabCard({ label, tabs, at, onPick, children, ...rest }: { label: string; tabs: CardTab[]; at: string; onPick: (id: string) => void; children: ReactNode } & Data) {
  return (
    <section className="card block record-related" aria-label={label} {...rest}>
      <div className="block-head record-tabs" role="tablist" aria-label={label}>
        {tabs.map(({ id, name, count, meaning, className, ...data }) => (
          <button key={id} type="button" role="tab" aria-selected={id === at} className={["record-tab", className].filter(Boolean).join(" ")} title={meaning} onClick={() => onPick(id)} {...data}>
            {name} {count === undefined ? null : <span className="count">{formatNumber(count)}</span>}
          </button>
        ))}
      </div>
      {children}
    </section>
  );
}

/** One line of what's known: its name and its value, which leads somewhere when it's given where. */
export function FactLine({ name, href, children, ...rest }: { name: ReactNode; href?: string; children: ReactNode } & Data) {
  const line = <><span className="fact-name">{name}</span><span className="fact-value">{children}</span></>;
  return href ? <Link className="fact" href={href} {...rest}>{line}</Link> : <div className="fact" {...rest}>{line}</div>;
}

/** One part of a record's page: a card whose first line has its name, how many it holds and what can be done to it. */
export function Block({ title, count, end, className, children, ...rest }: {
  title: string;
  count?: number;
  end?: ReactNode;
  className?: string;
  children?: ReactNode;
} & Data) {
  return (
    <section className={["card block", className].filter(Boolean).join(" ")} aria-label={title} {...rest}>
      <div className="block-head">
        <h2 className="h3">{title}</h2>
        {count ? <span className="count">{formatNumber(count)}</span> : null}
        <span className="grow" />
        {end}
      </div>
      {children}
    </section>
  );
}

/** What a card says when it holds nothing. */
export const Blank = ({ children }: { children: ReactNode }) => <p className="meta block-foot">{children}</p>;

/** A card of what's set. Edit puts its form where its lines were, and Cancel puts them back. */
export function EditBlock({ title, filled = true, open, onOpen, form, children, ...rest }: {
  title: string;
  /** Whether anything is set yet. */
  filled?: boolean;
  open: boolean;
  onOpen: (open: boolean) => void;
  form: ReactNode;
  /** Its lines. */
  children?: ReactNode;
} & Data) {
  return (
    <Block title={title} end={<Button variant="ghost" onClick={() => onOpen(!open)}>{open ? t("Cancel") : filled ? t("Edit") : t("Add")}</Button>} {...rest}>
      {open ? <div className="block-form" data-editing="">{form}</div> : filled ? children : <Blank>{t("Not filled in")}</Blank>}
    </Block>
  );
}

/** The last row of a card that holds more than it shows. */
export function More({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return <button type="button" className="block-more" onClick={onClick}>{children}</button>;
}

/** One line about the record as a whole: grey, or red when something is wrong. */
export function Notice({ wrong, end, children, ...rest }: { wrong?: boolean; end?: ReactNode; children: ReactNode; [data: `data-${string}`]: string | number | boolean | undefined }) {
  return (
    <div className="row" {...rest}>
      <span className={wrong ? "severity high" : "severity"} aria-hidden="true" />
      <span className="grow">{children}</span>
      {end}
    </div>
  );
}

/** The record's state, when it's not simply current: gone from its source, or its latest update refused. */
export function RecordNotices({ state }: { state: { source_missing: boolean; quarantined: boolean } }) {
  return (
    <>
      {state.source_missing ? <Notice wrong>{t("Removed from source. Showing last known values.")}</Notice> : null}
      {state.quarantined ? <Notice wrong>{t("The latest update didn't fit. These are the last values that did.")}</Notice> : null}
    </>
  );
}

/** A line saying what's withheld, behind a lock. */
export function Withheld({ className, children }: { className: string; children: ReactNode }) {
  return (
    <p className={`meta ${className}`}>
      <IconLock size={13} aria-hidden="true" />
      {children}
    </p>
  );
}
