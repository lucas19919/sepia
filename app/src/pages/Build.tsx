// Build's Ontology: the live model's types, the changes waiting on it and its versions. A type the reader can't read is
// faded, with nothing counted.

import { useEffect, useState } from "react";
import { IconAffiliate } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { useApps } from "../apps";
import { formatNumber, label, typePlural } from "../format";
import { usePhone } from "../phone";
import { BuildShell, isRestricted, Restricted } from "../components/BuildTabs";
import { RowsTable, type Col } from "../components/RowsTable";
import { useTypeGlyphs } from "../components/TypeIcon";
import { DescribeChange } from "../components/DescribeChange";
import { SheetDrop, useSheetDrop } from "../components/SheetDrop";
import { Button, Problem, Segmented } from "../ui";
import { ModelMap } from "../components/ModelMap";
import { needWords, typePath, type ModelMap as Model } from "./Model";
import { OntologyChanges, OntologyVersions } from "./ChangeList";
import { type Changes, useTool } from "./ChangeShared";
import { t } from "../i18n";
import { Loading } from "../components/Loading";

type View = "types" | "map" | "changes" | "versions";

/** Where each of Ontology's views is. Types is the page itself. */
function ontologyPath(view: View): string {
  return view === "types" ? "/build/model" : `/build/model?view=${view}`;
}

/** Ontology. `describing` opens Prompt a change over it, for `/build/grow`, where describing a change was a page. */
export function OntologyPage({ me, onSignedOut, view: given, describing }: { me: Me; onSignedOut: () => void; view?: View; describing?: boolean }) {
  const search = useSearch();
  const phone = usePhone();
  const asked = search.get("view");
  const view: View = given ?? (asked === "changes" || asked === "versions" || (asked === "map" && !phone) ? asked : "types");
  // A type was once opened here, at ?type=, so an old link opens its page now.
  const old = search.get("type");
  useEffect(() => {
    if (old) replace(typePath(old));
  }, [old]);

  const mapRead = useLoad<Model | { restricted: true }>(
    {
      key: "model_map",
      load: () =>
        (tool("model_map", {}) as Promise<Model>).catch((err) => {
          if (isRestricted(err)) return { restricted: true as const };
          throw err;
        }),
    },
    [],
    onSignedOut,
  );
  const changes = useTool<Changes>("changes", {}, "changes", onSignedOut);
  // A spreadsheet dropped anywhere on Ontology opens the spreadsheet drop.
  const [dropped, setDropped] = useState<File[]>();
  const drop = useSheetDrop(setDropped);

  if (mapRead.data && "restricted" in mapRead.data) return <Restricted needs="model" />;
  if (changes.refused === "not_a_model_manager") return <Restricted needs="model" />;
  const map = mapRead.data && !("restricted" in mapRead.data) ? mapRead.data : undefined;
  // An empty workspace has no model to change yet: its first one is drafted from what's connected on Sources.
  const empty = Boolean(map) && !me.catalog.types.some((type) => !type.builtin);
  const waiting = changes.data?.waiting.length ?? 0;

  return (
    <BuildShell
      at="ontology"
      list={view === "types" || view === "map"}
      over={map && drop.over}
      drop={map ? drop.props : undefined}
      title={t("Ontology")}
      loaded={Boolean(map || mapRead.problem)}
      actions={
        empty ? (
          <Link className="btn primary" href="/build/data">{t("Connect a system")}</Link>
        ) : map ? (
          <>
            {phone || (view !== "types" && view !== "map") ? null : <Button aria-pressed={view === "map"} icon={<IconAffiliate size={16} aria-hidden="true" />} label={t("Map")} onClick={() => navigate(ontologyPath(view === "map" ? "types" : "map"))} />}
            <DescribeChange me={me} startOpen={describing && Boolean(changes.data)} onStarted={changes.reload} />
          </>
        ) : null
      }
    >
      <Problem className="mb-4">{mapRead.problem}</Problem>
      {!map && !mapRead.problem ? <Loading as="rows" card /> : null}
      {map ? (
        <>
          <div className="connect-filter">
            <Segmented
              views
              aria-label={t("Show")}
              value={view === "map" ? "types" : view}
              onChange={(v) => navigate(ontologyPath(v))}
              options={[
                { value: "types", label: t("Types") },
                { value: "changes", label: <>{t("Changes")}{waiting ? <span className="build-seg-n" data-waiting={waiting}>{waiting}</span> : null}</> },
                { value: "versions", label: t("Versions") },
              ]}
            />
          </div>
          {view === "types" ? <TypeRows me={me} map={map} /> : null}
          {view === "map" ? <ModelMap me={me} map={map} /> : null}
          {view === "changes" ? <OntologyChanges me={me} onSignedOut={onSignedOut} found={changes} /> : null}
          {view === "versions" ? <OntologyVersions me={me} found={changes} /> : null}
        </>
      ) : null}
      {dropped ? <SheetDrop files={dropped} onClose={() => { setDropped(undefined); changes.reload(); mapRead.reload(); }} /> : null}
    </BuildShell>
  );
}

/** A system's name as a heading: `supplier_comms` reads "Supplier comms", and `erp` reads "ERP". */
const sourceName = (name: string) => (name.length <= 3 ? name.toUpperCase() : label(name));

/** Every type in a table, under where it comes from: what it is, the types it's linked to, what it takes to see it and
 * how many records it has. */
function TypeRows({ me, map }: { me: Me; map: Model }) {
  const glyphOf = useTypeGlyphs(me);
  const apps = useApps();
  const { types, links } = map;
  const meaning = new Map(me.catalog.types.map((x) => [x.name, x.meaning]));
  const appOf = new Map((apps ?? []).flatMap((app) => Object.values(app.types).map((name) => [name, app.name])));
  const linked = (name: string) => [...new Set(links.flatMap((l) => (l.from === name ? [l.to] : l.to === name ? [l.from] : [])))].map(typePlural).join(", ");
  const cols: Col<Model["types"][number]>[] = [
    {
      key: "name",
      label: t("Name"),
      by: (x) => typePlural(x.name),
      cell: (x) => {
        const Glyph = glyphOf(x.name);
        return <><Glyph size={14} aria-hidden="true" />{x.withheld ? typePlural(x.name) : <Link href={typePath(x.name)}>{typePlural(x.name)}</Link>}</>;
      },
    },
    { key: "meaning", label: t("Meaning"), cell: (x) => <span className="same" title={meaning.get(x.name)}>{meaning.get(x.name)}</span> },
    { key: "linked", label: t("Linked to"), cell: (x) => <span title={linked(x.name)}>{linked(x.name)}</span> },
    { key: "needs", label: t("Clearance"), by: (x) => needWords(x.needs), cell: (x) => needWords(x.needs) },
    { key: "records", label: t("Records"), number: true, by: (x) => (x.withheld ? undefined : x.records ?? 0), cell: (x) => (x.withheld ? null : formatNumber(x.records ?? 0)) },
  ];
  return <RowsTable label={t("Types")} fill rows={types} cols={cols} rowKey={(x) => x.name} rowName={(x) => typePlural(x.name)} group={(x) => x.sources?.map(sourceName).join(", ") || appOf.get(x.name) || "Sepia"} attr="data-type" onOpen={(x) => (x.withheld ? undefined : navigate(typePath(x.name)))} empty={t("No types yet.")} />;
}
