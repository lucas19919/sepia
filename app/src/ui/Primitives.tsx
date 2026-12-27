// Core standardized UI primitives: Badge, Card, ListRow, KeyValue, Toolbar, Stat.
// Built strictly on system.css tokens so screens stop writing ad-hoc HTML and inline styles.

import { type ReactNode } from "react";
import { Link } from "../router";

type Tone = "neutral" | "brand" | "decide" | "alert" | "ok" | "agent";

/** Compact status/kind tag with semantic colour only. */
export function Badge({ tone = "neutral", className, children, ...rest }: {
  tone?: Tone;
  className?: string;
  children: ReactNode;
  "data-waiting"?: number;
  "aria-label"?: string;
}) {
  return (
    <span className={["tag", tone === "neutral" ? "" : tone, className ?? ""].filter(Boolean).join(" ")} {...rest}>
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
