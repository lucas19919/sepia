// The four spaces, each answering one question, and where every screen lives among them. A person's role decides which
// the rail shows, through /api/me. That's navigation only: a space's address still opens for anyone, and the guard
// decides what it shows them. Each label is English, shown through `t()`.

import { k } from "./i18n";

/** Sepia's own types that belonged to a space taken out (2026-12-20): their records stay, with nowhere to list them. */
export const RETIRED_TYPES = ["Board", "Investigation"];

export type SpaceId = "home" | "decisions" | "explore" | "build";

export const SPACES: { id: SpaceId; label: string; href: string }[] = [
  { id: "home", label: k("Home"), href: "/" },
  { id: "decisions", label: k("Decisions"), href: "/decisions" },
  { id: "explore", label: k("Explore"), href: "/explore" },
  { id: "build", label: k("Build"), href: "/build" },
];

/** The space a screen's address belongs to, or none for Settings. */
export function spaceOf(path: string): SpaceId | undefined {
  const first = path.split("/").filter(Boolean)[0];
  if (first === undefined) return "home";
  return SPACES.find((s) => s.id === first)?.id;
}

/** Where an address from before the four spaces lives now, with its query kept, or nothing if it hasn't moved. */
export function movedTo(path: string, search = ""): string | undefined {
  const parts = path.split("/").filter(Boolean);
  // The path's parts are still as the address wrote them, so they're kept as they are, not encoded again.
  const rest = (from: number) => parts.slice(from).join("/");
  const at = (base: string, from: number) => `${base}${parts.length > from ? `/${rest(from)}` : ""}${search}`;
  switch (parts[0]) {
    case "inbox":
      return at("/decisions", 1);
    case "flags":
      return at("/decisions/signals", 1);
    case "record":
      return at("/explore", 1);
    // Investigate and Dashboards were taken out (2026-12-20): a case's or a board's address goes to the space that
    // holds what it was about, without its query, which named things only they read.
    case "graph":
    case "investigate":
      return "/explore";
    case "dashboards":
    case "analyse":
      return "/";
    case "agents":
      return at("/build/agents", 1);
    // The systems Sepia runs moved from Sources to a tab of their own: mail's page, and storage's tile on Connect.
    case "build":
      if (parts[1] === "sources" && parts[2] === "mail") return at("/build/systems/mail", 3);
      if (parts[1] === "connect" && parts[2] === "storage_here") return `/build/systems/storage${search}`;
      return undefined;
    case "manager":
      if (parts[1] === "pipeline") return at("/build/data", 2);
      if (parts[1] === "quarantine") return at("/build/data/quarantine", 2);
      if (parts[1] === "onboarding") return at("/build/changes", 2);
      return at("/build", 1);
    default:
      return undefined;
  }
}
