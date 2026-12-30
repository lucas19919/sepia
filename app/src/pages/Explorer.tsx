// Explore's front page: the types the reader may read, what they opened lately and the lists they keep, each a table. The
// search narrows the types as it's typed, and on Enter finds records and documents.

import { useEffect, useState, type ReactNode } from "react";
import { IconFileText, IconList, IconMail, IconPin } from "@tabler/icons-react";
import { searchIsComing, tool, type KeptList, type Me, type SharedDossier, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { Link, navigate, openSheet, replace, useSearch } from "../router";
import { ago, formatNumber, label, lower, plural, typeLabel, typeOf, typePlural } from "../format";
import { t } from "../i18n";
import { setHref } from "../listquery";
import { Moves } from "../components/Moves";
import { RecordTitle, SheetLink, Withheld } from "../components/Value";
import { fromWords, setWords } from "../components/SetPath";
import { byRecords, useCounts } from "../components/ExploreFrame";
import { FoldButton } from "../components/Fold";
import { useTypeGlyphs } from "../components/TypeIcon";
import { DocumentReader, docName, type DocToRead } from "../components/Documents";
import { Loading } from "../components/Loading";
import { RowsTable, type Col } from "../components/RowsTable";
import { RETIRED_TYPES } from "../spaces";
import { Badge, EmptyState, PageHead, Problem, SearchField, Segmented } from "../ui";
import { plainText } from "../values";
import { listPath } from "../components/Lately";
import { type Lately, exploreLately, exploreLists } from "../reads";

type Found = { object: string; title: unknown };

/** What a document or an email says that a search found: a document's has its citation, and an email's its thread. */
type Said = { title: unknown; text: { untrusted_text: string }; citation?: string; document_id?: string; filename?: unknown; source?: string; page?: number; page_count?: number; object?: string; at?: string };

interface Answer {
  results: Found[];
  passages?: Said[];
  /** Whether this is only what the words found, since a model is still being loaded, and what was asked. */
  loading?: boolean;
  asked?: string;
}


/** The first sentence of what a type means, which its row shows. */
const firstSentence = (meaning: string) => meaning.trim().split(/(?<=[.!?])\s/)[0] ?? "";

const VIEWS = ["types", "recent", "lists"] as const;
type View = (typeof VIEWS)[number];

/** The types, the firm's before Sepia's own, with the signal open on the most of each one's records, and last those
 * without a record, folded away. */
function Types({ me, types, all }: { me: Me; types: TypeInfo[]; /** Shown whatever they hold, as when they were searched for. */ all?: boolean }) {
  const counts = useCounts();
  const [unfolded, setUnfolded] = useState(false);
  const { filled, empty } = all ? { filled: types, empty: [] } : byRecords(types, counts);
  const isEmpty = new Set(empty);
  const fold = { open: unfolded, count: empty.length, onToggle: () => setUnfolded(!unfolded) };
  const glyphOf = useTypeGlyphs(me);
  const pathOf = (type: TypeInfo) => `/explore/${encodeURIComponent(type.name)}`;
  const top = (type: TypeInfo) => counts?.signals.find((s) => s.type === type.name);
  const cols: Col<TypeInfo>[] = [
    {
      key: "name",
      label: t("Name"),
      by: (x) => typePlural(x.name),
      cell: (x) => {
        const Glyph = glyphOf(x.name);
        return <><Glyph size={14} aria-hidden="true" /><Link href={pathOf(x)}>{typePlural(x.name)}</Link></>;
      },
    },
    { key: "meaning", label: t("Meaning"), cell: (x) => <span className="same" data-said title={x.meaning ?? undefined}>{firstSentence(x.meaning ?? "")}</span> },
    {
      key: "signal",
      label: t("Signal"),
      by: (x) => top(x)?.total,
      cell: (x) => {
        const most = top(x);
        return most ? <Badge tone="decide" title={x.rules?.find((r) => r.name === most.rule)?.meaning}><span className="num">{formatNumber(most.total)}</span> <span data-said>{lower(label(most.rule))}</span></Badge> : null;
      },
    },
    { key: "records", label: t("Records"), number: true, by: (x) => counts?.types[x.name], cell: (x) => (counts?.types[x.name] === undefined ? null : formatNumber(counts.types[x.name])) },
  ];
  return (
    <RowsTable
      label={t("Types")}
      fill
      rows={unfolded ? [...filled, ...empty] : filled}
      cols={cols}
      rowKey={(x) => x.name}
      rowName={(x) => typePlural(x.name)}
      group={(x) => (isEmpty.has(x) ? t("Empty") : x.builtin ? t("System") : t("Types"))}
      renderHeading={(name, held) => (isEmpty.has(held[0]) ? <FoldButton name={name} fold={fold} /> : <>{name}<small>{formatNumber(held.length)}</small></>)}
      foot={empty.length && !unfolded ? <FoldButton name={t("Empty")} fold={fold} /> : undefined}
      attr="data-type"
      onOpen={(x) => navigate(pathOf(x))}
      empty={t("No type matches.")}
    />
  );
}

type Opened = { key: string; type: string; title: ReactNode; name: string; from?: string; at: string; records?: number; href?: string; object?: string };

/** The records and lists opened lately, the newest first, with where a list was carried in from. */
function Recent({ me, lately }: { me: Me; lately: Lately }) {
  const glyphOf = useTypeGlyphs(me);
  const rows: Opened[] = [
    ...lately.records.map((r): Opened => ({ key: r.object, type: typeOf(r.object), title: plainText(r.title) || r.object, name: plainText(r.title) || r.object, at: r.at, object: r.object })),
    ...lately.sets.map((s, i): Opened => {
      const from = s.from ?? undefined;
      const many = plural(s.total, lower(typeLabel(s.set.type)), lower(typePlural(s.set.type)));
      return {
        key: `set ${i}`,
        type: s.set.type,
        title: from?.space === "dossier" && from.object && from.link ? <>{many} {t("of")} <RecordTitle object={from.object} /></> : setWords(s.set),
        name: setWords(s.set),
        from: from?.space && from.space !== "explore" ? fromWords(from) : undefined,
        at: s.at,
        records: s.total,
        href: setHref(s.set, from ? { space: from.space, object: from.object, link: from.link } : undefined),
      };
    }),
  ].sort((a, b) => b.at.localeCompare(a.at));
  const cols: Col<Opened>[] = [
    {
      key: "name",
      label: t("Name"),
      by: (x) => x.name,
      cell: (x) => {
        const Glyph = glyphOf(x.type);
        return <><Glyph size={14} aria-hidden="true" />{x.object ? <SheetLink object={x.object} data-said>{x.title}</SheetLink> : <Link href={x.href!} data-said>{x.title}</Link>}</>;
      },
    },
    { key: "type", label: t("Type"), by: (x) => typeLabel(x.type), cell: (x) => typeLabel(x.type) },
    { key: "from", label: t("From"), by: (x) => x.from, cell: (x) => x.from },
    { key: "at", label: t("Opened"), by: (x) => x.at, cell: (x) => ago(x.at) },
    { key: "records", label: t("Records"), number: true, by: (x) => x.records, cell: (x) => (x.records === undefined ? null : formatNumber(x.records)) },
  ];
  return <RowsTable label={t("Recent")} fill rows={rows} cols={cols} rowKey={(x) => x.key} rowName={(x) => x.name} attr="data-opened" onOpen={(x) => (x.object ? openSheet(x.object) : navigate(x.href!))} empty={t("Nothing opened yet.")} />;
}

type Kept = { key: string; mine: boolean; title?: string; type?: string; pinned?: boolean; owner?: string; records?: number; problem?: boolean; href?: string; object?: string };

/** The reader's lists, then the lists and records shared with them, each read again now at their clearance. What they
 * can't read isn't here, or says only that it's withheld. */
function Lists({ me, lists, dossiers }: { me: Me; lists: KeptList[]; dossiers: SharedDossier[] }) {
  const glyphOf = useTypeGlyphs(me);
  const rows: Kept[] = [
    ...lists.map((l): Kept => ({ key: String(l.id), mine: l.mine, title: l.withheld ? undefined : l.title, type: l.type, pinned: l.pinned, owner: l.mine ? undefined : l.owner, records: l.total, problem: Boolean(l.problem), href: l.withheld ? undefined : listPath(l) })),
    ...dossiers.map((d): Kept => ({ key: d.object, mine: false, title: plainText(d.title) || d.object, type: d.type, owner: d.shared_by, object: d.object })),
  ].sort((a, b) => Number(b.mine) - Number(a.mine));
  const cols: Col<Kept>[] = [
    {
      key: "name",
      label: t("Name"),
      by: (x) => x.title,
      cell: (x) => {
        const Glyph = x.pinned ? IconPin : x.object && x.type ? glyphOf(x.type) : IconList;
        return <><Glyph size={14} aria-hidden="true" />{x.object ? <SheetLink object={x.object} data-said>{x.title}</SheetLink> : x.href ? <Link href={x.href} data-said>{x.title}</Link> : <Withheld />}</>;
      },
    },
    { key: "type", label: t("Type"), by: (x) => x.type && typePlural(x.type), cell: (x) => (x.type ? typePlural(x.type) : null) },
    { key: "owner", label: t("Shared by"), by: (x) => x.owner, cell: (x) => x.owner },
    { key: "records", label: t("Records"), number: true, by: (x) => x.records, cell: (x) => (x.records === undefined ? (x.problem ? t("Error") : null) : formatNumber(x.records)) },
  ];
  return (
    <RowsTable
      label={t("Lists")}
      fill
      rows={rows}
      cols={cols}
      rowKey={(x) => x.key}
      rowName={(x) => x.title ?? t("Withheld")}
      group={(x) => (x.mine ? t("Your lists") : t("Shared with you"))}
      attr="data-kept"
      onOpen={(x) => { if (x.object) openSheet(x.object); else if (x.href) navigate(x.href); }}
      empty={t("No lists yet.")}
    />
  );
}

type Hit = { key: string; part: string; object?: string; title: string; says?: string; where?: string; doc?: DocToRead; href?: string };

/** What a search found: the types it names, the records by their type, and what documents and email say. The records of
 * one type are a set, which opens as a list, and the copilot and actions take it whole. */
function Hits({ me, answer, types, onRead, onActed }: { me: Me; answer: Answer; types: TypeInfo[]; onRead: (doc: DocToRead) => void; onActed: () => void }) {
  const glyphOf = useTypeGlyphs(me);
  const named = t("Types");
  const said = t("In documents and email");
  const order = [...new Set(answer.results.map((r) => typeOf(r.object)))];
  const rows: Hit[] = [
    ...order.flatMap((type) => answer.results.filter((r) => typeOf(r.object) === type).map((r): Hit => ({ key: r.object, part: type, object: r.object, title: plainText(r.title) || r.object }))),
    ...(answer.passages ?? []).map((p, i): Hit => ({
      key: p.citation ?? `${p.object} ${i}`,
      part: said,
      object: p.document_id ? undefined : p.object,
      title: docName(p) || t("Email"),
      says: p.text.untrusted_text,
      where: p.document_id ? t("Page {n}", { n: p.page ?? 1 }) : t("Email"),
      doc: p.document_id ? { id: p.document_id, filename: p.filename, title: p.title, source: p.source ?? "", page_count: p.page_count ?? 1 } : undefined,
    })),
    ...types.map((x): Hit => ({ key: x.name, part: named, title: typePlural(x.name), says: firstSentence(x.meaning ?? ""), href: `/explore/${encodeURIComponent(x.name)}` })),
  ];
  const cols: Col<Hit>[] = [
    {
      key: "name",
      label: t("Name"),
      cell: (x) => {
        const Glyph = x.doc ? IconFileText : x.part === said ? IconMail : glyphOf(x.part === named ? x.key : x.part);
        return <><Glyph size={14} aria-hidden="true" />{x.object ? <SheetLink object={x.object} data-said>{x.title}</SheetLink> : x.href ? <Link href={x.href}>{x.title}</Link> : <span data-said>{x.title}</span>}</>;
      },
    },
    ...(rows.some((x) => x.says) ? [
      { key: "says", label: t("Says"), cell: (x: Hit) => <span className="same" data-said title={x.says}>{x.says}</span> },
      { key: "where", label: t("Where"), cell: (x: Hit) => x.where },
    ] : []),
  ];
  return (
    <RowsTable
      label={t("Results")}
      fill
      rows={rows}
      cols={cols}
      rowKey={(x) => x.key}
      rowName={(x) => x.title}
      group={(x) => x.part}
      renderHeading={(part, held) =>
        order.includes(part) ? (
          <Moves
            me={me}
            target={{ kind: "set", type: part, objects: held.map((x) => x.object!), from: { space: "search" } }}
            row="heading-row"
            lead={<span className="grow">{typePlural(part)}<small>{formatNumber(held.length)}</small></span>}
            onActed={onActed}
          />
        ) : <>{part}<small>{formatNumber(held.length)}</small></>
      }
      attr="data-found"
      onOpen={(x) => { if (x.doc) onRead(x.doc); else if (x.object) openSheet(x.object); else navigate(x.href!); }}
      empty={t("No matches.")}
    />
  );
}

export function Explorer({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  // A record search is kept in the address, so it survives a reload and the back button. What's typed narrows the
  // types at once; Enter searches the records.
  const address = useSearch();
  const asked = (address.get("search") ?? "").trim();
  const view = VIEWS.find((v) => v === address.get("view")) ?? "types";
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
  // Boards and cases are Sepia's own types too, but their spaces were taken out, so Explore doesn't offer them.
  const types = me.catalog.types.filter((type) => !type.builtin || !RETIRED_TYPES.includes(type.name)).sort((a, b) => Number(Boolean(a.builtin)) - Number(Boolean(b.builtin)));
  const firms = types.filter((type) => !type.builtin);
  const words = typed.trim().toLowerCase();
  const matches = (type: TypeInfo) => !words || [type.name, typePlural(type.name), typeLabel(type.name), type.meaning].some((s) => s?.toLowerCase().includes(words));

  const person = me.kind === "person";
  const lists = useLoad<{ lists: KeptList[]; dossiers?: SharedDossier[] }>(() => (person ? exploreLists() : Promise.resolve({ lists: [] })), [person], onSignedOut);
  const lately = useLoad<Lately>(() => (person ? exploreLately() : Promise.resolve({ records: [], sets: [] })), [person], onSignedOut);
  const kept = lists.data?.lists ?? [];
  const dossiers = lists.data?.dossiers ?? [];

  return (
    <div className="page list-page">
      <PageHead
        title={t("Explore")}
        count={firms.length ? plural(firms.length, t("type"), t("types")) : undefined}
        mark={
          <SearchField
            className="list-find"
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
        }
      />
      {person && !asked ? (
        <div className="connect-filter">
          <Segmented
            views
            aria-label={t("Show")}
            value={view}
            onChange={(v: View) => navigate(v === "types" ? "/explore" : `/explore?view=${v}`)}
            options={[
              { value: "types", label: t("Types") },
              { value: "recent", label: t("Recent") },
              { value: "lists", label: t("Lists") },
            ]}
          />
        </div>
      ) : null}
      <Problem>{asked ? byWords.problem ?? whole.problem : view === "lists" ? lists.problem : view === "recent" ? lately.problem : undefined}</Problem>
      {asked ? (
        found && (!searching || found.results.length || found.passages?.length) ? <Hits me={me} answer={found} types={types.filter(matches)} onRead={setReading} onActed={byWords.reload} /> : searching ? <Loading as="table" /> : null
      ) : view === "recent" ? (
        lately.data ? <Recent me={me} lately={lately.data} /> : <Loading as="table" />
      ) : view === "lists" ? (
        lists.data ? <Lists me={me} lists={kept} dossiers={dossiers} /> : <Loading as="table" />
      ) : firms.length ? (
        <Types me={me} types={types.filter(matches)} all={Boolean(words)} />
      ) : (
        // An empty workspace: the firm's first types come from a source connected in Build.
        <EmptyState action={me.may_manage && me.spaces?.includes("build") ? <Link className="btn" href="/build/connect">{t("Connect a source")}</Link> : undefined}>{t("No types yet.")}</EmptyState>
      )}
      {reading ? <DocumentReader doc={reading} asked={asked} onClose={() => setReading(null)} /> : null}
    </div>
  );
}
