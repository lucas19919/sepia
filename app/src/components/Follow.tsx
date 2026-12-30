// Following a link from every record of a set, to the set it leads to: one step, or two through a `many` link, as in
// an order's lines, then their part. Each choice says how many records it would give the reader now. The choices open
// as a popover under the list's Follow link.

import { tool, type Me, type Member, type QueryArgs, type TypeInfo, type Via } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { formatNumber, label, lower, typePlural } from "../format";
import { t } from "../i18n";
import { linkChoices, listHref, typeNamed } from "../listquery";

type Follow = { steps: Member[]; to: string };

function followChoices(me: Me, type: TypeInfo): Follow[] {
  const out: Follow[] = [];
  for (const link of linkChoices(me, type)) {
    out.push({ steps: [link], to: link.to ?? "" });
    if (link.cardinality !== "many") continue;
    const next = typeNamed(me, link.to ?? "");
    for (const onward of next ? linkChoices(me, next).filter((l) => l.cardinality === "one" && l.to !== type.name) : []) {
      out.push({ steps: [link, onward], to: onward.to ?? "" });
    }
  }
  return out;
}

/** The link chain to the set a choice leads to. The set it starts from goes with it whole: its conditions, its signal,
 * its words, the records it names and the links it came by. */
function followVia(type: TypeInfo, query: QueryArgs, follow: Follow): Via {
  const start: Via = {
    type: type.name,
    link: follow.steps[0].name,
    ...(query.filter ? { filter: query.filter } : {}),
    ...(query.flagged ? { flagged: query.flagged } : {}),
    ...(query.ids ? { ids: query.ids } : {}),
    ...(query.text ? { text: query.text } : {}),
    ...(query.via ? { via: query.via } : {}),
  };
  return follow.steps[1] ? { type: follow.steps[0].to ?? "", link: follow.steps[1].name, via: start } : start;
}

export const followHref = (type: TypeInfo, query: QueryArgs, follow: Follow) => listHref(follow.to, { via: followVia(type, query, follow), from: { space: "explore" } });

/** The links to follow from a set, with how many records each would give the reader now. */
export function useFollows(me: Me, type: TypeInfo, query: QueryArgs, onSignedOut: () => void) {
  const choices = followChoices(me, type);
  const counts = useLoad<number[]>(
    () => Promise.all(choices.map((f) => tool("query", { type: f.to, via: followVia(type, query, f), limit: 0, fields: [] }).then((r) => r.total as number, () => -1))),
    [type.name, JSON.stringify(query)],
    onSignedOut,
  );
  return choices.map((follow, i) => ({ ...follow, count: counts.data && counts.data[i] >= 0 ? counts.data[i] : undefined }));
}

export function FollowPicker({ me, type, query, onSignedOut, onFollow }: { me: Me; type: TypeInfo; query: QueryArgs; onSignedOut: () => void; onFollow?: () => void }) {
  const choices = useFollows(me, type, query, onSignedOut);
  if (!choices.length) return <div className="ui-empty-line">{t("No links to follow.")}</div>;
  return (
    <div className="follow-links" role="list">
      {choices.map((f) => (
        <Link key={f.steps.map((s) => s.name).join(".")} className="ui-option" role="listitem" href={followHref(type, query, f)} onClick={onFollow} title={f.steps.map((s) => s.meaning).filter(Boolean).join(` ${t("Then:")} `)}>
          <span className="ui-option-text">
            <span data-said>{f.steps.map((s) => label(s.name)).join(`, ${t("then")} `)}</span>
            <span className="ui-option-hint" data-said> · {lower(typePlural(f.to))}</span>
          </span>
          <span className="num ui-option-hint">{f.count === undefined ? "" : formatNumber(f.count)}</span>
        </Link>
      ))}
    </div>
  );
}
