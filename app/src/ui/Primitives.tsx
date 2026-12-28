// A small tag that says what something is or how it stands, coloured only when a person must decide or something's wrong.

import type { ReactNode } from "react";

type Tone = "neutral" | "brand" | "decide" | "alert" | "ok" | "agent";

export function Badge({ tone = "neutral", children }: { tone?: Tone; children: ReactNode }) {
  return <span className={tone === "neutral" ? "tag" : `tag ${tone}`}>{children}</span>;
}
