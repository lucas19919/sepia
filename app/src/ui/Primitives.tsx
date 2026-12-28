// The smallest shared parts: a tag, a button that reads as a link, an empty line, and what went wrong.

import type { ButtonHTMLAttributes, HTMLAttributes } from "react";

type Tone = "neutral" | "brand" | "decide" | "alert" | "ok" | "agent";

/** Says what something is or how it stands, coloured only when a person must decide or something's wrong. */
export function Badge({ tone = "neutral", className, ...rest }: HTMLAttributes<HTMLSpanElement> & { tone?: Tone } & Record<`data-${string}`, string | undefined>) {
  return <span className={["tag", tone === "neutral" ? "" : tone, className].filter(Boolean).join(" ")} {...rest} />;
}

/** A button within a line of text, which reads as a link does. */
export function LinkButton({ className, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & Record<`data-${string}`, unknown>) {
  return <button type="button" className={className ? `link ${className}` : "link"} {...rest} />;
}

/** The line where a short list would be, when there's nothing in it. A whole page's is `EmptyState`. */
export function None({ className, ...rest }: HTMLAttributes<HTMLParagraphElement>) {
  return <p className={className ? `nothing ${className}` : "nothing"} {...rest} />;
}

/** What went wrong, read out as it appears, or nothing while nothing did. `inline` sits within a line of text. */
export function Problem({ inline, className, children, ...rest }: HTMLAttributes<HTMLElement> & { inline?: boolean }) {
  if (!children) return null;
  const As = inline ? "span" : "p";
  return <As className={className ? `problem ${className}` : "problem"} role="alert" {...rest}>{children}</As>;
}
