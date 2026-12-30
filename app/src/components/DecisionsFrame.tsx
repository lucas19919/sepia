// Decisions' frame: its column lists the overview, what's the person's own and what's decided, then each group of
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
  IconLayoutGrid,
  IconListCheck,
  IconLockOpen,
  IconUser,
  IconUserSearch,
  type Icon,
} from "@tabler/icons-react";
import type { Me } from "../api";
import { LIVE_WAITING, SECTION_WORDS, WAITING, decidedRead, groupPath, groupTitle, waitingRead, type Group, type Section, type Waiting } from "../decisions";
import { formatNumber } from "../format";
import { t } from "../i18n";
import { useLoad, type Loaded } from "../load";
import type { Kind } from "./ChoiceRow";
import type { Decided } from "./DecidedWords";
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

type Settled = Loaded<{ total: number; more?: boolean; decisions: Decided[] }>;
const Settles = createContext<Settled>({ loading: true });

/** What was decided lately, as the frame read it. */
export const useDecided = (): Settled => useContext(Settles);

export function DecisionsFrame({ me, at, routeKey, onSignedOut, children }: { me: Me; at: string; routeKey: string; onSignedOut: () => void; children: ReactNode }) {
  const waiting = useLoad<Waiting>(waitingRead, [], onSignedOut, { live: LIVE_WAITING });
  const decided = useLoad(decidedRead, [], onSignedOut, { live: LIVE_WAITING });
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
            { href: WAITING, label: t("Overview"), lead: <IconLayoutGrid size={16} aria-hidden="true" />, on: at === "overview", id: "overview" },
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
      <Settles.Provider value={decided}>
        <SpaceFrame nav={nav} routeKey={routeKey}>
          {children}
        </SpaceFrame>
      </Settles.Provider>
    </Waits.Provider>
  );
}
