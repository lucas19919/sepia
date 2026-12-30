// Explore's front page: the types the reader may read, each with what waits in it, beside what they opened lately and the
// lists they keep. The search narrows the types as it's typed, and on Enter finds records and documents.

import { Fragment, useEffect, useState, type ReactNode } from "react";
import { IconFileText, IconMail } from "@tabler/icons-react";
import { searchIsComing, tool, type KeptList, type Me, type SharedDossier, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { Link, navigate, openSheet, replace, useSearch } from "../router";
import { formatNumber, label, lower, typeLabel, typeOf, typePlural } from "../format";
import { t } from "../i18n";
import { listHref } from "../listquery";
import { usePhone } from "../phone";
import { Moves } from "../components/Moves";
import { SheetLink } from "../components/Value";
import { byRecords, useCounts, type Counts } from "../components/ExploreFrame";
import { FoldButton } from "../components/Fold";
import { useTypeGlyphs } from "../components/TypeIcon";
import { DocumentReader, docName, type DocToRead } from "../components/Documents";
import { Loading, LoadingCard } from "../components/Loading";
import { RowsTable, type Col } from "../components/RowsTable";
import { RETIRED_TYPES } from "../spaces";
import { EmptyState, PageHead, Problem, SearchField } from "../ui";
import { plainText } from "../values";
import { Item, ListRow, OpenedCard } from "../components/Lately";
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

const SEVERITIES = ["high", "medium", "low"];
const TONES: Record<string, string> = { high: " alert", medium: " decide" };
/** How many of a type's signals its line names. */
const MOST_SIGNALS = 4;

type Waiting = { rule: string; total: number; severity: string; meaning?: string };
const graver = (a?: Waiting, b?: Waiting) =>
  (a ? SEVERITIES.indexOf(a.severity) : SEVERITIES.length) - (b ? SEVERITIES.indexOf(b.severity) : SEVERITIES.length) || (b?.total ?? 0) - (a?.total ?? 0);

/** A type: its name, which opens it, the signals open on its records, each of which opens those, and how many it holds. */
function TypeLine({ icon, type, waiting, count }: { icon: ReactNode; type: TypeInfo; waiting: Waiting[]; count?: number }) {
  const path = `/explore/${encodeURIComponent(type.name)}`;
  return (
    <div className="type-line" data-type={type.name}>
      {icon}
      <Link className="type-line-name" href={path} title={type.meaning ? firstSentence(type.meaning) : undefined}>{typePlural(type.name)}</Link>
      {waiting.length ? (
        <span className="type-line-signals">
          {waiting.slice(0, MOST_SIGNALS).map((s) => (
            <Link key={s.rule} className={`tag${TONES[s.severity] ?? ""}`} href={listHref(type.name, { flagged: s.rule })} title={s.meaning}>
              <b className="num">{formatNumber(s.total)}</b> <span data-said>{lower(label(s.rule))}</span>
            </Link>
          ))}
          {waiting.length > MOST_SIGNALS ? <Link className="tag" href={path}>+{waiting.length - MOST_SIGNALS}</Link> : null}
        </span>
      ) : null}
      <span className="type-line-count num">{count === undefined ? null : formatNumber(count)}</span>
    </div>
  );
}

/** The firm's types, those with something waiting first, then Sepia's own and those without a record, each folded away. */
function Types({ me, types, counts, all }: { me: Me; types: TypeInfo[]; counts: Counts; /** Shown whatever they hold, as when they're searched for. */ all?: boolean }) {
  const glyphOf = useTypeGlyphs(me);
  const [folds, setFolds] = useState<Record<string, boolean>>({});
  const waiting = new Map(
    types.map((type) => [
      type.name,
      counts.signals
        .filter((s) => s.type === type.name)
        .map((s): Waiting => {
          const rule = type.rules?.find((r) => r.name === s.rule);
          return { rule: s.rule, total: s.total, severity: rule?.severity ?? "low", meaning: rule?.meaning };
        })
        .sort(graver),
    ]),
  );
  const line = (type: TypeInfo) => {
    const Glyph = glyphOf(type.name);
    return <TypeLine key={type.name} icon={<Glyph size={16} aria-hidden="true" />} type={type} waiting={waiting.get(type.name) ?? []} count={counts.types[type.name]} />;
  };
  const { filled, empty } = all ? { filled: types, empty: [] } : byRecords(types, counts);
  const shown = all ? filled : filled.filter((type) => !type.builtin);
  const folded = [
    { name: t("System"), types: all ? [] : filled.filter((type) => type.builtin) },
    { name: t("Empty"), types: empty },
  ].filter((part) => part.types.length);
  return (
    <section className="card explore-side" aria-label={t("Types")}>
      <div className="explore-part">
        <h2>{t("Types")}</h2>
        <div className="rows">
          {[...shown].sort((a, b) => graver(waiting.get(a.name)?.[0], waiting.get(b.name)?.[0])).map(line)}
          {folded.map((part) => {
            // With none of the firm's own to show, nothing is hidden.
            const open = folds[part.name] ?? !shown.length;
            return (
              <Fragment key={part.name}>
                <FoldButton name={part.name} fold={{ open, count: part.types.length, onToggle: () => setFolds({ ...folds, [part.name]: !open }) }} />
                {open ? part.types.map(line) : null}
              </Fragment>
            );
          })}
        </div>
        {shown.length || folded.length ? null : <p className="explore-none">{t("No type matches.")}</p>}
      </div>
    </section>
  );
}

/** How many lists show before the rest are asked for. */
const FIRST_LISTS = 6;

/** The reader's lists, then the lists and records shared with them, each read again now at their clearance. What they
 * can't read isn't here, or says only that it's withheld. */
function Lists({ me, lists, dossiers }: { me: Me; lists: KeptList[]; dossiers: SharedDossier[] }) {
  const glyphOf = useTypeGlyphs(me);
  const [every, setEvery] = useState(false);
  const rows = [
    ...[...lists].sort((a, b) => Number(b.mine) - Number(a.mine)).map((l) => <ListRow key={l.id} list={l} />),
    ...dossiers.map((d) => {
      const Glyph = glyphOf(d.type);
      return (
        <SheetLink key={d.object} object={d.object} className="explore-item">
          <Item icon={<Glyph size={16} aria-hidden="true" />} title={plainText(d.title) || d.object} sub={t("Shared by {name}", { name: d.shared_by })} />
        </SheetLink>
      );
    }),
  ];
  if (!rows.length) return null;
  return (
    <section className="card explore-side" aria-label={t("Your lists")}>
      <div className="explore-part">
        <h2>{t("Your lists")}</h2>
        {every ? rows : rows.slice(0, FIRST_LISTS)}
        {rows.length > FIRST_LISTS && !every ? <button type="button" className="home-all" onClick={() => setEvery(true)}>{t("All {n}", { n: formatNumber(rows.length) })}</button> : null}
      </div>
    </section>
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
  // By name, or where none has such a name, by what the types mean.
  const says = (...texts: (string | null | undefined)[]) => texts.some((s) => s?.toLowerCase().includes(words));
  const named = types.filter((type) => says(type.name, typePlural(type.name), typeLabel(type.name)));
  const matching = named.length ? named : types.filter((type) => says(type.meaning));

  const person = me.kind === "person";
  const lists = useLoad<{ lists: KeptList[]; dossiers?: SharedDossier[] }>(() => (person ? exploreLists() : Promise.resolve({ lists: [] })), [person], onSignedOut);
  const lately = useLoad<Lately>(() => (person ? exploreLately() : Promise.resolve({ records: [], sets: [] })), [person], onSignedOut);
  const counts = useCounts();
  const phone = usePhone();
  // Each part shows once what's above it is known, so nothing shown is ever pushed down.
  const openedKnown = Boolean(lately.data || lately.problem);
  const opened = !openedKnown ? <LoadingCard name={t("Recently opened")} /> : lately.data ? <OpenedCard me={me} lately={lately.data} most={phone ? 3 : 6} sets /> : null;
  const typesCard = counts && (openedKnown || !phone) ? <Types me={me} types={matching} counts={counts} all={Boolean(words)} /> : <LoadingCard name={t("Types")} />;
  const kept = openedKnown && lists.data ? <Lists me={me} lists={lists.data.lists} dossiers={lists.data.dossiers ?? []} /> : null;
  const beside = person && Boolean(!openedKnown || lately.data?.records.length || lately.data?.sets.length || lists.data?.lists.length || lists.data?.dossiers?.length);

  return (
    <div className={`page${asked ? " list-page" : ""}`} data-loaded={asked || (counts && openedKnown) ? "" : undefined}>
      <PageHead
        title={t("Explore")}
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
      <Problem>{asked ? byWords.problem ?? whole.problem : lately.problem ?? lists.problem}</Problem>
      {asked ? (
        found && (!searching || found.results.length || found.passages?.length) ? <Hits me={me} answer={found} types={matching} onRead={setReading} onActed={byWords.reload} /> : searching ? <Loading as="table" /> : null
      ) : firms.length ? (
        phone ? (
          <div className="cards">{words ? null : opened}{typesCard}{kept}</div>
        ) : (
          <div className={`page-columns${beside ? "" : " alone"}`}>
            <div className="cards">{typesCard}</div>
            {beside ? <aside className="cards">{opened}{kept}</aside> : null}
          </div>
        )
      ) : (
        // An empty workspace: the firm's first types come from a source connected in Build.
        <EmptyState action={me.may_manage && me.spaces?.includes("build") ? <Link className="btn" href="/build/connect">{t("Connect a source")}</Link> : undefined}>{t("No types yet.")}</EmptyState>
      )}
      {reading ? <DocumentReader doc={reading} asked={asked} onClose={() => setReading(null)} /> : null}
    </div>
  );
}
