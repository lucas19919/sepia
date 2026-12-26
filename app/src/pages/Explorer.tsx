// Explore's front page: a search that narrows the types as it's typed, and on Enter finds records and what documents
// and email say. Under it are the types the reader may read with their meaning, biggest open signal and how many of
// each they may read, Sepia's own folded away under System, and beside them one card of the person's own: their lists,
// what's shared with them, what they opened lately and the sets they carried in. Every count is read now, at the
// reader's clearance, and a set comes back as its question, never as what it held when it was carried.

import { useEffect, useState, type ReactNode } from "react";
import { IconChevronDown, IconChevronRight, IconList, IconPin, IconSearch } from "@tabler/icons-react";
import { saved, tool, type KeptList, type Me, type SharedDossier, type TypeInfo } from "../api";
import { useLoad, type Read } from "../load";
import { Link, replace, useSearch } from "../router";
import { ago, formatNumber, label, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { listHref, setHref, type SetDef, type SetFrom } from "../listquery";
import { Moves } from "../components/Moves";
import { RecordTitle, SheetLink, Withheld } from "../components/Value";
import { fromWords, setWords } from "../components/SetPath";
import { useTypeCounts } from "../components/ExploreFrame";
import { TypeIcon, useTypeGlyphs } from "../components/TypeIcon";
import { DocumentReader, type DocToRead } from "../components/Documents";
import { RETIRED_TYPES } from "../spaces";

type Found = { object: string; title: unknown };

/** What a document or an email says that a search found: a document's has its citation, and an email's its thread. */
type Said = { title: unknown; text: { untrusted_text: string }; citation?: string; document_id?: string; filename?: string; source?: string; page?: number; page_count?: number; object?: string; at?: string };

/** What a search found, by type, in the order each type first came up. */
function groups(results: Found[]): [string, Found[]][] {
  const byType = new Map<string, Found[]>();
  for (const r of results) {
    const typeName = r.object.slice(0, r.object.indexOf("/"));
    byType.set(typeName, [...(byType.get(typeName) ?? []), r]);
  }
  return [...byType];
}

function titleText(title: unknown): string {
  if (typeof title === "string") return title;
  if (title && typeof title === "object" && "untrusted_text" in title) return String((title as { untrusted_text: unknown }).untrusted_text);
  return "";
}

/** The first sentence of what a type means, which its row shows. */
const firstSentence = (meaning: string) => meaning.trim().split(/(?<=[.!?])\s/)[0] ?? "";

type Lately = {
  records: { object: string; title: unknown; at: string }[];
  sets: { set: SetDef; from?: (SetFrom & { title?: unknown }) | null; at: string; total: number }[];
};

/** A kept list opens by its id alone. Its question is read from Sepia, as the reader may read it, never carried in the
 * address, so a list shared with someone is the owner's question and nothing else. */
export const listPath = (l: KeptList) => listHref(l.type ?? "", { list: l.id });

/** One of the reader's lists, or one shared with them, as Home lists those pinned to it: what it is, and how many
 * records it holds for them now. */
export function ListRow({ list }: { list: KeptList }) {
  if (list.withheld) {
    return (
      <div className="row">
        <div className="grow">
          <div className="row-title"><Withheld /></div>
          <div className="row-sub">{t("Shared by {name}", { name: list.owner })}</div>
        </div>
      </div>
    );
  }
  const sub = list.mine
    ? (list.pinned ? t("Pinned to Home") : null)
    : list.pinned ? t("Shared by {name} · Pinned to Home", { name: list.owner }) : t("Shared by {name}", { name: list.owner });
  return (
    <Link className="row" href={listPath(list)}>
      <div className="grow">
        <div className="row-title" data-said>{list.title}</div>
        {sub ? <div className="row-sub">{sub}</div> : null}
      </div>
      <div className="amount">
        <b className="num">{list.total !== undefined ? formatNumber(list.total) : list.problem ? "–" : ""}</b>
        {list.problem ? <div className="meta">{t("Error")}</div> : null}
      </div>
    </Link>
  );
}

/** One line of the card beside the types: an icon, what it is with a quieter line under it, and a count. */
function Item({ icon, title, sub, count, said = true }: { icon: ReactNode; title: ReactNode; sub?: ReactNode; count?: ReactNode; said?: boolean }) {
  return (
    <>
      <span className="ex-item-icon">{icon}</span>
      <span className="ex-item-what">
        <b data-said={said ? true : undefined}>{title}</b>
        {sub ? <span>{sub}</span> : null}
      </span>
      <span className="small soft num">{count}</span>
    </>
  );
}

function ListItem({ list }: { list: KeptList }) {
  const icon = list.pinned ? <IconPin size={16} aria-hidden="true" /> : <IconList size={16} aria-hidden="true" />;
  if (list.withheld) {
    return (
      <div className="ex-item">
        <Item icon={icon} title={<Withheld />} sub={t("Shared by {name}", { name: list.owner })} said={false} />
      </div>
    );
  }
  const type = list.type ? typePlural(list.type) : "";
  const sub = list.mine ? (list.pinned ? `${type} · ${t("Pinned to Home")}` : type) : `${type} · ${list.owner}`;
  const count = list.total !== undefined ? formatNumber(list.total) : list.problem ? t("Error") : "";
  return (
    <Link className="ex-item" href={listPath(list)}>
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
        {plural(entry.total, typeLabel(entry.set.type).toLowerCase(), typePlural(entry.set.type).toLowerCase())} {t("of")} <RecordTitle object={from.object} />
      </>
    ) : (
      setWords(entry.set)
    );
  const carried = from?.space && from.space !== "explore";
  return (
    <Link className="ex-item" href={setHref(entry.set, from ? { space: from.space, object: from.object, link: from.link } : undefined)}>
      <Item icon={<Glyph size={16} aria-hidden="true" />} title={title} sub={carried ? `${fromWords(from)} · ${ago(entry.at)}` : ago(entry.at)} count={formatNumber(entry.total)} />
    </Link>
  );
}

/** A part of the card beside the types, under its small heading. A part with nothing in it isn't drawn. */
function Part({ name, count, children }: { name: string; count?: number; children: ReactNode }) {
  return (
    <section className="ex-part" aria-label={name}>
      <h2>
        {name}
        {count !== undefined ? <span className="num">{formatNumber(count)}</span> : null}
      </h2>
      {children}
    </section>
  );
}

// What Explore's front reads, shared with `ahead.ts`: the person's lists and what they opened lately, and how many open
// signals each of the firm's rules has.
export const exploreLists = () => saved.lists({ counts: true });
export const exploreLately = (): Promise<Lately> => tool("lately", {});
type RuleCount = { type: string; rule: string; meaning: string; total: number };
export function ruleSignals(types: TypeInfo[]): Read<RuleCount[]> {
  const ruled = types.filter((type) => !type.builtin).flatMap((type) => (type.rules ?? []).map((rule) => ({ type: type.name, rule })));
  return {
    key: `rule signals ${ruled.map((r) => `${r.type}.${r.rule.name}`).join(",")}`,
    load: () =>
      Promise.all(
        ruled.map(({ type, rule }) =>
          tool("query", { type, flagged: rule.name, limit: 1, fields: [] }).then(
            (r) => ({ type, rule: rule.name, meaning: rule.meaning, total: r.total as number }),
            () => ({ type, rule: rule.name, meaning: rule.meaning, total: 0 }),
          ),
        ),
      ),
  };
}

/** Sepia's own types, folded away until opened. Whether they're open is kept in this browser. */
const SYSTEM_OPEN = "sepia.explore.system";

export function Explorer({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  // A record search is kept in the address, so it survives a reload and the back button. What's typed narrows the
  // types at once; Enter searches the records.
  const asked = (useSearch().get("search") ?? "").trim();
  const [typed, setTyped] = useState(asked);
  useEffect(() => setTyped(asked), [asked]);
  const search = (words: string) => replace(words ? `/explore?search=${encodeURIComponent(words)}` : "/explore");

  const found = useLoad<{ results: Found[]; passages?: Said[] }>(() => (asked ? tool("search", { query: asked }) : Promise.resolve({ results: [] })), [asked], onSignedOut);
  const [reading, setReading] = useState<DocToRead | null>(null);
  const types = me.catalog.types;
  const counts = useTypeCounts(me, onSignedOut);
  const glyphOf = useTypeGlyphs(me);
  // Each rule's open signals, counted as the list of the records they're on counts them.
  const signals = useLoad<RuleCount[]>(ruleSignals(types), [], onSignedOut);
  const flagged = (signals.data ?? []).filter((s) => s.total > 0).sort((a, b) => b.total - a.total);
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
    <div className="pv explore-front">
      <div className="pv-head">
        <h1>{t("Explore")}</h1>
        {firms.length ? <span className="pv-count">{plural(firms.length, t("type"), t("types"))}</span> : null}
      </div>
      {firms.length ? (
        <label className="ex-find">
          <IconSearch size={16} aria-hidden="true" />
          <input
            value={typed}
            onChange={(e) => {
              setTyped(e.target.value);
              // A search already shown goes once the words are taken away.
              if (!e.target.value.trim() && asked) search("");
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") search(typed.trim());
              if (e.key === "Escape") {
                setTyped("");
                search("");
              }
            }}
            placeholder={t("Find a type or a record")}
            aria-label={t("Find a type or a record")}
            autoComplete="off"
          />
          {words && words !== asked.toLowerCase() ? <span className="meta nowrap">{t("Enter searches records")}</span> : null}
        </label>
      ) : null}

      <div className={`ex-front${person && anything ? "" : " alone"}`}>
        <div className="min-w-0">
          {asked ? (
            <section className="ex-found" aria-label={t("Found for {name}", { name: asked })}>
              {found.problem ? <p className="problem">{found.problem}</p> : null}
              {found.data && found.data.results.length === 0 && !found.data.passages?.length && !found.loading ? <p className="ex-none">{t("No matches.")}</p> : null}
              {found.data && found.data.results.length > 0
                ? groups(found.data.results).map(([typeName, results]) => (
                    // What a search found of one type is a set: it opens as a list, and the copilot and actions take it whole.
                    <div key={typeName} className="pv-card found-group" aria-label={typePlural(typeName)} role="group">
                      <Moves
                        me={me}
                        target={{ kind: "set", type: typeName, objects: results.map((r) => r.object), from: { space: "search" } }}
                        row="found-head"
                        lead={
                          <h3 className="found-type grow">
                            {typePlural(typeName)} <span className="num">{formatNumber(results.length)}</span>
                          </h3>
                        }
                        onActed={found.reload}
                      />
                      <div className="rows">
                        {results.map((r) => (
                          <SheetLink key={r.object} object={r.object} className="row">
                            <span className="grow">{titleText(r.title) || r.object}</span>
                          </SheetLink>
                        ))}
                      </div>
                    </div>
                  ))
                : null}
              {found.data?.passages?.length ? (
                <div className="pv-card found-group" aria-label={t("In documents and email")} role="group">
                  <div className="found-head">
                    <h3 className="found-type grow">{t("In documents and email")}</h3>
                  </div>
                  <div className="rows">
                    {found.data.passages.map((p, i) => {
                      const said = (
                        <span className="grow min-w-0">
                          <span className="row-title">{titleText(p.title) || p.filename || t("Email")}</span>
                          <span className="row-sub found-said" data-said>{p.text.untrusted_text}</span>
                        </span>
                      );
                      return p.document_id ? (
                        <button
                          key={p.citation}
                          type="button"
                          className="row"
                          onClick={() => setReading({ id: p.document_id!, filename: p.filename ?? "", title: titleText(p.title), source: p.source ?? "", page_count: p.page_count ?? 1 })}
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
            <div className="pv-card ex-types" aria-label={t("Types")}>
              {shown.map((type) => {
                const n = counts.data?.[type.name];
                const top = flagged.find((s) => s.type === type.name);
                return (
                  <Link key={type.name} className="ex-type" href={`/explore/${encodeURIComponent(type.name)}`} data-type={type.name}>
                    <TypeIcon me={me} type={type.name} size={32} />
                    <span className="ex-type-name">
                      <b>{typePlural(type.name)}</b>
                      {type.meaning ? <span data-said>{firstSentence(type.meaning)}</span> : null}
                    </span>
                    {top ? (
                      <span className="ex-sig" title={top.meaning}>
                        <span className="num">{formatNumber(top.total)}</span> <span data-said>{label(top.rule).toLowerCase()}</span>
                      </span>
                    ) : (
                      <span />
                    )}
                    <span className="soft small t-right num">{n === undefined ? "…" : formatNumber(n)}</span>
                    <IconChevronRight size={16} className="ex-go" aria-hidden="true" />
                  </Link>
                );
              })}
            </div>
          ) : firms.length ? (
            asked ? null : <p className="ex-none">{t("No type matches.")}</p>
          ) : (
            // An empty workspace: the firm's first types come from a source connected in Build.
            <p className="ex-none">
              {t("No types yet.")}{me.may_manage && me.spaces?.includes("build") ? <> <Link href="/build/connect">{t("Connect a source")}</Link></> : null}
            </p>
          )}

          {ownShown.length ? (
            <section className="mt-4">
              <button type="button" className="ex-fold" aria-expanded={systemOpen || !!words} onClick={foldSystem}>
                <IconChevronDown size={16} aria-hidden="true" />
                {t("System")}
                <span className="num">{formatNumber(ownShown.length)}</span>
              </button>
              {systemOpen || words ? (
                <div className="ex-own" aria-label={t("System")}>
                  {ownShown.map((type) => {
                    const Glyph = glyphOf(type.name);
                    const n = counts.data?.[type.name];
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
          <aside className="pv-card ex-side" aria-label={t("Lists and recent")}>
            {lists.problem ? <p className="problem ex-part">{lists.problem}</p> : null}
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
                    <SheetLink key={d.object} object={d.object} className="ex-item" data-shared={d.object}>
                      <Item icon={<Glyph size={16} aria-hidden="true" />} title={titleText(d.title) || d.object} sub={`${typeLabel(d.type)} · ${d.shared_by} · ${ago(d.at)}`} />
                    </SheetLink>
                  );
                })}
              </Part>
            ) : null}
            {recent ? (
              <Part name={t("Recent")}>
                {lately.data!.records.map((r) => {
                  const type = r.object.slice(0, r.object.indexOf("/"));
                  const Glyph = glyphOf(type);
                  return (
                    <SheetLink key={r.object} object={r.object} className="ex-item">
                      <Item icon={<Glyph size={16} aria-hidden="true" />} title={titleText(r.title) || r.object} sub={`${typeLabel(type)} · ${ago(r.at)}`} />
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
