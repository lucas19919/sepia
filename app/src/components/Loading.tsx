// What stands where something is loading: the layout it will have, drawn with the same cards, rows and tiles, so what
// arrives takes its place and nothing jumps. It shows only once loading takes a moment.

import type { ReactNode } from "react";
import { t } from "../i18n";
import { isPhone, usePhone } from "../phone";
import { BackButton, PageHead } from "../ui";
import { SETTINGS_TITLE, tabOf } from "./SettingsFrame";
import { useTabName } from "./TabStrip";

/** One bar where words or a mark will be. */
export const Bone = ({ of }: { of: "mark" | "title" | "name" | "sub" | "value" | "pill" | "find" | "bar" }) => <i className={`bone bone-${of}`} />;

const times = (n: number, one: (i: number) => ReactNode) => Array.from({ length: n }, (_, i) => one(i));

const Row = ({ mark, two }: { mark?: boolean; two?: boolean }) => (
  <div className="row">
    {mark ? <Bone of="mark" /> : null}
    <span className="grow stack-2">
      <Bone of="name" />
      {two ? <Bone of="sub" /> : null}
    </span>
    <Bone of="value" />
  </div>
);

/** A table's rows, for a table that already knows its columns: a name, then `columns` values, each number at its end. */
export function LoadingCells({ rows = 12, picks, numbers }: { rows?: number; picks?: boolean; numbers: boolean[] }) {
  return times(rows, (i) => (
    <tr key={i} className="loading" data-loading aria-hidden="true">
      {picks ? <td className="pick" /> : null}
      <td className="title"><Bone of="name" /></td>
      {numbers.map((number, at) => <td key={at} className={number ? "n" : undefined}><Bone of="value" /></td>)}
    </tr>
  ));
}

const SHAPES = {
  /** Things in a list, each with its mark. */
  rows: (n = 6) => times(n, (i) => <Row key={i} mark two />),
  /** Things that say two lines and have no mark, such as settings, or a table's rows on a phone. */
  lines: (n = 5) => times(n, (i) => <Row key={i} two />),
  /** One line each. */
  plain: (n = 5) => times(n, (i) => <Row key={i} />),
  /** Values under their names, as a record's details and most sheets have them. */
  facts: (n = 6) => times(n, (i) => <div key={i} className="fact"><Bone of="sub" /><Bone of="name" /></div>),
  /** A few lines of words. */
  words: (n = 3) => times(n, (i) => <Bone key={i} of="name" />),
  chart: (n = 12) => times(n, (i) => <Bone key={i} of="bar" />),
};

type Shape = keyof typeof SHAPES;

/** `n` is how many there usually are. `card` puts them on a card of their own, where they have none yet. */
export function Loading({ as = "rows", n, card }: { as?: Shape | "tiles" | "charts" | "table"; n?: number; card?: boolean }) {
  const phone = usePhone();
  const said = { role: "status", "aria-label": t("Loading"), "data-loading": as } as const;
  if (as === "tiles") {
    return (
      <div className="loading bento" {...said}>
        {times(n ?? 8, (i) => <div key={i} className="bento-tile"><Bone of="mark" /><Bone of="name" /></div>)}
      </div>
    );
  }
  if (as === "charts") {
    return (
      <div className="loading loading-charts" {...said}>
        {times(6, (i) => (
          <div key={i} className="card">
            <Bone of="sub" />
            {i < 4 ? <Bone of="title" /> : <div className="loading-chart">{SHAPES.chart()}</div>}
          </div>
        ))}
      </div>
    );
  }
  if (as === "table" && !phone) {
    const numbers = [false, false, true, true];
    const table = (
      <table className="fits loading" {...said}>
        <thead><tr><th className="title"><span><Bone of="sub" /></span></th>{numbers.map((number, i) => <th key={i} className={number ? "n" : undefined}><span><Bone of="value" /></span></th>)}</tr></thead>
        <tbody><LoadingCells rows={n} numbers={numbers} /></tbody>
      </table>
    );
    return <div className={card ? "list-grid table-wrap" : "list-grid"}>{table}</div>;
  }
  if (as === "table") {
    return (
      <div className={`loading loading-lines rows phone-rows${card ? " card" : ""}`} {...said}>
        <div className="phone-rows-head"><Bone of="sub" /></div>
        {SHAPES.lines(n ?? 8)}
      </div>
    );
  }
  return <div className={`loading loading-${as}${card ? " card" : ""}${as === "rows" || as === "lines" || as === "plain" ? " rows" : ""}`} {...said}>{SHAPES[as](n)}</div>;
}

