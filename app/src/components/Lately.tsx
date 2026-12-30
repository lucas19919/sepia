// What Home and Explore's front share: one of the person's lists, and the card of what they opened lately.

import { Fragment, type ReactNode } from "react";
import { IconList } from "@tabler/icons-react";
import type { KeptList, Me } from "../api";
import { ago, formatNumber, lower, plural, typeLabel, typeOf, typePlural } from "../format";
import { t } from "../i18n";
import { listHref, setHref } from "../listquery";
import type { Lately } from "../reads";
import { Link } from "../router";
import { plainText } from "../values";
import { setWords } from "./SetPath";
import { useTypeGlyphs } from "./TypeIcon";
import { RecordTitle, SheetLink, Withheld } from "./Value";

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
export function Item({ icon, title, sub, count, said = true }: { icon: ReactNode; title: ReactNode; sub?: ReactNode; count?: ReactNode; said?: boolean }) {
  return (
    <>
      <span className="explore-item-icon">{icon}</span>
      <span className="explore-item-what">
        <b data-said={said ? true : undefined}>{title}</b>
        {sub ? <span>{sub}</span> : null}
      </span>
      <span className="small soft num">{count}</span>
    </>
  );
}

type Opened = { key: string; at: string; item: ReactNode };

/** The records opened lately, the newest first, and with `sets` the lists too, or nothing where there are none. */
export function OpenedCard({ me, lately, most, sets }: { me: Me; lately: Lately; most: number; sets?: boolean }) {
  const glyphOf = useTypeGlyphs(me);
  const records = lately.records.map((r): Opened => {
    const Glyph = glyphOf(typeOf(r.object));
    return {
      key: r.object,
      at: r.at,
      item: (
        <SheetLink object={r.object} className="explore-item">
          <Item icon={<Glyph size={16} aria-hidden="true" />} title={plainText(r.title) || r.object} sub={`${typeLabel(typeOf(r.object))} · ${ago(r.at)}`} />
        </SheetLink>
      ),
    };
  });
  const lists = (sets ? lately.sets : []).map((s): Opened => {
    const from = s.from ?? undefined;
    const many = plural(s.total, lower(typeLabel(s.set.type)), lower(typePlural(s.set.type)));
    const title = from?.space === "dossier" && from.object && from.link ? <>{many} {t("of")} <RecordTitle object={from.object} /></> : setWords(s.set);
    const href = setHref(s.set, from ? { space: from.space, object: from.object, link: from.link } : undefined);
    return { key: `${href} ${s.at}`, at: s.at, item: <Link href={href} className="explore-item"><Item icon={<IconList size={16} aria-hidden="true" />} title={title} sub={`${many} · ${ago(s.at)}`} /></Link> };
  });
  const opened = [...records, ...lists].sort((a, b) => b.at.localeCompare(a.at)).slice(0, most);
  if (!opened.length) return null;
  return (
    <section className="card explore-side" aria-label={t("Recently opened")}>
      <div className="explore-part">
        <h2>{t("Recently opened")}</h2>
        {opened.map((x) => <Fragment key={x.key}>{x.item}</Fragment>)}
      </div>
    </section>
  );
}
