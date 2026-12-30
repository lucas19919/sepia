// The four spaces, each answering one question, and where every screen lives among them. A person's role decides which
// the rail shows, through /api/me. That's navigation only: a space's address still opens for anyone, and the guard
// decides what it shows them. Each label is English, shown through `t()`.

import { k } from "./i18n";

/** Sepia's own types that belonged to a space taken out (2026-12-20): their records stay, with nowhere to list them. */
export const RETIRED_TYPES = ["Board"];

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

/** What stays on screen while the pages in it change: a space with a column of its own, or an app. Any other page is a
 * frame of its own. */
export function frameOf(path: string): string {
  const [first, second] = path.split("/").filter(Boolean);
  if (first === "apps" && second) return `apps/${second}`;
  return first === "decisions" || first === "explore" || first === "build" || first === "settings" ? first : path;
}

/** Where an address from before the four spaces lives now, with its query kept, or nothing if it hasn't moved. */
export function movedTo(path: string, search = ""): string | undefined {
  const parts = path.split("/").filter(Boolean);
  // The path's parts are still as the address wrote them, so they're kept as they are, not encoded again.
  const rest = (from: number) => parts.slice(from).join("/");
  const at = (base: string, from: number) => `${base}${parts.length > from ? `/${rest(from)}` : ""}${search}`;
  // A view is in the query, before what was there already.
  const view = (page: string, name: string) => `/build/${page}?view=${name}${search && `&${search.slice(1)}`}`;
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
    // Build's column has four pages, and what else it had is a view of one of them (2026-12-27). A sheet or a page
    // inside one keeps its own address. The systems Sepia runs were under Sources before that.
    case "build":
      if (parts[1] === "sources" && parts[2] === "mail") return at("/build/systems/mail", 3);
      if (parts[1] === "connect" && parts[2] === "storage_here") return `/build/systems/storage${search}`;
      if (parts[1] === "uploads") return view("data", "uploads");
      if (parts[1] === "studio") return view("agents", "models");
      if (parts[1] === "tools" && !parts[2]) return view("data", "tools");
      if (parts[1] === "systems" && !parts[2]) return view("apps", "systems");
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

/** Where setups are: Settings' channels, sign-in and audit log, and Agents' models. */
export type Where = "channels" | "ai" | "signin" | "audit";

/** Where a kind of setup is, and one's sheet over it: models are in Build's Agents, and the rest in Settings. */
export const pathFor = (where: Where, setup?: string) => {
  const sheet = setup ? `setup=${encodeURIComponent(setup)}` : "";
  return where === "ai" ? `/build/agents?view=models${sheet && `&${sheet}`}` : `/settings?tab=${where}${sheet && `&${sheet}`}`;
};
