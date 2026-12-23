// The records one record links to: where a dossier's count on a link leads. A link's records are a set, so they open
// in Explore, carried from the record and read again there like any list. A function that gives records stays a page
// of its own, since a list can only follow links. The record itself opens as its dossier, in `Dossier.tsx`.

import { useEffect } from "react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { Link, replace } from "../router";
import { setHref } from "../listquery";
import { label, memberOf, typeLabel } from "../format";
import { t } from "../i18n";
import { Value } from "../components/Value";
import { RecordTable } from "./RecordList";
import { PageHead } from "../ui";

/** A signal on a record, as `open`, `read` and the flag tools give it. */
/** One step of the path that explains a rule's signal: a record, and the link followed from it to the next. */
export type PathStep = { object: string; then?: string };

export type ShownFlag = { id?: number; kind?: string; rule?: string | null; severity?: string; meaning?: string; message?: unknown; raised_by?: string; path?: PathStep[] };

export function LinkedPage({ me, typeName, id, link, onSignedOut }: { me: Me; typeName: string; id: string; link: string; onSignedOut: () => void }) {
  const from = me.catalog.types.find((t) => t.name === typeName);
  const followed = memberOf(from, link);
  const target = followed?.to ?? followed?.of;
  const type = me.catalog.types.find((t) => t.name === target);
  const object = `${typeName}/${id}`;
  const isLink = followed?.kind === "link" && !!type;
  useEffect(() => {
    if (isLink && type) replace(setHref({ type: type.name, via: { type: typeName, ids: [id], link } }, { space: "dossier", object, link }));
  }, [isLink, type, typeName, id, link, object]);
  const title = useLoad<{ identity: { title: unknown } } | undefined>(() => (isLink ? Promise.resolve(undefined) : tool("read", { object, parts: [] })), [object, isLink], onSignedOut);
  if (isLink) return null;
  if (!from || !type) {
    return (
      <div className="page">
        <PageHead title={t("Nothing here")} meaning={t("Can't open this link.")} />
      </div>
    );
  }
  return (
    <div className="page">
      <PageHead
        eyebrow={<Link href={`/explore/${typeName}/${encodeURIComponent(id)}`}>{title.data ? <Value value={title.data.identity.title} /> : typeLabel(typeName)}</Link>}
        title={label(link)}
      />
      <RecordTable
        me={me}
        type={type}
        keys={[object, link]}
        sortable={false}
        onSignedOut={onSignedOut}
        load={({ fields, limit, offset }) => tool("linked", { object, link, fields, limit, offset }).then((r) => ({ total: r.total ?? r.records.length, returned: r.records.length, records: r.records }))}
      />
    </div>
  );
}
