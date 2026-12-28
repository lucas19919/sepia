// The top of a page, a section, and an empty state, so every page starts and spaces the same way.

import type { ReactNode } from "react";

export function PageHead({ title, count, mark, meaning, actions }: { title: ReactNode; count?: ReactNode; mark?: ReactNode; meaning?: ReactNode; actions?: ReactNode }) {
  return (
    <>
      <header className="page-head">
        <h1>{title}</h1>
        {count === undefined ? null : <span className="page-count">{count}</span>}
        {mark}
        {actions ? <div className="btn-row">{actions}</div> : null}
      </header>
      {meaning ? <p className="page-note">{meaning}</p> : null}
    </>
  );
}

export function Section({ title, meaning, actions, children, className, id }: { title?: ReactNode; meaning?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string; id?: string }) {
  return (
    <section id={id} className={["ui-section", className ?? ""].filter(Boolean).join(" ")}>
      {title || actions || meaning ? (
        <div className="ui-section-head">
          <div className="ui-section-titles">
            {title ? <h2 className="section-title">{title}</h2> : null}
            {meaning ? <p className="ui-section-meaning">{meaning}</p> : null}
          </div>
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
