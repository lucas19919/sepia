// What waits, as Decisions and Home list it: a line for each thing to do, with how many records it's for or which one, its
// signals or who proposed it, and what it's worth.

import type { ReactNode } from "react";
import { IconCheckbox } from "@tabler/icons-react";
import type { Me } from "../api";
import { SECTION_WORDS, choicePath, groupPath, groupTitle, type Group, type Section } from "../decisions";
import { formatAmount, formatNumber, formatShort, label, lower, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { usePerson } from "../people";
import { Link, navigate } from "../router";
import { factTitle } from "./ChoiceRow";
import { KIND_ICON } from "./DecisionsFrame";
import { RowsTable, type Col } from "./RowsTable";
import { useTypeGlyphs } from "./TypeIcon";
import { Value } from "./Value";
import { WayLine } from "./WayLine";
import { Badge } from "../ui";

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
    return <Badge tone={worst.severity === "high" ? "alert" : worst.severity === "medium" ? "decide" : "neutral"}>{label(worst.rule)}{group.rules.length > 1 && worst.count < group.count ? ` · ${formatNumber(worst.count)}` : ""}</Badge>;
  }
  return group.late ? <Badge tone="alert">{t("Late")}</Badge> : null;
}

/** Amounts by currency, biggest first. */
const amountsOf = (group: Group) => Object.entries(group.amounts).sort((a, b) => b[1] - a[1]);

/** A task or a data problem is named by itself when it's the only one. */
const namedOf = (group: Group) =>
  group.one && !group.action && !group.rule && !group.type && group.one.object && typeof group.one.title === "string" && group.kind === "handle" ? group.one.title : undefined;

const pathOf = (group: Group) => (group.one ? choicePath(group.key, group.one.key) : groupPath(group.key));

/** A group's icon: its type's, or its kind's. */
function useGroupIcon(me: Me) {
  const glyphOf = useTypeGlyphs(me);
  return (group: Group, size: number) => {
    const Glyph = group.type ? glyphOf(group.type) : KIND_ICON[group.kind] ?? IconCheckbox;
    return <Glyph size={size} aria-hidden="true" />;
  };
}

/** What a group is worth, in its biggest currency, with the rest on hover. */
function Worth({ group }: { group: Group }) {
  const all = amountsOf(group);
  if (!all.length) return null;
  return <span title={all.map(([currency, amount]) => formatAmount(amount, currency)).join("\n")}>{formatShort(all[0][1], all[0][0])}{all.length > 1 ? " +" : null}</span>;
}

/** Home's table of what waits. */
export function WaitingTable({ me, groups }: { me: Me; groups: Group[] }) {
  const iconOf = useGroupIcon(me);
  const cols: Col<Group>[] = [
    {
      key: "what",
      label: t("What to do"),
      by: groupTitle,
      cell: (g) => {
        const named = namedOf(g);
        return <>{iconOf(g, 14)}<Link href={pathOf(g)} data-said={named ? true : undefined}>{named ?? groupTitle(g)}</Link></>;
      },
    },
    { key: "on", label: t("About"), cell: (g) => <On group={g} /> },
    { key: "why", label: t("Signal"), cell: (g) => (g.kind === "approve" || g.late || (g.action && g.rules.length) ? <Tag group={g} /> : null) },
    { key: "worth", label: t("At stake"), number: true, by: (g) => amountsOf(g)[0]?.[1], cell: (g) => <Worth group={g} /> },
  ];
  return (
    <RowsTable
      label={t("Waiting for you")}
      rows={groups}
      cols={cols}
      rowKey={(g) => g.key}
      rowName={(g) => namedOf(g) ?? groupTitle(g)}
      attr="data-group"
      onOpen={(g) => navigate(pathOf(g))}
      empty={null}
    />
  );
}

/** What waits, in a card for each thing done with it: approve, do or check. Each line opens its group, and each signal in
 * it the group's records with that one. */
export function WaitingCards({ me, groups }: { me: Me; groups: Group[] }) {
  const iconOf = useGroupIcon(me);
  const line = (g: Group) => {
    const named = namedOf(g);
    const rules = me.catalog.types.find((type) => type.name === g.type)?.rules;
    // A group of one record says its gravest signal, and one of many each of them.
    const each = g.records && !g.one && g.action ? g.rules : [];
    return (
      <WayLine
        key={g.key}
        icon={iconOf(g, 16)}
        href={pathOf(g)}
        name={named ?? groupTitle(g)}
        said={Boolean(named)}
        sub={<On group={g} />}
        signals={each.map((r) => ({ ...r, meaning: rules?.find((x) => x.name === r.rule)?.meaning, href: `${groupPath(g.key)}?q=${encodeURIComponent(JSON.stringify({ flagged: r.rule }))}` }))}
        tag={each.length ? (g.late ? <Badge tone="alert">{t("Late")}</Badge> : null) : <Tag group={g} />}
        end={<Worth group={g} />}
        data-group={g.key}
      />
    );
  };
  return (Object.keys(SECTION_WORDS) as Section[]).map((section) => {
    const held = groups.filter((g) => g.section === section);
    if (!held.length) return null;
    return (
      <section key={section} className="card explore-side" aria-label={t(SECTION_WORDS[section])}>
        <div className="explore-part">
          <h2>{t(SECTION_WORDS[section])}</h2>
          <div className="rows">{held.map(line)}</div>
        </div>
      </section>
    );
  });
}
