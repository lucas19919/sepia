// Build's Ontology: the live model's types, a card for each system or app they come from, beside what's changing in the
// model and its latest versions. All its changes and all its versions are lists inside it. A type the reader can't read
// is only named, with what it takes to read it.

import { useEffect, useState } from "react";
import { IconAffiliate, IconApps, IconGitCommit, IconGitPullRequest, IconHelpCircle, IconLock } from "@tabler/icons-react";
import type { Me } from "../api";
import { useLoad, type Loaded } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { useApps } from "../apps";
import { firstSentence, formatNumber, label, typeLabel, typePlural, whenWords } from "../format";
import { usePhone } from "../phone";
import { modelChanges, modelGaps, modelMap } from "../reads";
import { BuildShell, isConnectorRequest, Restricted } from "../components/BuildTabs";
import type { GapGroup } from "../components/Gaps";
import { Item } from "../components/Lately";
import { ListBar, optionsOf, type Picks } from "../components/ListBar";
import { Loading, LoadingCard, LoadingFront } from "../components/Loading";
import { ModelMap } from "../components/ModelMap";
import { DescribeChange } from "../components/DescribeChange";
import { SheetDrop, useSheetDrop } from "../components/SheetDrop";
import { sorted } from "../files";
import { toUploads } from "./Uploads";
import { useTypeGlyphs } from "../components/TypeIcon";
import { WayLine } from "../components/WayLine";
import { Badge, Button, EmptyState, Problem } from "../ui";
import { needWords, typePath, type MapType } from "./Model";
import { OntologyChanges, OntologyVersions, startedLine } from "./ChangeList";
import { who, type Changes } from "./ChangeShared";
import { t } from "../i18n";

type View = "types" | "map" | "changes" | "versions";

/** Where each of Ontology's views is. The types are the page itself. */
function ontologyPath(view: View): string {
  return view === "types" ? "/build/model" : `/build/model?view=${view}`;
}

