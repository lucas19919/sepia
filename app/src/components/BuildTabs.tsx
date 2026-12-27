// Build's frame: its column of four, Data, Ontology, Apps and Agents, in the order data flows, and under each page's
// title its views as one row of pills. Changes to the model are on Ontology, which counts what waits on them.

import { createContext, useContext, useEffect, type ReactNode } from "react";
import { IconApps, IconCube, IconDatabase, IconRobot } from "@tabler/icons-react";
import { Refused, tool } from "../api";
import { useLoad } from "../load";
import { Link, navigate } from "../router";
import { PageHead, Segmented } from "../ui";
import { k, t } from "../i18n";
import { Column, useColumnFolded } from "./ColumnFold";

export type BuildTab = "data" | "ontology" | "apps" | "agents";

const BUILD_TITLE: Record<BuildTab, string> = { data: k("Data"), ontology: k("Ontology"), apps: k("Apps"), agents: k("Agents") };

/** Each page's views, the first being the page itself. Those with `manages` are for whoever manages the model. */
const VIEWS = {
  data: [
    { id: "sources", name: k("Sources") },
    { id: "uploads", name: k("Uploads") },
    { id: "tools", name: k("External tools") },
  ],
  apps: [
    { id: "all", name: k("All") },
    { id: "packs", name: k("Packs") },
    { id: "installed", name: k("Installed") },
    { id: "systems", name: k("Systems") },
  ],
  agents: [
    { id: "agents", name: k("Agents") },
    { id: "models", name: k("Models"), manages: true },
    { id: "training", name: k("Training"), manages: true },
    { id: "evals", name: k("Evaluations"), manages: true },
  ],
} satisfies Record<string, { id: string; name: string; manages?: boolean }[]>;

/** Where one of a page's views is. */
export function viewPath(at: keyof typeof VIEWS, view: string): string {
  return `/build/${at}${view === VIEWS[at][0].id ? "" : `?view=${view}`}`;
}

/** The view an address asks for, or the page's first. */
export function viewOf(at: keyof typeof VIEWS, asked: string | null): string {
  return VIEWS[at].some((v) => v.id === asked) ? asked! : VIEWS[at][0].id;
}

/** What waits on Ontology's Changes: changes in progress and open gaps in the model. */
function useWaiting(): number {
  const read = useLoad<number>(
    () =>
      Promise.all([tool("changes", {}), tool("gaps", {})]).then(([changes, gaps]) => {
        const waiting = (changes as { waiting?: unknown[] }).waiting?.length ?? 0;
        const open = ((gaps as { open?: { kind: string; name?: string | null }[] }).open ?? []).filter((g) => !isConnectorRequest(g)).length;
        return waiting + open;
      }),
    [],
  );
  // A change published from Ontology's Changes takes one off the count.
  useEffect(() => {
    const again = () => read.reload();
    window.addEventListener("sepia:model-changed", again);
    return () => window.removeEventListener("sepia:model-changed", again);
    // Listens once; `reload` reads again whatever it was given.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return read.data ?? 0;
}

/** A gap that Connect's "Ask for it" reported: a system to read, which the model's drafter can't build. */
export function isConnectorRequest(gap: { kind: string; name?: string | null }): boolean {
  return gap.kind === "other" && Boolean(gap.name?.startsWith("connector_"));
}

function BuildNav({ at }: { at: BuildTab }) {
  const waiting = useWaiting();
  const item = (href: string, name: BuildTab, label: string, icon: ReactNode, count?: number) => (
    <Link
      href={href}
      className={`subnav-item${at === name ? " active" : ""}`}
      aria-current={at === name ? "page" : undefined}
      data-tab={name}
      data-tip={label}
    >
      {icon}
      <span>{label}</span>
      {count ? (
        <span className="subnav-wait" data-waiting={count} aria-label={t("{n} waiting", { n: count })}>
          {count}
        </span>
      ) : null}
    </Link>
  );
  return (
    <Column title={t("Build")}>
      {item("/build/data", "data", t("Data"), <IconDatabase size={16} aria-hidden="true" />)}
      {item("/build/model", "ontology", t("Ontology"), <IconCube size={16} aria-hidden="true" />, waiting)}
      {item("/build/apps", "apps", t("Apps"), <IconApps size={16} aria-hidden="true" />)}
      {item("/build/agents", "agents", t("Agents"), <IconRobot size={16} aria-hidden="true" />)}
    </Column>
  );
}

const BuildFrameContext = createContext(false);

/** Persistent Build sidebar frame mounted across all Build sub-routes so switching tabs never remounts the rail. */
export function BuildFrame({ at, routeKey, children }: { at: BuildTab; routeKey: string; children: ReactNode }) {
  const folded = useColumnFolded();
  return (
    <BuildFrameContext.Provider value={true}>
      <div className={`subnav-shell${folded ? " folded" : ""}`}>
        <BuildNav at={at} />
        <div className="subnav-main min-w-0">
          <div key={routeKey} className="page-enter">
            {children}
          </div>
        </div>
      </div>
    </BuildFrameContext.Provider>
  );
}

/** Every page of Build: its title, its views as pills, with what searches or filters the view at the row's end, and its
 * content. `manages` says whether this person manages the model, for the views only such a person may open. */
export function BuildShell({
  at,
  view,
  find,
  manages = true,
  title,
  eyebrow,
  meaning,
  actions,
  loaded,
  children,
}: {
  at: BuildTab;
  view?: string;
  find?: ReactNode;
  manages?: boolean;
  title?: ReactNode;
  eyebrow?: ReactNode;
  meaning?: ReactNode;
  actions?: ReactNode;
  loaded?: boolean;
  children: ReactNode;
}) {
  const views = view && at !== "ontology" ? VIEWS[at].filter((v) => manages || !("manages" in v)) : [];
  const inFrame = useContext(BuildFrameContext);
  const folded = useColumnFolded();
  const page = (
    <div className="page" data-loaded={loaded ? true : undefined}>
      <PageHead eyebrow={eyebrow} title={title ?? t(BUILD_TITLE[at])} meaning={meaning} actions={actions} />
      {views.length > 1 || find ? (
        <div className="connect-filter">
          {views.length > 1 ? <Segmented views aria-label={t("Show")} value={view!} onChange={(v) => navigate(viewPath(at as keyof typeof VIEWS, v))} options={views.map((v) => ({ value: v.id, label: t(v.name) }))} /> : null}
          {find ? <div className="connect-find">{find}</div> : null}
        </div>
      ) : null}
      {children}
    </div>
  );
  if (inFrame) return page;
  return (
    <div className={`subnav-shell${folded ? " folded" : ""}`} data-loaded={loaded ? true : undefined}>
      <BuildNav at={at} />
      <div className="subnav-main min-w-0">{page}</div>
    </div>
  );
}

/** Build refused this person: the same page everywhere, so it's never taken for one that loaded. */
export function Restricted({ needs }: { needs: "model" | "data" }) {
  return (
    <div className="page" data-loaded data-restricted>
      <PageHead title={t("Access restricted")} meaning={needs === "model" ? t("Requires model manager access.") : t("Requires data manager access.")} />
    </div>
  );
}

/** Whether an error is Build saying the page isn't this person's, rather than a failure. */
export function isRestricted(error: unknown): boolean {
  return error instanceof Refused && (error.code.startsWith("not_a_") || error.code === "people_only");
}
