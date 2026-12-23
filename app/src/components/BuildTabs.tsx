// Shared flush-left vertical sidebar for Build (matching Settings' exact `.subnav-shell` layout and tokens), one flat
// list in the order data flows: Sources, Uploads, Systems, Ontology, Apps, Agents, Studio, External tools. Changes to the model are
// on Ontology, which counts what waits on them.

import { createContext, useContext, useEffect, type ReactNode } from "react";
import { IconApps, IconCube, IconDatabase, IconFlask, IconPlugConnected, IconRobot, IconServer2, IconUpload } from "@tabler/icons-react";
import { Refused, tool } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { PageHead } from "../ui";
import { k, t } from "../i18n";
import { ColumnTop, useColumnFolded } from "./ColumnFold";

export type BuildTab = "data" | "uploads" | "systems" | "ontology" | "apps" | "agents" | "studio" | "tools";

const BUILD_TITLE: Record<BuildTab, string> = {
  data: k("Sources"),
  uploads: k("Uploads"),
  systems: k("Systems"),
  ontology: k("Ontology"),
  apps: k("Apps"),
  agents: k("Agents"),
  studio: k("Studio"),
  tools: k("External tools"),
};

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

export function BuildNav({ at }: { at: BuildTab }) {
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
    <nav className="subnav-rail" aria-label={t("Build")}>
      <ColumnTop title={t("Build")} />
      {item("/build/data", "data", t("Sources"), <IconPlugConnected size={16} aria-hidden="true" />)}
      {item("/build/uploads", "uploads", t("Uploads"), <IconUpload size={16} aria-hidden="true" />)}
      {item("/build/systems", "systems", t("Systems"), <IconServer2 size={16} aria-hidden="true" />)}
      {item("/build/model", "ontology", t("Ontology"), <IconCube size={16} aria-hidden="true" />, waiting)}
      {item("/build/apps", "apps", t("Apps"), <IconApps size={16} aria-hidden="true" />)}
      {item("/build/agents", "agents", t("Agents"), <IconRobot size={16} aria-hidden="true" />)}
      {item("/build/studio", "studio", t("Studio"), <IconFlask size={16} aria-hidden="true" />)}
      {item("/build/tools", "tools", t("External tools"), <IconDatabase size={16} aria-hidden="true" />)}
    </nav>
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

/** Unified flush-left sidebar shell for every Build view, matching Settings to the pixel. */
export function BuildShell({
  at,
  title,
  eyebrow,
  meaning,
  actions,
  loaded,
  narrow,
  children,
}: {
  at: BuildTab;
  title?: ReactNode;
  eyebrow?: ReactNode;
  meaning?: ReactNode;
  actions?: ReactNode;
  loaded?: boolean;
  /** One centred column, as the first-run setup draws its steps: Ontology. */
  narrow?: boolean;
  children: ReactNode;
}) {
  const inFrame = useContext(BuildFrameContext);
  const folded = useColumnFolded();
  const page = (
    <div className={narrow ? "page build-narrow" : "page"} data-loaded={loaded ? true : undefined}>
      <PageHead eyebrow={eyebrow} title={title ?? t(BUILD_TITLE[at])} meaning={meaning} actions={actions} />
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
      <PageHead eyebrow={t("Build")} title={t("Access restricted")} meaning={needs === "model" ? t("Requires model manager access.") : t("Requires data manager access.")} />
    </div>
  );
}

/** Whether an error is Build saying the page isn't this person's, rather than a failure. */
export function isRestricted(error: unknown): boolean {
  return error instanceof Refused && (error.code.startsWith("not_a_") || error.code === "people_only");
}
