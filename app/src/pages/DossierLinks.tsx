// The records a record leads to: one tab for each link, its records as the table Explore shows them in, and the map of
// everything around it. A link to a single record is a line in the details instead.

import { useState } from "react";
import { IconAffiliate } from "@tabler/icons-react";
import type { Me } from "../api";
import { useLoad } from "../load";
import { Link, openSheet, useSheet } from "../router";
import { formatDate, formatNumber, idOf, label, lower, plural, typeLabel, typeOf, typePlural } from "../format";
import { t } from "../i18n";
import { usePhone } from "../phone";
import { columnLabel, isNumericKind, kindOf, resolve } from "../listquery";
import { Value } from "../components/Value";
import { RowsTable, type Col } from "../components/RowsTable";
import { RecordGraph } from "./Graph";
import type { Listed } from "../components/RecordTable";
import type { SemanticLink, SemanticObject } from "./DossierTypes";
import { plainText } from "../values";
import { Loading } from "../components/Loading";
import { listPage } from "../reads";
import { Problem } from "../ui";

/** The most rows a tab reads, which scroll inside its card. A phone's page scrolls as one, so there it's a few. The whole
 * set opens in Explore. */
const MOST_ROWS = 50;
const MOST_ROWS_PHONE = 6;
/** The most columns after a record's name, which fit beside the details. */
const MOST_COLUMNS = 4;

/** The links with a tab: to many records, or to records of several types. What a grid on the page shows isn't one. */
export function tabbed(r: SemanticObject, grids: string[]): SemanticLink[] {
  return (r.links?.links ?? []).filter((l) => l.count > 0 && !(l.cardinality === "one" && l.to) && !grids.includes(l.link));
}

export function Related({ r, me, object, links, map, onSignedOut }: { r: SemanticObject; me: Me; object: string; links: SemanticLink[]; map: boolean; onSignedOut: () => void }) {
  const [picked, setPicked] = useState<string>();
  const open = picked === MAP && map ? undefined : links.find((l) => l.link === picked) ?? links[0];
  // What it belongs to is in its details. With nothing more to list, a map would only say that again.
  if (!links.length) return null;
  return (
    <section className="card block record-related" aria-label={t("Linked")} data-section="links">
      <div className="block-head record-tabs" role="tablist" aria-label={t("Linked")}>
        {links.map((l) => (
          <button key={l.link} type="button" role="tab" aria-selected={open === l} className="record-tab" title={l.meaning} data-link={l.link} data-shows={l.shows} onClick={() => setPicked(l.link)}>
            {label(l.link)} <span className="count">{formatNumber(l.count)}</span>
          </button>
        ))}
        {map ? (
          <button type="button" role="tab" aria-selected={!open} className="record-tab record-map" onClick={() => setPicked(MAP)}>
            <IconAffiliate size={16} aria-hidden="true" /> {t("Map")}
          </button>
        ) : null}
      </div>
      {open ? <LinkedRows key={open.link} r={r} me={me} object={object} link={open} onSignedOut={onSignedOut} /> : (
        <div role="region" aria-label={t("Neighbourhood")}>
          <RecordGraph me={me} object={object} onSignedOut={onSignedOut} />
        </div>
      )}
    </section>
  );
}

const MAP = "map:";

/** One link's first records with their type's own columns, read as a list in Explore is. As the record stood on a date,
 * or for a link to several types, there are only their names. */
function LinkedRows({ r, me, object, link, onSignedOut }: { r: SemanticObject; me: Me; object: string; link: SemanticLink; onSignedOut: () => void }) {
  const type = r.as_of ? undefined : me.catalog.types.find((x) => x.name === link.to);
  const inSheet = useSheet();
  const most = usePhone() ? MOST_ROWS_PHONE : MOST_ROWS;
  const read = useLoad<{ records: Listed[] }>(
    () => (type ? listPage({ type: type.name, via: { type: typeOf(object), ids: [idOf(object)], link: link.link } }, { fields: type.key_properties, limit: most, offset: 0 }) : Promise.resolve({ records: [] })),
    [object, link.link, type?.name, link.count, most],
    onSignedOut,
    type ? { live: { kinds: ["records", "runs"], types: [type.name] } } : undefined,
  );
  if (type && !read.data) return read.problem ? <Problem className="block-foot">{read.problem}</Problem> : <Loading as="table" n={4} />;
  const since = new Map(link.first.map((f) => [f.object, f.from?.since]));
  const rows: Listed[] = type ? read.data!.records : link.first.map((f) => ({ object: f.object, title: f.title, fields: {} }));
  const own = plainText(r.identity.title);
  // A column with nothing in it, or with this record's own name on every row, says nothing here.
  const said = (path: string) => rows.some((row) => row.fields[path] !== null && row.fields[path] !== undefined && row.fields[path] !== "" && (!own || plainText(row.fields[path]) !== own));
  const cols: Col<Listed>[] = [
    { key: "title", label: type ? label(type.title) : t("Record"), said: Boolean(type), cell: (row) => <Value value={row.title} /> },
    ...(type ? type.key_properties.filter(said).slice(0, MOST_COLUMNS).map((path): Col<Listed> => {
      const m = resolve(me, type, path);
      return { key: path, label: columnLabel(path, m?.unit), said: true, number: isNumericKind(kindOf(m)), cell: (row) => <Value value={row.fields[path]} unit={m?.unit} values={m?.values} /> };
    }) : [
      { key: "type", label: t("Type"), cell: (row: Listed) => typeLabel(typeOf(row.object)) },
      ...(link.first.some((f) => f.from?.since) ? [{ key: "since", label: t("Since"), cell: (row: Listed) => (since.get(row.object) ? formatDate(since.get(row.object)!) : null) }] : []),
    ]),
  ];
  const all = link.to ? plural(link.count, lower(typeLabel(link.to)), lower(typePlural(link.to))) : plural(link.count, t("record"), t("records"));
  return (
    <>
      <div className="record-linked">
        <RowsTable rows={rows} cols={cols} rowKey={(row) => row.object} rowName={(row) => plainText(row.title) || idOf(row.object)} open={inSheet} onOpen={(row) => openSheet(row.object)} empty={t("No {many} yet.", { many: t("records") })} />
      </div>
      {type && link.count > rows.length ? (
        <Link className="block-more" href={`/explore/${typeOf(object)}/${encodeURIComponent(idOf(object))}/${link.link}`} aria-label={t("Open the {name} in Explore", { name: all })}>
          {t("All {name}", { name: all })}
        </Link>
      ) : link.count > rows.length ? <p className="meta block-foot">{t("{n} of {all}", { n: formatNumber(rows.length), all: formatNumber(link.count) })}</p> : null}
    </>
  );
}
