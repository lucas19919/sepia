// Core standardized UI primitives: Badge, Card, ListRow, KeyValue, Toolbar, SplitPane, Stat.
// Built strictly on system.css tokens so screens stop writing ad-hoc HTML and inline styles.

import { Fragment, type ReactNode } from "react";
import { Link } from "../router";

export type Tone = "neutral" | "brand" | "decide" | "alert" | "ok" | "agent";

/** Compact status/kind tag with semantic colour only. */
export function Badge({ tone = "neutral", className, children, ...rest }: {
  tone?: Tone;
  className?: string;
  children: ReactNode;
  "data-waiting"?: number;
  "aria-label"?: string;
}) {
  return (
    <span className={["ui-badge", tone === "neutral" ? "" : `tone-${tone}`, className ?? ""].filter(Boolean).join(" ")} {...rest}>
      {children}
    </span>
  );
}

/** Quiet bordered surface for a real object or list of rows. */
export function Card({ rows, padded = !rows, className, children, label }: {
  rows?: boolean;
  padded?: boolean;
  className?: string;
  children: ReactNode;
  label?: string;
}) {
  return (
    <div
      className={["card", rows ? "rows" : "", padded ? "ui-card-pad" : "", className ?? ""].filter(Boolean).join(" ")}
      aria-label={label}
      role={rows ? "list" : undefined}
    >
      {children}
    </div>
  );
}

/** One hairline row inside a Card(rows): static, link, or button. */
export function ListRow({ icon, title, sub, end, active, href, onClick, className, data }: {
  icon?: ReactNode;
  title: ReactNode;
  sub?: ReactNode;
  end?: ReactNode;
  active?: boolean;
  href?: string;
  onClick?: () => void;
  className?: string;
  data?: Record<string, string | undefined>;
}) {
  const cls = ["row", active ? "on" : "", className ?? ""].filter(Boolean).join(" ");
  const inner = (
    <>
      {icon ? <span className="ui-row-icon" aria-hidden="true">{icon}</span> : null}
      <div className="grow min-w-0">
        <div className="row-title">{title}</div>
        {sub ? <div className="row-sub">{sub}</div> : null}
      </div>
      {end ? <div className="ui-row-end">{end}</div> : null}
    </>
  );
  if (href) {
    return <Link href={href} className={cls} aria-current={active ? "true" : undefined} {...data}>{inner}</Link>;
  }
  if (onClick) {
    return <button type="button" className={cls} onClick={onClick} aria-current={active ? "true" : undefined} {...data}>{inner}</button>;
  }
  return <div className={cls} role="listitem" {...data}>{inner}</div>;
}

/** Hairline label/value pairs replacing repetitive <dl className="pairs"> markup. */
export function KeyValue({ items, className }: {
  items: ({ label: ReactNode; value: ReactNode; data?: Record<string, string | undefined> } | null | undefined | false)[];
  className?: string;
}) {
  const visible = items.filter((x): x is { label: ReactNode; value: ReactNode; data?: Record<string, string | undefined> } => Boolean(x));
  if (visible.length === 0) return null;
  return (
    <dl className={["pairs", className ?? ""].filter(Boolean).join(" ")}>
      {visible.map((item, i) => (
        <Fragment key={i}>
          <dt>{item.label}</dt>
          <dd {...item.data}>{item.value}</dd>
        </Fragment>
      ))}
    </dl>
  );
}

/** Single-row toolbar aligning primary controls left and secondary actions right. */
export function Toolbar({ left, right, className }: { left?: ReactNode; right?: ReactNode; className?: string }) {
  return (
    <div className={["ui-toolbar", className ?? ""].filter(Boolean).join(" ")}>
      {left ? <div className="ui-toolbar-group">{left}</div> : null}
      {right ? <div className="ui-toolbar-group ui-toolbar-end">{right}</div> : null}
    </div>
  );
}

/** Standardized two-pane workspace (shared top bar + scrollable left rail + detail workspace). */
export function SplitPane({ top, rail, railLabel, detail, detailLabel, className, loaded }: {
  top?: ReactNode;
  rail: ReactNode;
  railLabel: string;
  detail: ReactNode;
  detailLabel: string;
  className?: string;
  loaded?: boolean;
}) {
  return (
    <div className={["ui-split-wrap", className ?? ""].filter(Boolean).join(" ")} data-loaded={loaded ? "" : undefined}>
      {top ? <header className="ui-split-top">{top}</header> : null}
      <div className="split ui-split-body">
        <section className="queue" aria-label={railLabel}>{rail}</section>
        <section className="detail" aria-label={detailLabel}>{detail}</section>
      </div>
    </div>
  );
}

/** Compact figure block: label above tabular value with optional note. */
export function Stat({ label, value, note, tone }: { label: ReactNode; value: ReactNode; note?: ReactNode; tone?: "ok" | "alert" }) {
  return (
    <div className="ui-stat">
      <span className="figure-label">{label}</span>
      <span className={["figure-value num", tone === "ok" ? "ok" : tone === "alert" ? "bad" : ""].filter(Boolean).join(" ")}>{value}</span>
      {note ? <span className="meta">{note}</span> : null}
    </div>
  );
}
