// Build -> Ontology: the live model's types, the
// changes waiting on it and the versions it has been, behind one switch. A type opens on a page of its own
// (`TypePage`). A type the reader can't read is faded, with what it needs and nothing counted. Changes are prompted from
// the head, and a small one that only adds is approved right on its card (`ChangeList.tsx`). A spreadsheet dropped on it
// opens the spreadsheet drop (`SheetDrop.tsx`). The SDK is downloaded from
// External tools.

import { useEffect, useState } from "react";
import { IconChevronRight } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { plural, typePlural } from "../format";
import { BuildShell, isRestricted, Restricted } from "../components/BuildTabs";
import { TypeIcon } from "../components/TypeIcon";
import { DescribeChange } from "../components/DescribeChange";
import { SheetDrop, useSheetDrop } from "../components/SheetDrop";
import { Segmented } from "../ui";
import { needWords, typePath, type ModelMap } from "./Model";
import { OntologyChanges, OntologyVersions } from "./ChangeList";
import { type Changes, useTool } from "./ChangeShared";
import { t } from "../i18n";

type View = "types" | "changes" | "versions";

/** Where each of Ontology's views is. Types is the page itself. */
export function ontologyPath(view: View): string {
  return view === "types" ? "/build/model" : `/build/model?view=${view}`;
}

/** Ontology. `describing` opens Prompt a change over it, for `/build/grow`, where describing a change was a page. */
export function OntologyPage({ me, onSignedOut, view: given, describing }: { me: Me; onSignedOut: () => void; view?: View; describing?: boolean }) {
  const search = useSearch();
  const asked = search.get("view");
  const view: View = given ?? (asked === "changes" || asked === "versions" ? asked : "types");
  // A type was once opened here, at ?type=, so an old link opens its page now.
  const old = search.get("type");
  useEffect(() => {
    if (old) replace(typePath(old));
  }, [old]);

  const mapRead = useLoad<ModelMap | { restricted: true }>(
    {
      key: "model_map",
      load: () =>
        (tool("model_map", {}) as Promise<ModelMap>).catch((err) => {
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
      title={t("Ontology")}
      narrow
      loaded={Boolean(map || mapRead.problem)}
      actions={
        empty ? (
          <Link className="btn primary" href="/build/data">{t("Connect a system")}</Link>
        ) : map ? (
          <DescribeChange me={me} startOpen={describing && Boolean(changes.data)} onStarted={changes.reload} />
        ) : null
      }
    >
      {mapRead.problem ? <p className="problem mb-4" role="alert">{mapRead.problem}</p> : null}
      {!map && !mapRead.problem ? <p className="quiet small">{t("Loading…")}</p> : null}
      {map ? (
        <div className={drop.over ? "build-body sd-over" : "build-body"} {...drop.props} data-drop="">
          <Segmented
            aria-label={t("Show")}
            value={view}
            onChange={(v) => navigate(ontologyPath(v))}
            options={[
              { value: "types", label: t("Types") },
              { value: "changes", label: <>{t("Changes")}{waiting ? <span className="build-seg-n" data-waiting={waiting}>{waiting}</span> : null}</> },
              { value: "versions", label: t("Versions") },
            ]}
          />
          {view === "types" ? <TypeRows me={me} types={map.types} /> : null}
          {view === "changes" ? <OntologyChanges me={me} onSignedOut={onSignedOut} found={changes} /> : null}
          {view === "versions" ? <OntologyVersions me={me} found={changes} /> : null}
        </div>
      ) : null}
      {dropped ? <SheetDrop files={dropped} onClose={() => { setDropped(undefined); changes.reload(); mapRead.reload(); }} /> : null}
    </BuildShell>
  );
}

/** Each type in one line: its name, how many records, and where they come from. */
function TypeRows({ me, types }: { me: Me; types: ModelMap["types"] }) {
  if (!types.length) return <p className="soft">{t("No types yet.")}</p>;
  return (
    <div className="card rows" aria-label={t("Types")}>
      {types.map((type) =>
        type.withheld ? (
          // Withheld: named with what it needs, and nothing counted.
          <div key={type.name} className="row build-row build-held" data-type={type.name} data-withheld="">
            <TypeIcon me={me} type={type.name} size={24} />
            <span className="grow">
              <span className="row-title">{typePlural(type.name)}</span>
              <span className="row-sub">{t("Requires {needs}", { needs: needWords(type.needs) })}</span>
            </span>
          </div>
        ) : (
          <Link key={type.name} className="row build-row" data-type={type.name} href={typePath(type.name)}>
            <TypeIcon me={me} type={type.name} size={24} />
            <span className="grow">
              <span className="row-title">{typePlural(type.name)}</span>
              <span className="row-sub">
                {[plural(type.records ?? 0, t("record"), t("records")), type.sources?.length ? t("from {sources}", { sources: type.sources.join(", ") }) : ""].filter(Boolean).join(" · ")}
              </span>
            </span>
            <IconChevronRight size={16} className="meta" aria-hidden="true" />
          </Link>
        ),
      )}
    </div>
  );
}