/** Ontology. `describing` opens Prompt a change over it, for `/build/grow`, where describing a change was a page. */
export function OntologyPage({ me, onSignedOut, view: given, describing }: { me: Me; onSignedOut: () => void; view?: View; describing?: boolean }) {
  const search = useSearch();
  const phone = usePhone();
  const asked = search.get("view");
  const view: View = given ?? (asked === "changes" || asked === "versions" || (asked === "map" && !phone) ? asked : "types");
  // A link that names a type, as ?type=, opens the type's page.
  const old = search.get("type");
  useEffect(() => {
    if (old) replace(typePath(old));
  }, [old]);

  const mapRead = useLoad(modelMap, [], onSignedOut);
  const changes = useLoad(modelChanges, [], onSignedOut);
  const gapsRead = useLoad(modelGaps, [], onSignedOut);
  const apps = useApps();
  const [text, setText] = useState("");
  const [picks, setPicks] = useState<Picks>({});
  // Spreadsheets dropped anywhere on Ontology open the spreadsheet drop, and with a document among them, all go to Uploads.
  const [dropped, setDropped] = useState<File[]>();
  const drop = useSheetDrop((files) => void sorted(files).then(({ documents, sheets }) => (documents.length ? toUploads(files) : setDropped(sheets))));

  if (mapRead.data && "restricted" in mapRead.data) return <Restricted needs="model" />;
  if (changes.refused === "not_a_model_manager") return <Restricted needs="model" />;
  const map = mapRead.data && !("restricted" in mapRead.data) ? mapRead.data : undefined;
  // An empty workspace has no model to change yet: its first one is drafted from what's connected on Sources.
  const empty = Boolean(map) && !me.catalog.types.some((type) => !type.builtin);

  // A type comes from the systems it's read from, from the app that brought it, or from Sepia itself.
  const appOf = new Map((apps ?? []).flatMap((app) => Object.values(app.types).map((name) => [name, app.name])));
  const originOf = (x: MapType) => x.sources?.map(sourceName).join(", ") || appOf.get(x.name) || "Sepia";
  const types = map?.types ?? [];
  const has = (id: string, value: string) => !picks[id]?.length || picks[id].includes(value);
  const kept = types.filter((x) => has("from", originOf(x)) && has("needs", needWords(x.needs)));
  // By name, or where none has such a name, by what the types mean.
  const words = text.trim().toLowerCase();
  const says = (...texts: (string | undefined)[]) => texts.some((s) => s?.toLowerCase().includes(words));
  const named = kept.filter((x) => says(x.name, typePlural(x.name), typeLabel(x.name)));
  const shown = named.length ? named : kept.filter((x) => says(x.meaning));

  const settled = (read: Loaded<unknown>) => read.data !== undefined || Boolean(read.problem);
  const besideKnown = settled(changes) && settled(gapsRead);
  const gaps = (gapsRead.data?.open ?? []).filter((g) => !isConnectorRequest(g));
  const inProgress = besideKnown && changes.data ? <InProgress me={me} changes={changes.data.waiting} gaps={gaps} /> : null;
  const versions = !besideKnown ? <LoadingCard name={t("Versions")} /> : changes.data ? <LatestVersions me={me} versions={changes.data.versions} /> : null;
  const cards = shown.length ? <TypeCards me={me} types={shown} originOf={originOf} /> : <section className="card"><EmptyState>{types.length ? t("No type matches.") : t("No types yet.")}</EmptyState></section>;

  return (
    <BuildShell
      at="ontology"
      list={view === "map" || view === "versions"}
      over={map && drop.over}
      drop={map ? drop.props : undefined}
      title={view === "changes" ? t("Changes") : view === "versions" ? t("Versions") : t("Ontology")}
      loaded={Boolean((map && besideKnown) || mapRead.problem)}
      mark={
        view === "types" && !empty ? (
          <ListBar
            text={text}
            onText={setText}
            placeholder={t("Find a type")}
            picks={picks}
            onPicks={setPicks}
            groups={[
              { id: "from", name: t("From"), options: optionsOf(types, originOf, (name) => name) },
              { id: "needs", name: t("Who can see it"), options: optionsOf(types, (x) => needWords(x.needs), (needs) => needs) },
            ]}
          />
        ) : null
      }
      actions={
        empty ? (
          <Link className="btn primary" href="/build/data">{t("Connect a system")}</Link>
        ) : map && view !== "versions" ? (
          <>
            {phone || view === "changes" ? null : <Button aria-pressed={view === "map"} icon={<IconAffiliate size={16} aria-hidden="true" />} label={t("Map")} onClick={() => navigate(ontologyPath(view === "map" ? "types" : "map"))} />}
            <DescribeChange me={me} startOpen={describing && Boolean(changes.data)} onStarted={changes.reload} />
          </>
        ) : null
      }
    >
      <Problem className="mb-4">{mapRead.problem ?? (view === "types" ? changes.problem : undefined)}</Problem>
      {!map && !mapRead.problem ? view === "types" ? <LoadingFront of="ontology" /> : <Loading as={view === "changes" ? "rows" : "table"} card={view === "changes"} /> : null}
      {map && view === "types" ? (
        phone ? (
          <div className="cards">{words ? null : inProgress}{cards}{versions}</div>
        ) : (
          <div className="page-columns">
            {cards}
            <aside className="cards">{inProgress}{versions}</aside>
          </div>
        )
      ) : null}
      {map && view === "map" ? <ModelMap me={me} map={map} /> : null}
      {map && view === "changes" ? <OntologyChanges me={me} onSignedOut={onSignedOut} found={changes} /> : null}
      {map && view === "versions" ? <OntologyVersions me={me} found={changes} /> : null}
      {dropped ? <SheetDrop files={dropped} onClose={() => { setDropped(undefined); changes.reload(); mapRead.reload(); }} /> : null}
    </BuildShell>
  );
}

/** A system's name as a heading: `supplier_comms` reads "Supplier comms", and `erp` reads "ERP". */
const sourceName = (name: string) => (name.length <= 3 ? name.toUpperCase() : label(name));

/** The types in a card for each system or app they come from. A line says what its type means, how many rules and
 * actions it has, which lead to them, and how many records there are. */
