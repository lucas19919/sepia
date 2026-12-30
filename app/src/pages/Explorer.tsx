// Explore's front page: the types the reader may read, a search that narrows them, and on Enter the records and documents
// it finds.

import { useEffect, useState, type ReactNode } from "react";
import { IconChevronDown, IconChevronRight, IconList, IconPin } from "@tabler/icons-react";
import { searchIsComing, tool, type KeptList, type Me, type SharedDossier, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { Link, replace, useSearch } from "../router";
import { ago, formatNumber, label, lower, plural, typeLabel, typeOf, typePlural } from "../format";
import { t } from "../i18n";
import { setHref } from "../listquery";
import { Moves } from "../components/Moves";
import { RecordTitle, SheetLink, Withheld } from "../components/Value";
import { fromWords, setWords } from "../components/SetPath";
import { useCounts } from "../components/ExploreFrame";
import { TypeIcon, useTypeGlyphs } from "../components/TypeIcon";
import { DocumentReader, docName, type DocToRead } from "../components/Documents";
import { RETIRED_TYPES } from "../spaces";
import { Badge, PageHead, Problem, SearchField } from "../ui";
import { plainText } from "../values";
import { Item, listPath } from "../components/Lately";
import { type Lately, exploreLately, exploreLists } from "../reads";

type Found = { object: string; title: unknown };

/** What a document or an email says that a search found: a document's has its citation, and an email's its thread. */
type Said = { title: unknown; text: { untrusted_text: string }; citation?: string; document_id?: string; filename?: unknown; source?: string; page?: number; page_count?: number; object?: string; at?: string };

/** What a search found, by type, in the order each type first came up. */
function groups(results: Found[]): [string, Found[]][] {
  const byType = new Map<string, Found[]>();
  for (const r of results) {
    const typeName = typeOf(r.object);
    byType.set(typeName, [...(byType.get(typeName) ?? []), r]);
  }
  return [...byType];
}

/** The first sentence of what a type means, which its row shows. */
const firstSentence = (meaning: string) => meaning.trim().split(/(?<=[.!?])\s/)[0] ?? "";

function ListItem({ list }: { list: KeptList }) {
  const icon = list.pinned ? <IconPin size={16} aria-hidden="true" /> : <IconList size={16} aria-hidden="true" />;
  if (list.withheld) {
    return (
      <div className="explore-item">
        <Item icon={icon} title={<Withheld />} sub={t("Shared by {name}", { name: list.owner })} said={false} />
      </div>
    );
  }
  const type = list.type ? typePlural(list.type) : "";
  const sub = list.mine ? (list.pinned ? `${type} · ${t("Pinned to Home")}` : type) : `${type} · ${list.owner}`;
  const count = list.total !== undefined ? formatNumber(list.total) : list.problem ? t("Error") : "";
  return (
    <Link className="explore-item" href={listPath(list)}>
      <Item icon={icon} title={list.title} sub={sub} count={count} />
    </Link>
  );
}

function SetItem({ me, entry }: { me: Me; entry: Lately["sets"][number] }) {
  const from = entry.from ?? undefined;
  const Glyph = useTypeGlyphs(me)(entry.set.type);
  const title: ReactNode =
    from?.space === "dossier" && from.object && from.link ? (
      <>
        {plural(entry.total, lower(typeLabel(entry.set.type)), lower(typePlural(entry.set.type)))} {t("of")} <RecordTitle object={from.object} />
      </>
    ) : (
      setWords(entry.set)
    );
  const carried = from?.space && from.space !== "explore";
  return (
    <Link className="explore-item" href={setHref(entry.set, from ? { space: from.space, object: from.object, link: from.link } : undefined)}>
      <Item icon={<Glyph size={16} aria-hidden="true" />} title={title} sub={carried ? `${fromWords(from)} · ${ago(entry.at)}` : ago(entry.at)} count={formatNumber(entry.total)} />
    </Link>
  );
}

/** A part of the card beside the types, under its small heading. A part with nothing in it isn't drawn. */
function Part({ name, count, children }: { name: string; count?: number; children: ReactNode }) {
  return (
    <section className="explore-part" aria-label={name}>
      <h2>
        {name}
        {count !== undefined ? <span className="num">{formatNumber(count)}</span> : null}
      </h2>
      {children}
    </section>
  );
}

/** Sepia's own types, folded away until opened. Whether they're open is kept in this browser. */
const SYSTEM_OPEN = "sepia.explore.system";

interface Answer {
  results: Found[];
  passages?: Said[];
  /** Whether this is only what the words found, since a model is still being loaded, and what was asked. */
  loading?: boolean;
  asked?: string;
}

export function Explorer({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  // A record search is kept in the address, so it survives a reload and the back button. What's typed narrows the
  // types at once; Enter searches the records.
  const asked = (useSearch().get("search") ?? "").trim();
  const [typed, setTyped] = useState(asked);
  useEffect(() => setTyped(asked), [asked]);
  const search = (words: string) => replace(words ? `/explore?search=${encodeURIComponent(words)}` : "/explore");

  // While the search's models are still being loaded, what the words alone find shows first, and then the whole answer.
  const byWords = useLoad<Answer>(() => (asked ? tool("search", { query: asked, wait: false }).then((found) => ({ ...found, asked })) : Promise.resolve({ results: [] })), [asked], onSignedOut);
  const more = !!byWords.data?.loading && byWords.data.asked === asked;
  const whole = useLoad<Answer | undefined>(() => (more ? tool("search", { query: asked }) : Promise.resolve(undefined)), [asked, more], onSignedOut);
  const found = more && whole.data ? whole.data : byWords.data;
  const searching = byWords.loading || (more && !whole.data && !whole.problem);
  const [reading, setReading] = useState<DocToRead | null>(null);
  const types = me.catalog.types;
  const counts = useCounts();
  const glyphOf = useTypeGlyphs(me);
  // The firm's types come first. Sepia's own, such as decisions and agents, are the same in every model. Boards and cases
  // are Sepia's own too, but their spaces were taken out, so Explore doesn't offer them.
  const firms = types.filter((type) => !type.builtin);
  const own = types.filter((type) => type.builtin && !RETIRED_TYPES.includes(type.name));
  const words = typed.trim().toLowerCase();
  const matches = (type: TypeInfo) => !words || [type.name, typePlural(type.name), typeLabel(type.name), type.meaning].some((s) => s?.toLowerCase().includes(words));
  const shown = firms.filter(matches);
  const ownShown = own.filter(matches);
  const [systemOpen, setSystemOpen] = useState(() => localStorage.getItem(SYSTEM_OPEN) === "open");
  const foldSystem = () => {
    localStorage.setItem(SYSTEM_OPEN, systemOpen ? "closed" : "open");
    setSystemOpen(!systemOpen);
  };

  const person = me.kind === "person";
  const lists = useLoad<{ lists: KeptList[]; dossiers?: SharedDossier[] }>(() => (person ? exploreLists() : Promise.resolve({ lists: [] })), [person], onSignedOut);
  const lately = useLoad<Lately>(() => (person ? exploreLately() : Promise.resolve({ records: [], sets: [] })), [person], onSignedOut);
  const carried = (lately.data?.sets ?? []).filter((s) => s.from?.space && s.from.space !== "explore");
  const opened = (lately.data?.sets ?? []).filter((s) => !s.from?.space || s.from.space === "explore");
  const mine = (lists.data?.lists ?? []).filter((l) => l.mine);
  const theirs = (lists.data?.lists ?? []).filter((l) => !l.mine);
  const dossiers = lists.data?.dossiers ?? [];
  const recent = (lately.data?.records.length ?? 0) + opened.length;
  const anything = mine.length + theirs.length + dossiers.length + recent + carried.length > 0 || !!lists.problem;

  return (
    <div className="page">
      <PageHead
        title={t("Explore")}
        count={firms.length ? plural(firms.length, t("type"), t("types")) : undefined}
      />
      {firms.length ? (
        <SearchField
          className="explore-find"
          value={typed}
          placeholder={t("Find a type or a record")}
          onFocus={searchIsComing}
          onChange={(text) => {
            setTyped(text);
            // A search already shown goes once the words are taken away.
            if (!text.trim() && asked) search("");
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") search(typed.trim());
            if (e.key === "Escape") {
              setTyped("");
              search("");
            }
          }}
        >
          {words && words !== asked.toLowerCase() ? <span className="meta nowrap">{t("Enter searches records")}</span> : null}
        </SearchField>
      ) : null}

      <div className={`page-columns${person && anything ? "" : " alone"}`}>
        <div className="min-w-0">
          {asked ? (
            <section className="explore-found" aria-label={t("Found for {name}", { name: asked })}>
              <Problem>{byWords.problem ?? whole.problem}</Problem>
              {found && found.results.length === 0 && !found.passages?.length && !searching ? <p className="explore-none">{t("No matches.")}</p> : null}
              {found && found.results.length > 0
                ? groups(found.results).map(([typeName, results]) => (
                    // What a search found of one type is a set: it opens as a list, and the copilot and actions take it whole.
                    <div key={typeName} className="card found-group" aria-label={typePlural(typeName)} role="group">
                      <Moves
                        me={me}
                        target={{ kind: "set", type: typeName, objects: results.map((r) => r.object), from: { space: "search" } }}
                        row="found-head"
                        lead={
                          <h3 className="found-type grow">
                            {typePlural(typeName)} <span className="num">{formatNumber(results.length)}</span>
                          </h3>
                        }
                        onActed={byWords.reload}
                      />
                      <div className="rows">
                        {results.map((r) => (
                          <SheetLink key={r.object} object={r.object} className="row">
                            <span className="grow">{plainText(r.title) || r.object}</span>
                          </SheetLink>
                        ))}
                      </div>
                    </div>
                  ))
                : null}
              {found?.passages?.length ? (
                <div className="card found-group" aria-label={t("In documents and email")} role="group">
                  <div className="found-head">
                    <h3 className="found-type grow">{t("In documents and email")}</h3>
                  </div>
                  <div className="rows">
                    {found.passages.map((p, i) => {
                      const said = (
                        <span className="grow min-w-0">
                          <span className="row-title">{docName(p) || t("Email")}</span>
                          <span className="row-sub found-said" data-said>{p.text.untrusted_text}</span>
                        </span>
                      );
                      return p.document_id ? (
                        <button
                          key={p.citation}
                          type="button"
                          className="row"
                          onClick={() => setReading({ id: p.document_id!, filename: p.filename, title: p.title, source: p.source ?? "", page_count: p.page_count ?? 1 })}
                        >
                          {said}
                          <span className="soft nowrap">{t("Page {n}", { n: p.page ?? 1 })}</span>
                        </button>
                      ) : (
                        <SheetLink key={`${p.object} ${i}`} object={p.object ?? ""} className="row">
                          {said}
                          <span className="soft nowrap">{t("Email")}</span>
                        </SheetLink>
                      );
                    })}
                  </div>
                </div>
              ) : null}
            </section>
          ) : null}
          {reading ? <DocumentReader doc={reading} asked={asked} onClose={() => setReading(null)} /> : null}

          {shown.length ? (
            <div className="card explore-types" aria-label={t("Types")}>
              {shown.map((type) => {
                const n = counts?.types[type.name];
                const top = counts?.signals.find((s) => s.type === type.name);
                return (
                  <Link key={type.name} className="explore-type" href={`/explore/${encodeURIComponent(type.name)}`} data-type={type.name}>
                    <TypeIcon me={me} type={type.name} size={32} />
                    <span className="explore-type-name">
                      <b>{typePlural(type.name)}</b>
                      {type.meaning ? <span data-said>{firstSentence(type.meaning)}</span> : null}
                    </span>
                    {top ? (
                      <Badge tone="decide" title={type.rules?.find((r) => r.name === top.rule)?.meaning}>
                        <span className="num">{formatNumber(top.total)}</span> <span data-said>{lower(label(top.rule))}</span>
                      </Badge>
                    ) : (
                      <span />
                    )}
                    <span className="soft small align-right num">{n === undefined ? "…" : formatNumber(n)}</span>
                    <IconChevronRight size={16} className="explore-go" aria-hidden="true" />
                  </Link>
                );
              })}
            </div>
          ) : firms.length ? (
            asked ? null : <p className="explore-none">{t("No type matches.")}</p>
          ) : (
            // An empty workspace: the firm's first types come from a source connected in Build.
            <p className="explore-none">
              {t("No types yet.")}{me.may_manage && me.spaces?.includes("build") ? <> <Link href="/build/connect">{t("Connect a source")}</Link></> : null}
            </p>
          )}

          {ownShown.length ? (
            <section className="mt-4">
              <button type="button" className="explore-fold" aria-expanded={systemOpen || !!words} onClick={foldSystem}>
                <IconChevronDown size={16} aria-hidden="true" />
                {t("System")}
                <span className="num">{formatNumber(ownShown.length)}</span>
              </button>
              {systemOpen || words ? (
                <div className="explore-own" aria-label={t("System")}>
                  {ownShown.map((type) => {
                    const Glyph = glyphOf(type.name);
                    const n = counts?.types[type.name];
                    return (
                      <Link key={type.name} href={`/explore/${encodeURIComponent(type.name)}`} data-type={type.name}>
                        <Glyph size={16} aria-hidden="true" />
                        {typePlural(type.name)}
                        <span className="num">{n === undefined ? "" : formatNumber(n)}</span>
                      </Link>
                    );
                  })}
                </div>
              ) : null}
            </section>
          ) : null}
        </div>

        {person && anything ? (
          <aside className="card explore-side" aria-label={t("Lists and recent")}>
            <Problem className="explore-part">{lists.problem}</Problem>
            {mine.length ? (
              <Part name={t("Your lists")} count={mine.length}>
                {mine.map((l) => <ListItem key={l.id} list={l} />)}
              </Part>
            ) : null}
            {/* Lists and dossiers shared with them, each read again now at their clearance. A dossier they can't read
                isn't here. */}
            {theirs.length + dossiers.length ? (
              <Part name={t("Shared with you")} count={theirs.length + dossiers.length}>
                {theirs.map((l) => <ListItem key={l.id} list={l} />)}
                {dossiers.map((d) => {
                  const Glyph = glyphOf(d.type);
                  return (
                    <SheetLink key={d.object} object={d.object} className="explore-item" data-shared={d.object}>
                      <Item icon={<Glyph size={16} aria-hidden="true" />} title={plainText(d.title) || d.object} sub={`${typeLabel(d.type)} · ${d.shared_by} · ${ago(d.at)}`} />
                    </SheetLink>
                  );
                })}
              </Part>
            ) : null}
            {recent ? (
              <Part name={t("Recent")}>
                {lately.data!.records.map((r) => {
                  const type = typeOf(r.object);
                  const Glyph = glyphOf(type);
                  return (
                    <SheetLink key={r.object} object={r.object} className="explore-item">
                      <Item icon={<Glyph size={16} aria-hidden="true" />} title={plainText(r.title) || r.object} sub={`${typeLabel(type)} · ${ago(r.at)}`} />
                    </SheetLink>
                  );
                })}
                {opened.map((s, i) => <SetItem key={`o${i}`} me={me} entry={s} />)}
              </Part>
            ) : null}
            {carried.length ? (
              <Part name={t("Carried in")}>
                {carried.map((s, i) => <SetItem key={`c${i}`} me={me} entry={s} />)}
              </Part>
            ) : null}
          </aside>
        ) : null}
      </div>
    </div>
  );
}
