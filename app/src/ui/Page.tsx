// The top of a page, a section, and an empty state, so every page starts and spaces the same way.

import type { ReactNode } from "react";
import { BackButton } from "./Back";

/** `back` is off where only a panel opened beside the page: the panel has its own way out, and the name stays put. */
export function PageHead({ title, count, mark, meaning, actions, back = true }: { title: ReactNode; back?: boolean; count?: ReactNode; mark?: ReactNode; meaning?: ReactNode; actions?: ReactNode }) {
  return (
    <>
      <header className="page-head">
        {back ? <BackButton /> : null}
        <h1>{title}</h1>
        {count === undefined ? null : <span className="page-count">{count}</span>}
        {mark}
        {actions ? <div className="btn-row">{actions}</div> : null}
      </header>
      {meaning ? <p className="page-note">{meaning}</p> : null}
    </>
  );
}

export function Section({ title, actions, children, className }: { title?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <section className={["ui-section", className ?? ""].filter(Boolean).join(" ")}>
      {title || actions ? (
        <div className="ui-section-head">
          {title ? <h2 className="section-title">{title}</h2> : null}
          {actions ? <div className="btn-row">{actions}</div> : null}
        </div>
      ) : null}
      {children}
    </section>
  );
}

/** Nothing here yet, and what to do about it. */
export function EmptyState({ icon, children, action, ...data }: { icon?: ReactNode; children: ReactNode; action?: ReactNode; "data-empty-table"?: string }) {
  return (
    <div className="card ui-empty" {...data}>
      {icon ? <div className="ui-empty-mark" aria-hidden="true">{icon}</div> : null}
      <p className="ui-empty-text">{children}</p>
      {action ? <div>{action}</div> : null}
    </div>
  );
}

/** The whole page when there's nothing at its address, or nothing the person may open: what it is, and why. */
export function NoPage({ title, children, action, ...data }: { title: ReactNode; children: ReactNode; action?: ReactNode; "data-dossier-missing"?: string }) {
  return (
    <div className="page" {...data}>
      <PageHead title={title} />
      <EmptyState action={action}>{children}</EmptyState>
    </div>
  );
}
