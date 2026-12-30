// Decisions' frame: its column lists what waits, what's the person's own and what's decided, then each group of
// decisions by what to do with how many it holds, and the page beside it. What waits is read once for the frame and
// handed to the page, so the column and the page always say the same.

import { createContext, useContext, type ReactNode } from "react";
import {
  IconAlertTriangle,
  IconArrowsJoin2,
  IconCheckbox,
  IconDatabaseExport,
  IconEraser,
  IconFileDiff,
  IconFilePlus,
  IconFiles,
  IconGitPullRequest,
  IconHelpCircle,
  IconHistory,
  IconListCheck,
  IconLockOpen,
  IconUser,
  IconUserSearch,
  type Icon,
} from "@tabler/icons-react";
import type { Me } from "../api";
import { tool } from "../api";
import { LIVE_WAITING, SECTION_WORDS, WAITING, groupPath, groupTitle, waitingRead, type Group, type Section, type Waiting } from "../decisions";
import { formatNumber } from "../format";
import { t } from "../i18n";
import { useLoad, type Loaded, type Read } from "../load";
import type { Kind } from "./ChoiceRow";
import { SpaceFrame, SpaceNav, type SpaceSection } from "./SpaceFrame";
import { useTypeGlyphs } from "./TypeIcon";

/** The icon of each kind that isn't about one type of record. */
export const KIND_ICON: Partial<Record<Kind, Icon>> = {
  handle: IconListCheck,
  settle: IconHelpCircle,
  differs: IconFileDiff,
  new_values: IconFilePlus,
  duplicate: IconArrowsJoin2,
  match: IconUserSearch,
  files: IconFiles,
  data: IconAlertTriangle,
  model_change: IconGitPullRequest,
  grant: IconLockOpen,
  erasure: IconEraser,
  backup: IconDatabaseExport,
};

type Held = Loaded<Waiting> & { reload: () => void };
const Waits = createContext<Held>({ loading: true, reload: () => undefined });

/** What waits, as the frame read it. */
export const useWaiting = (): Held => useContext(Waits);

/** How many decisions are no longer waiting. */
const decidedCount: Read<{ total: number; more?: boolean }> = { key: "decided count", load: () => tool("decided", { limit: 1 }) };

export function DecisionsFrame({ me, at, routeKey, onSignedOut, children }: { me: Me; at: string; routeKey: string; onSignedOut: () => void; children: ReactNode }) {
  const waiting = useLoad<Waiting>(waitingRead, [], onSignedOut, { live: LIVE_WAITING });
  const decided = useLoad(decidedCount, [], onSignedOut, { live: LIVE_WAITING });
  const glyphOf = useTypeGlyphs(me);
  const groups = waiting.data?.groups ?? [];
  const plus = (n: number, more?: boolean) => `${formatNumber(n)}${more ? "+" : ""}`;
  const section = (group: Group): SpaceSection => {
    const Glyph = group.type ? glyphOf(group.type) : (KIND_ICON[group.kind] ?? IconCheckbox);
    return { href: groupPath(group.key), label: groupTitle(group), lead: <Glyph size={16} aria-hidden="true" />, count: plus(group.count, group.more), on: at === group.key, id: group.key };
  };
  const nav = (
    <SpaceNav
      title={t("Decisions")}
      groups={[
        {
          sections: [
            { href: WAITING, label: t("Waiting"), lead: <IconCheckbox size={16} aria-hidden="true" />, count: groups.length || undefined, on: at === "waiting", id: "waiting" },
            { href: "/decisions/work", label: t("Assigned to me"), lead: <IconUser size={16} aria-hidden="true" />, on: at === "work", id: "work" },
            { href: "/decisions/decided", label: t("Decided"), lead: <IconHistory size={16} aria-hidden="true" />, count: decided.data?.total ? plus(decided.data.total, decided.data.more) : undefined, on: at === "decided", id: "decided" },
          ],
        },
        ...(Object.keys(SECTION_WORDS) as Section[])
          .map((s) => ({ label: t(SECTION_WORDS[s]), sections: groups.filter((g) => g.section === s).map(section) }))
          .filter((g) => g.sections.length > 0),
      ]}
    />
  );
  return (
    <Waits.Provider value={waiting}>
      <SpaceFrame nav={nav} routeKey={routeKey}>
        {children}
      </SpaceFrame>
    </Waits.Provider>
  );
}
