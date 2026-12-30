// What Sepia looks like before someone is in it: signing in, an invite, and the first setup. The ground is the frame's
// own, with Sepia's mark and one large title on it, and under them one card, a step lighter, that holds the answer.

import type { CSSProperties, ReactNode, SyntheticEvent } from "react";
import { IconCheck } from "@tabler/icons-react";
import { ARMS, BODY, Wordmark } from "./Shell";

/** `corner` stands top right, `line` is said under the title, and `centered` is for one card that's the whole page. */
export function Front({ step, corner, mark, title, line, centered, children }: {
  step?: string;
  corner?: ReactNode;
  mark?: MarkState;
  title?: string;
  line?: ReactNode;
  centered?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={`front${centered ? " centered" : ""}`} data-step={step}>
      <header className="front-top on-frame">
        <Wordmark height={24} />
        <span className="push">{corner}</span>
      </header>
      <main className="front-main" aria-live="polite" data-scrolls="">
        <div className="front-head on-frame">
          <BrandMark state={mark} />
          {title ? <h1 key={title}>{title}</h1> : null}
          {line}
        </div>
        {children}
      </main>
    </div>
  );
}

/** The card as a form: what's typed, and one button that's as wide and as tall as the fields. */
export function FrontForm({ label, button, onSubmit, children }: { label: string; button: ReactNode; onSubmit: (event: SyntheticEvent) => void; children: ReactNode }) {
  return (
    <form className="front-card lg" onSubmit={onSubmit} aria-label={label}>
      <div className="front-body ui-form">{children}</div>
      <div className="front-foot">{button}</div>
    </form>
  );
}

type MarkState = "drawn" | "working" | "done";

/** Sepia's mark, large: drawn in as it first shows, turning while Sepia builds, and with a tick and a ring of light once
 * it's done. */
function BrandMark({ state = "drawn" }: { state?: MarkState }) {
  const arms = ARMS.split("M").filter(Boolean).map((a) => `M${a.trim()}`);
  return (
    <span className={`front-mark ${state}`} data-mark={state} aria-hidden="true">
      <span className="front-orbit" />
      <svg viewBox="10 0 44 64" width={38.5} height={56} data-drawing="">
        <path className="body" fill="currentColor" fillRule="evenodd" d={BODY} />
        {arms.map((d, n) => (
          <path key={d} className="arm" fill="none" stroke="currentColor" strokeWidth="4.4" strokeLinecap="round" pathLength={1} d={d} style={{ "--n": n } as CSSProperties} />
        ))}
      </svg>
      {state === "done" ? <span className="front-done"><IconCheck size={14} /></span> : null}
    </span>
  );
}
