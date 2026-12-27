// What a record's page and its side sheet are made of: a card with its name on its first line, the row that shows more
// of one, a line about the record's state, and how much of it is withheld from the reader.

import type { ReactNode } from "react";
import { IconLock } from "@tabler/icons-react";
import { formatNumber } from "../format";
import { t } from "../i18n";

/** One part of a record's page: a card whose first line has its name, how many it holds and what can be done to it. */
export function Block({ title, count, end, className, children, ...rest }: {
  title: string;
  count?: number;
  end?: ReactNode;
  className?: string;
  children?: ReactNode;
  [data: `data-${string}`]: string | number | boolean | undefined;
}) {
  return (
    <section className={["card block", className].filter(Boolean).join(" ")} aria-label={title} {...rest}>
      <div className="block-head">
        <h2 className="block-title">{title}</h2>
        {count ? <span className="count">{formatNumber(count)}</span> : null}
        <span className="grow" />
        {end}
      </div>
      {children}
    </section>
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
      {state.quarantined ? <Notice wrong>{t("Latest update failed validation. Showing last valid values.")}</Notice> : null}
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
