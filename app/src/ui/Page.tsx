// The top of a page, a section, and an empty state, so every page starts and spaces the same way.

import type { ReactNode } from "react";

export function PageHead({ eyebrow, title, meaning, actions }: { eyebrow?: ReactNode; title: ReactNode; meaning?: ReactNode; actions?: ReactNode }) {
  return (
    <header className="ui-page-head">
      {eyebrow ? <div className="eyebrow">{eyebrow}</div> : null}
      <div className="ui-page-title-row">
        <h1 className="title">{title}</h1>
        {actions ? <div className="ui-actions">{actions}</div> : null}
      </div>
      {meaning ? <p className="meaning">{meaning}</p> : null}
    </header>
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
          {actions ? <div className="ui-actions">{actions}</div> : null}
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
      {action ? <div className="ui-empty-action">{action}</div> : null}
    </div>
  );
}