function TypeCards({ me, types, originOf }: { me: Me; types: MapType[]; originOf: (type: MapType) => string }) {
  const glyphOf = useTypeGlyphs(me);
  const meaning = new Map(me.catalog.types.map((x) => [x.name, x.meaning]));
  const line = (x: MapType) => {
    const Glyph = glyphOf(x.name);
    const logic = `${typePath(x.name)}?tab=logic`;
    return (
      <WayLine
        key={x.name}
        icon={<Glyph size={16} aria-hidden="true" />}
        href={x.withheld ? undefined : typePath(x.name)}
        name={typePlural(x.name)}
        note={firstSentence(meaning.get(x.name) ?? x.meaning ?? "")}
        signals={[
          { rule: "rules", count: x.rules ?? 0, words: x.rules === 1 ? t("rule") : t("rules"), href: logic },
          { rule: "actions", count: x.actions ?? 0, words: x.actions === 1 ? t("action") : t("actions"), href: logic },
        ].filter((part) => part.count)}
        tag={x.withheld ? <span className="ontology-lock"><IconLock size={12} aria-hidden="true" />{needWords(x.needs)}</span> : null}
        end={x.withheld ? null : formatNumber(x.records ?? 0)}
        data-type={x.name}
      />
    );
  };
  return (
    <section className="cards" aria-label={t("Types")}>
      {[...new Set(types.map(originOf))].map((origin) => (
        <section key={origin} className="card explore-side" aria-label={origin}>
          <div className="explore-part">
            <h2>{origin}</h2>
            <div className="rows">{types.filter((x) => originOf(x) === origin).map(line)}</div>
          </div>
        </section>
      ))}
    </section>
  );
}

/** How many changes, and how many versions, stand beside the types. */
const FIRST = 5;

/** What waits to be changed: the changes in progress, then what people and agents found missing. */
function InProgress({ me, changes, gaps }: { me: Me; changes: Changes["waiting"]; gaps: GapGroup[] }) {
  const all = changes.length + gaps.length;
  if (!all) return null;
  const shown = [
    ...changes.map((w) => (
      <Link key={w.name} className="explore-item" href={`/build/changes/${encodeURIComponent(w.name)}`}>
        <Item
          icon={<IconGitPullRequest size={16} aria-hidden="true" />}
          title={w.title}
          sub={startedLine(me, w)}
          count={w.working ? <Badge>{t("Drafting")}</Badge> : <Badge tone="decide">{t("Review")}</Badge>}
        />
      </Link>
    )),
    ...gaps.map((g) => (
      <Link key={g.key} className="explore-item" href={ontologyPath("changes")}>
        <Item icon={<IconHelpCircle size={16} aria-hidden="true" />} title={g.title} sub={[t("Gap"), ...(g.type ? [typeLabel(g.type)] : [])].join(" · ")} />
      </Link>
    )),
  ].slice(0, FIRST);
  return (
    <section className="card explore-side" aria-label={t("Changes")}>
      <div className="explore-part">
        <h2>{t("Changes")}</h2>
        {shown}
        <Link className="home-all" href={ontologyPath("changes")}>{t("All {n}", { n: formatNumber(all) })}</Link>
      </div>
    </section>
  );
}

/** The latest versions the model has been, the live one said. */
function LatestVersions({ me, versions }: { me: Me; versions: Changes["versions"] }) {
  if (!versions.length) return null;
  return (
    <section className="card explore-side" aria-label={t("Versions")}>
      <div className="explore-part">
        <h2>{t("Versions")}</h2>
        {versions.slice(0, FIRST).map((v) => (
          <Link key={v.number} className="explore-item" href={v.change ? `/build/changes/${encodeURIComponent(v.change)}` : ontologyPath("versions")}>
            <Item
              icon={v.kind === "app" ? <IconApps size={16} aria-hidden="true" /> : <IconGitCommit size={16} aria-hidden="true" />}
              title={v.title}
              sub={[`v${v.number}`, ...(v.live ? [t("Live")] : v.latest ? [t("Pending sync")] : []), v.published_by === me.id ? t("You") : who(me, v.published_by)].join(" · ")}
              count={whenWords(v.published_at)}
            />
          </Link>
        ))}
        <Link className="home-all" href={ontologyPath("versions")}>{t("All {n}", { n: formatNumber(versions.length) })}</Link>
      </div>
    </section>
  );
}
