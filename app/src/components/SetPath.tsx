// The path a set came by, one quiet line above its list's title: the space it was carried in from, each link followed,
// and how many records each step holds for the reader now. Every step is read again as it's shown, so the path never
// counts what the reader can't see, and a step that starts from one record names it by its title only if the reader
// may read it.

import { Fragment } from "react";
import { IconChevronRight } from "@tabler/icons-react";
import { tool, type Via } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { formatNumber, label, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { hopLabel, hops, setHref, type SetDef, type SetFrom } from "../listquery";
import { RecordTitle } from "./Value";

/** A set in a few words, for a row that names it: "Order lines (delivery late) → order". */
export function setWords(set: SetDef): string {
  const many = typePlural(set.type);
  if (set.via) {
    const from = set.via.ids?.length ? plural(set.via.ids.length, t("selected {name}", { name: typeLabel(set.via.type).toLowerCase() }), t("selected {name}", { name: typePlural(set.via.type).toLowerCase() })) : hopLabel(set.via);
    return `${from} → ${label(set.via.link).toLowerCase()}`;
  }
  if (set.flagged) return `${many} (${label(set.flagged).toLowerCase()})`;
  if (set.ids) return plural(set.ids.length, t("selected {name}", { name: typeLabel(set.type).toLowerCase() }), t("selected {name}", { name: many.toLowerCase() }));
  if (set.text) return t("{name} matching “{text}”", { name: many, text: set.text });
  if (set.filter) return t("{name} (filtered)", { name: many });
  return many;
}

/** Where a set was carried in from, in a few words. */
export function fromWords(from: SetFrom | null | undefined): string {
  switch (from?.space) {
    case "dossier":
      return t("From a record");
    case "decisions":
      return t("From Decisions");
    case "home":
      return t("From Home");
    case "search":
      return t("From a search");
    case "apps":
      return t("From an app");
    default:
      return t("Unsaved filter");
  }
}

/** The set one step of a path holds: the records it was followed from. */
const hopSet = (hop: Via): SetDef => ({ type: hop.type, filter: hop.filter, flagged: hop.flagged, ids: hop.ids, text: hop.text, via: hop.via });

function Step({ hop, count }: { hop: Via; count?: number }) {
  const named = hop.ids?.length === 1 ? <RecordTitle object={`${hop.type}/${hop.ids[0]}`} /> : hop.ids?.length ? plural(hop.ids.length, t("selected {name}", { name: typeLabel(hop.type).toLowerCase() }), t("selected {name}", { name: typePlural(hop.type).toLowerCase() })) : hopLabel(hop);
  return (
    <Link href={setHref(hopSet(hop))}>
      {named} {count !== undefined ? <span className="num">{formatNumber(count)}</span> : null}
    </Link>
  );
}

/** `root` starts the path at Explore itself, for a list shown outside Explore's frame. */
export function SetPath({ type, via, from, root, onSignedOut }: { type: string; via?: Via; from?: SetFrom; root?: boolean; onSignedOut: () => void }) {
  const steps = hops(via);
  // Each step is counted on its own, so one that can't be counted leaves the others' counts showing.
  const counts = useLoad<(number | undefined)[]>(
    () => Promise.all(steps.map((hop) => tool("query", { ...hopSet(hop), limit: 1, fields: [] }).then((r) => r.total as number, () => undefined))),
    [JSON.stringify(via ?? null)],
    onSignedOut,
  );
  const carried = from && from.space !== "explore";
  const parts = [
    ...(root ? [<Link key="root" href="/explore">{t("Explore")}</Link>] : []),
    ...(carried ? [<span key="from" className="path-from">{fromWords(from)}</span>] : []),
    ...steps.map((hop, i) => <Step key={i} hop={hop} count={counts.data?.[i]} />),
    ...(via || root ? [<span key="here" data-said={via ? true : undefined}>{via ? label(via.link) : typePlural(type)}</span>] : []),
  ];
  return (
    <nav className="path" aria-label={t("Set path")}>
      {parts.map((part, i) => (
        <Fragment key={i}>
          {i ? <IconChevronRight className="icon" aria-hidden="true" /> : null}
          {part}
        </Fragment>
      ))}
    </nav>
  );
}
