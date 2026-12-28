// What waits, a row for each thing to do, drawn as Explore draws its types: what to do, how many records it's for or
// which one, who it's from or its most serious signal, and what it's worth. Decisions and Home list the same rows.

import type { ReactNode } from "react";
import { IconCheckbox, IconChevronRight } from "@tabler/icons-react";
import type { Me } from "../api";
import { choicePath, groupPath, groupTitle, type Group } from "../decisions";
import { formatAmount, formatNumber, formatShort, label, lower, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { usePerson } from "../people";
import { Link } from "../router";
import { factTitle } from "./ChoiceRow";
import { KIND_ICON } from "./DecisionsFrame";
import { TypeIcon } from "./TypeIcon";
import { Value } from "./Value";
import { Badge } from "../ui";

/** The tile before a row: its type's, or its kind's when it's about no one type. */
function Mark({ me, group }: { me: Me; group: Group }) {
  if (group.type) return <TypeIcon me={me} type={group.type} size={32} />;
  const Glyph = KIND_ICON[group.kind] ?? IconCheckbox;
  return (
    <span className="type-icon tile" aria-hidden="true">
      <Glyph size={20} stroke={2} />
    </span>
  );
}

/** The one thing a group of one is about, in a few words. */
function One({ group }: { group: Group }): ReactNode {
  const one = group.one!;
  if (one.kind === "files") return one.record ? <><Value value={one.record} /> · <Value value={one.title} /></> : <Value value={one.title} />;
  if (one.records?.length === 2) return <><Value value={one.records[0].title ?? one.records[0].object} /> {t("and")} <Value value={one.records[1].title ?? one.records[1].object} /></>;
  if (one.kind === "differs" || one.kind === "new_values") return <><Value value={one.record ?? one.object} /> · {factTitle(one)}</>;
  if (one.object) return <Value value={one.record ?? one.object} />;
  if (one.type && one.action) return t("A new {type}", { type: lower(typeLabel(one.type)) });
  return typeof one.title === "string" ? <span data-said>{one.title}</span> : <Value value={one.title} />;
}

/** What a group is on: its one record, or how many. */
function On({ group }: { group: Group }) {
  if (group.one) return <One group={group} />;
  const n = `${formatNumber(group.count)}${group.more ? "+" : ""}`;
  if (group.type) return <>{group.more ? `${n} ${lower(typePlural(group.type))}` : plural(group.count, lower(typeLabel(group.type)), lower(typePlural(group.type)))}</>;
  return <>{t("{n} waiting", { n })}</>;
}

/** The one thing worth knowing before it's opened: who proposed it, or its most serious signal. */
function Tag({ group }: { group: Group }) {
  const name = usePerson(group.from?.kind === "person" ? group.from.name : undefined);
  if (group.kind === "approve" && group.from?.name) return <Badge tone="decide">{t("Proposed by {name}", { name: group.from.kind === "agent" ? group.from.name : name })}</Badge>;
  const [worst] = group.rules;
  if (group.action && worst) {
    return <Badge tone={worst.severity === "high" ? "alert" : worst.severity === "medium" ? "decide" : "neutral"}>{label(worst.rule)}{group.rules.length > 1 && worst.count < group.count ? ` · ${formatNumber(worst.count)}` : null}</Badge>;
  }
  if (group.late) return <Badge tone="alert">{t("Late")}</Badge>;
  return <span />;
}

/** Amounts by currency, biggest first. */
function amountsWords(amounts: Record<string, number>): string[] {
  return Object.entries(amounts).sort((a, b) => b[1] - a[1]).map(([currency, amount]) => formatAmount(amount, currency));
}

export function GroupRow({ me, group }: { me: Me; group: Group }) {
  const all = amountsWords(group.amounts);
  const [most] = Object.entries(group.amounts).sort((a, b) => b[1] - a[1]);
  // A task or a data problem is named by itself when it's the only one.
  const named = group.one && !group.action && !group.rule && !group.type && group.one.object && typeof group.one.title === "string" && group.kind === "handle" ? group.one.title : undefined;
  return (
    <Link className="explore-type decision-row" href={group.one ? choicePath(group.key, group.one.key) : groupPath(group.key)} data-group={group.key}>
      <Mark me={me} group={group} />
      <span className="explore-type-name">
        <b data-said={named ? true : undefined}>{named ?? groupTitle(group)}</b>
        <span><On group={group} /></span>
      </span>
      <Tag group={group} />
      <span className="num decision-worth" title={all.join("\n") || undefined}>{most ? formatShort(most[1], most[0]) : null}{all.length > 1 ? " +" : null}</span>
      <IconChevronRight size={16} className="explore-go" aria-hidden="true" />
    </Link>
  );
}