/** A list: its rows as close together as they'll be, down the page. */
export function LoadingList() {
  if (isPhone()) return <Loading as="table" card />;
  const numbers = [false, false, true, true, true];
  return (
    <div className="list-grid">
      <table className="loading" role="status" aria-label={t("Loading")} data-loading="list">
        <colgroup><col className="pick" /><col />{numbers.map((_, i) => <col key={i} />)}</colgroup>
        <thead><tr><th className="pick" /><th className="title"><span><Bone of="sub" /></span></th>{numbers.map((number, i) => <th key={i} className={number ? "n" : undefined}><span><Bone of="value" /></span></th>)}</tr></thead>
        <tbody>
          {times(24, (r) => (
            <tr key={r}><td className="pick" /><td className="title"><Bone of="name" /></td>{numbers.map((number, i) => <td key={i} className={number ? "n" : undefined}><Bone of="value" /></td>)}</tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** A record's page: its name, then what it leads to and what happened, beside what it holds. */
export function LoadingRecord() {
  return (
    <div className="page">
      <div className="loading" role="status" aria-label={t("Loading")} data-loading="record">
        <div className="record-head">
          <BackButton />
          <div className="record-who"><div className="record-line"><Bone of="title" /></div><Bone of="sub" /></div>
        </div>
        <div className="record">
          <div className="record-grid">
            <div className="record-main">
              <div className="card block"><div className="block-head"><Bone of="pill" /><Bone of="pill" /></div><div className="rows">{SHAPES.plain(5)}</div></div>
              <div className="card block"><div className="block-head"><Bone of="sub" /></div><div className="rows">{SHAPES.plain(3)}</div></div>
            </div>
            <div className="record-side">
              <div className="card block"><div className="block-head"><Bone of="sub" /></div>{SHAPES.facts(8)}</div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

/** Home: its figures, then what waits beside what was opened lately. */
export function LoadingHome() {
  return (
    <div className="cards loading" role="status" aria-label={t("Loading")} data-loading="home">
      <div className="card record-figures home-glance">{[1, 2, 3, 4].map((n) => <div key={n} className="record-figure"><span className="figure-label"><Bone of="sub" /></span><span className="figure-value"><Bone of="value" /></span></div>)}</div>
      <div className="page-columns">
        <div className="card rows loading-rows">{SHAPES.rows(3)}</div>
        <div className="card block"><div className="block-head"><Bone of="sub" /></div><div className="rows">{SHAPES.plain(4)}</div></div>
      </div>
    </div>
  );
}

/** A card on its way: its name, where that's known, and a few lines. */
export function LoadingCard({ name }: { name?: string }) {
  return (
    <section className="card loading" role="status" aria-label={t("Loading")} data-loading="card">
      <h2>{name ?? <Bone of="name" />}</h2>
      <div className="rows">{SHAPES.plain(5)}</div>
    </section>
  );
}

/** A space's front: its main card beside another, which a phone shows first in Explore. */
export function LoadingFront({ of }: { of: "explore" | "decisions" | "ontology" }) {
  const explore = of === "explore";
  // Ontology's cards are named by the systems its types come from, which aren't known yet.
  const main = <LoadingCard name={explore ? t("Types") : of === "decisions" ? t("To do") : undefined} />;
  const beside = <LoadingCard name={explore ? t("Recently opened") : of === "decisions" ? t("Assigned to me") : t("Versions")} />;
  return <div className="page-columns">{explore && isPhone() ? <>{beside}{main}</> : <>{main}{beside}</>}</div>;
}

/** The layout a page has, from its address, while the page itself is on its way. `find` is a search beside its views. */
function shapeOf(path: string, view: string | null): { as: Shape | "tiles" | "charts" | "table" | "list" | "home" | "front"; views?: number; find?: boolean; card?: boolean } | "record" {
  const [space, section, one, more] = path.split("/").filter(Boolean);
  if (space === "explore") return one && !more ? "record" : { as: section ? "list" : "front" };
  if (space === "decisions") return { as: section && section !== "waiting" ? "list" : "front" };
  if (space === "apps") return { as: "charts", views: 4 };
  if (!space) return { as: "home" };
  if (space === "settings") {
    if (view === "channels" || view === "signin") return { as: "tiles" };
    return view === "access" ? { as: "table", views: 3 } : { as: "facts", card: true };
  }
  if (space === "build") {
    if (section === "agents") return one && one !== "new" ? "record" : { as: view === "models" ? "tiles" : "table", views: 4 };
    if (section === "apps" || section === "systems") return { as: "tiles", views: 2, find: section === "apps" };
    if (section === "model" && one) return "record";
    if (section === "changes" || section === "grow" || view === "changes") return { as: "rows", card: true };
    if (section === "model" || section === "ontology") return { as: view ? "table" : "front" };
    if (section === "data" && (one || view === "uploads")) return { as: "table", views: one ? undefined : 3 };
    return { as: "tiles", views: 3, find: true };
  }
  return { as: "words", card: false };
}

/** A whole page on its way: its name, which its tab knows already, and the layout its address says it has. */
export function LoadingPage({ path }: { path: string }) {
  const name = useTabName();
  const search = new URLSearchParams(window.location.search);
  const settings = path.startsWith("/settings");
  const shape = shapeOf(path, search.get(settings ? "tab" : "view"));
  if (shape === "record") return <LoadingRecord />;
  if (shape.as === "list" && !isPhone()) {
    return (
      <div className="page list-page">
        <PageHead title={name} />
        <LoadingList />
      </div>
    );
  }
  return (
    <div className="page">
      <PageHead title={settings ? t(SETTINGS_TITLE[tabOf(search, true)]) : path === "/build" ? t("Data") : name} mark={shape.find ? <Bone of="find" /> : null} back={!/^\/build\/(data|apps|agents)/.test(path)} />
      {shape.views ? (
        <div className="connect-filter loading" aria-hidden="true">
          <div className="ui-segmented">{times(shape.views, (i) => <Bone key={i} of="pill" />)}</div>
        </div>
      ) : null}
      {shape.as === "home" ? <LoadingHome /> : shape.as === "front" ? <LoadingFront of={path.startsWith("/explore") ? "explore" : path.startsWith("/build") ? "ontology" : "decisions"} /> : <Loading as={shape.as === "list" ? "table" : shape.as} card={shape.card} />}
    </div>
  );
}
