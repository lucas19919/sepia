// The way back from a page that's inside another, such as a type's to the ontology. On a computer it stands before the
// page's name, and on a phone in the bar on top.

import { IconArrowLeft } from "@tabler/icons-react";
import { t } from "../i18n";
import { usePhone } from "../phone";
import { navigate, usePath, useSearch } from "../router";
import { tabBack, useTabs } from "../tabs";
import { Button } from "./Button";

/** The page a page is inside of: a type's list from one of its records, a space from anything deeper in it. A space's
 * own sections are beside the page already, so they have none. */
function parentOf(path: string): string | undefined {
  const parts = path.split("/").filter(Boolean);
  const [space, section] = parts;
  if (parts.length < 2) return undefined;
  if (space === "explore") return `/${parts.slice(0, parts.length > 3 ? 3 : parts.length === 3 ? 2 : 1).join("/")}`;
  if (space === "decisions") return ["waiting", "work", "decided"].includes(section) ? undefined : "/decisions";
  if (space === "build" && parts.length > 2) return `/build/${section}`;
  return undefined;
}

/** Goes back to where the person was, or, straight from a link, to the page this one is inside of. */
export function useBack(inside?: string): (() => void) | undefined {
  const [path, search, phone] = [usePath(), useSearch(), usePhone()];
  // On a phone Settings is a list its pages are gone into from.
  const listed = phone && path === "/settings" && search.size > 0 ? (search.get("sheet") ? `/settings?tab=${search.get("tab") ?? "me"}` : "/settings") : undefined;
  // Ontology's changes and versions are lists inside its front.
  const front = path === "/build/changes" || (path === "/build/model" && search.has("view") && search.get("view") !== "map") ? "/build/model" : undefined;
  const parent = parentOf(path) ?? listed ?? front ?? inside;
  const { tabs, active } = useTabs();
  if (!parent) return undefined;
  return () => (tabs.find((tab) => tab.id === active)?.back.length ? tabBack() : navigate(parent));
}

/** `inside` is the list a page is in when its address doesn't say, as one person's in Access. */
export function BackButton({ inside }: { inside?: string }) {
  const back = useBack(inside);
  const inBar = useBack() !== undefined;
  const phone = usePhone();
  if (!back || (phone && inBar)) return null;
  return <Button className="page-back" icon={<IconArrowLeft size={16} aria-hidden="true" />} label={t("Back")} onClick={back} />;
}
