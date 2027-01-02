// Build's frame: its column of four, Data, Ontology, Apps and Agents, in the order data flows, and under each page's
// title its views as one row of pills. Changes to the model are on Ontology, which counts what waits on them.

import { useEffect, type HTMLAttributes, type ReactNode } from "react";
import { IconApps, IconCube, IconDatabase, IconRobot, type Icon } from "@tabler/icons-react";
import { useLoad } from "../load";
import { navigate } from "../router";
import { modelChanges, modelGaps, modelTests, trainingRead } from "../reads";
import { PageHead, Segmented } from "../ui";
import { k, t } from "../i18n";
import { SpaceFrame, SpaceNav, type SpaceSection } from "./SpaceFrame";

export type BuildTab = "data" | "ontology" | "apps" | "agents";

const BUILD_TITLE: Record<BuildTab, string> = { data: k("Data"), ontology: k("Ontology"), apps: k("Apps"), agents: k("Agents") };

/** Each page's views, the first being the page itself. Those with `manages` are for whoever manages the model, and
 * those with `once` show once there's something in them. */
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
    { id: "training", name: k("Training"), manages: true, once: true },
    { id: "evals", name: k("Tests"), manages: true, once: true },
  ],
} satisfies Record<string, { id: string; name: string; manages?: boolean; once?: boolean }[]>;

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
  const [changes, gaps] = [useLoad(modelChanges, []), useLoad(modelGaps, [])];
  // A change published from Ontology's Changes takes one off the count.
  useEffect(() => {
    const again = () => {
      changes.reload();
      gaps.reload();
    };
    window.addEventListener("sepia:model-changed", again);
    return () => window.removeEventListener("sepia:model-changed", again);
    // Listens once; `reload` reads again whatever it was given.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (changes.data?.waiting.length ?? 0) + (gaps.data?.open ?? []).filter((g) => !isConnectorRequest(g)).length;
}

/** A gap that Connect's "Ask for it" reported: a system to read, which the model's drafter can't build. */
export function isConnectorRequest(gap: { kind: string; name?: string | null }): boolean {
  return gap.kind === "other" && Boolean(gap.name?.startsWith("connector_"));
}

/** Which of Agents' views have something in them. */
function useFilled(asks: boolean): Set<string> {
  const training = useLoad({ key: asks ? trainingRead.key : "nothing", load: () => (asks ? trainingRead.load() : Promise.resolve(undefined)) }, [asks]).data;
  const tests = useLoad({ key: asks ? modelTests.key : "nothing", load: () => (asks ? modelTests.load() : Promise.resolve(undefined)) }, [asks]).data;
  const filled = new Set<string>();
  if (training && training.datasets.length + training.runners.length + training.jobs.length) filled.add("training");
  if (tests?.evals.length) filled.add("evals");
  return filled;
}

/** Build's column and its page. */
export function BuildFrame({ at, routeKey, children }: { at: BuildTab; routeKey: string; children: ReactNode }) {
  const waiting = useWaiting();
  const section = (id: BuildTab, href: string, Glyph: Icon, waits?: number): SpaceSection => ({ id, href, label: t(BUILD_TITLE[id]), lead: <Glyph size={16} aria-hidden="true" />, on: at === id, waits });
  const sections = [
    section("data", "/build/data", IconDatabase),
    section("ontology", "/build/model", IconCube, waiting),
    section("apps", "/build/apps", IconApps),
    section("agents", "/build/agents", IconRobot),
  ];
  return (
    <SpaceFrame nav={<SpaceNav title={t("Build")} groups={[{ sections }]} />} routeKey={routeKey}>
      {children}
    </SpaceFrame>
  );
}

/** Every page of Build: its title with its search beside it, its main button at the end, its views as pills, and its
 * content. `manages` says whether this person manages the model, for the views only such a person may open. */
export function BuildShell({
  at,
  view,
  manages = true,
  title,
  mark,
  actions,
  loaded,
  list,
  over,
  drop,
  children,
}: {
  at: BuildTab;
  view?: string;
  manages?: boolean;
  title?: ReactNode;
  /** What stands beside the title, such as a front's search. */
  mark?: ReactNode;
  actions?: ReactNode;
  loaded?: boolean;
  /** Its content is one table, which takes the page's height and scrolls inside it. */
  list?: boolean;
  /** What a file dropped on the page does, and whether one is held over it. */
  drop?: HTMLAttributes<HTMLDivElement>;
  over?: boolean;
  children: ReactNode;
}) {
  const filled = useFilled(at === "agents" && manages);
  const views = view && at !== "ontology" ? VIEWS[at].filter((v) => (manages || !("manages" in v)) && (!("once" in v) || v.id === view || filled.has(v.id))) : [];
  return (
    <div className={["page", list ? "list-page" : "", over ? "import-over" : ""].filter(Boolean).join(" ")} data-loaded={loaded ? true : undefined} data-drop={drop ? "" : undefined} {...drop}>
      <PageHead title={title ?? t(BUILD_TITLE[at])} mark={mark} actions={actions} back={at === "ontology"} />
      {views.length > 1 ? (
        <div className="connect-filter">
          <Segmented views aria-label={t("Show")} value={view!} onChange={(v) => navigate(viewPath(at as keyof typeof VIEWS, v))} options={views.map((v) => ({ value: v.id, label: t(v.name) }))} />
        </div>
      ) : null}
      {children}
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
