// Saved work for readers who never open Sepia: a board embedded in another page, and a dossier
// shared and exported as a PDF. Each export is one `export` call, run at the exporter's clearance and on the record,
// and says whose view it is. Saving it as a PDF is the browser's print, so the file holds exactly what's on screen.

import { useState, type FormEvent, type ReactNode } from "react";
import { IconCopy, IconLock, IconPrinter } from "@tabler/icons-react";
import { saved, tool, type ExportView, type Me, type Source } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { formatUtc, label, levelName, plural, recordPath, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { Chart, type ChartResult } from "../components/Chart";
import { InUtc, Value, Withheld } from "../components/Value";
import { Button, Dialog, Segmented, TextInput } from "../ui";
import { eventText } from "./DossierTimeline";
import type { SemanticObject } from "./DossierTypes";

/** "Your view, at Internal", or whose it is when it's someone else's, as every export says at its top. */
function whoseView(view: ExportView | undefined, me?: { id: string }): string {
  if (!view) return "";
  const level = levelName(view.level);
  const at = view.compartments.length ? t("{level} with {compartments}", { level, compartments: view.compartments.join(", ") }) : level;
  if (me && view.by === me.id) return t("Your view, at {at}", { at });
  if (view.by.startsWith("embed:")) return t("Not signed in: the embed's view, at {at}", { at });
  return t("{who}'s view, at {at}", { who: view.by, at });
}

type ExportedChart = { id: number; title: string; kind: string; width: number; withheld?: boolean; source?: Source; result?: ChartResult };
type BoardExport = {
  kind: "board";
  board: number;
  title: string;
  /** Whose board it is. Nobody signed in to an embed is told. */
  owner: string | null;
  about?: { object: string; title: unknown } | null;
  charts: ExportedChart[];
  view: ExportView;
  signed_in?: boolean;
};

/** A board's charts as an export holds them: each as it read for its reader, or withheld, with nothing of it. */
function ExportedCharts({ charts }: { charts: ExportedChart[] }) {
  if (charts.length === 0) return <p className="soft">{t("Nothing on this board.")}</p>;
  return (
    <div className="board-grid exported-grid">
      {charts.map((c) =>
        c.withheld ? (
          <div key={c.id} className="card chart-card withheld-card" style={{ gridColumn: `span ${c.width}` }} data-withheld>
            <div className="chart-head"><span className="chart-title grow">{c.title}</span></div>
            <p className="withheld-card-text"><IconLock size={13} aria-hidden="true" /> {t("Withheld: needs more clearance.")}</p>
          </div>
        ) : c.kind === "heading" ? (
          <h2 key={c.id} className="board-heading">{c.title}</h2>
        ) : (
          <div key={c.id} className="card chart-card" style={{ gridColumn: `span ${c.width}` }} data-chart={c.id}>
            <div className="chart-head"><span className="chart-title grow" title={c.title}>{c.title}</span></div>
            {c.result && "error" in c.result && c.result.error ? (
              <p className="widget-problem">{c.result.error === "needs_record" ? c.result.message : t("Couldn't be read when this was exported.")}</p>
            ) : c.result ? (
              <Chart kind={c.kind} result={c.result} source={c.source} />
            ) : null}
          </div>
        ),
      )}
    </div>
  );
}

/** A board embedded in another page. It's read as whoever is signed in to Sepia in this browser, or, with nobody
 * signed in, as the embed itself, at the level it was made for. Nothing on it leads into the rest of Sepia except a
 * link that opens the board in a tab of its own. */
export function EmbedView({ secret }: { secret: string }) {
  const read = useLoad<BoardExport>(async () => {
    const response = await fetch(`/api/embed/${encodeURIComponent(secret)}`, { credentials: "same-origin" });
    const value = await response.json().catch(() => ({ error: "bad_reply", message: t("Sepia's reply couldn't be read.") }));
    if (value?.error) throw new Error(value.message ?? value.error);
    return value;
  }, [secret]);
  const r = read.data;
  return (
    <div className="embed" data-loaded={r ? "" : undefined}>
      {read.problem ? <p className="problem">{read.problem}</p> : null}
      {r ? (
        <>
          <header className="embed-head">
            <h1 className="h2 grow">{r.title}</h1>
            <span className="meta" data-whose>{r.signed_in ? whoseView(r.view, { id: r.view.by }) : t("Not signed in: shown at {level}", { level: levelName(r.view.level) })}</span>
          </header>
          {/* The charts only show: clicking one would lead into Sepia inside someone else's page. */}
          <div className="embed-static">
            <ExportedCharts charts={r.charts} />
          </div>
        </>
      ) : null}
    </div>
  );
}

/** Sharing a dossier: it goes as the record's address, so each person reads it again at their own clearance. */
export function ShareDossier({ object, title, onClose }: { object: string; title: ReactNode; onClose: () => void }) {
  const [kind, setKind] = useState<"person" | "team">("person");
  const [who, setWho] = useState("");
  const [problem, setProblem] = useState<string>();
  const shares = useLoad(() => saved.shareDossier(object), [object]);
  const share = async (event: FormEvent) => {
    event.preventDefault();
    setProblem(undefined);
    try {
      await saved.shareDossier(object, kind === "team" ? { team: who.trim() } : { person: who.trim() });
      setWho("");
      shares.reload();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const link = `${window.location.origin}${recordPath(object)}`;
  return (
    <Dialog open onOpenChange={(o) => (o ? null : onClose())} title={<>{t("Share")} {title}</>} description={t("Read at their own clearance.")} footer={<Button onClick={onClose}>{t("Done")}</Button>}>
      <div className="btn-row">
        <TextInput className="grow" readOnly aria-label={t("Dossier link")} value={link} />
        <Button icon={<IconCopy size={15} />} onClick={() => void navigator.clipboard?.writeText(link)}>{t("Copy link")}</Button>
      </div>
      <form className="btn-row mt-3" onSubmit={share}>
        <Segmented aria-label={t("Share with")} value={kind} onChange={setKind} options={[{ value: "person", label: t("A person") }, { value: "team", label: t("A team") }]} />
        <TextInput className="grow" value={who} onChange={(e) => setWho(e.target.value)} placeholder={kind === "team" ? t("Team ID") : t("Person ID")} aria-label={kind === "team" ? t("Team ID") : t("Person ID")} />
        <Button type="submit" variant="primary" disabled={!who.trim()}>{t("Share")}</Button>
      </form>
      {problem ? <p className="problem mt-2" role="alert">{problem}</p> : null}
      {shares.data?.shares.length ? (
        <div className="card rows mt-3" aria-label={t("Shared with")}>
          {shares.data.shares.map((s) => (
            <div key={s.id} className="row">
              <div className="grow">
                <div className="row-title">{s.person ?? s.team}</div>
                <div className="row-sub">{s.team ? t("Team") : t("Person")}</div>
              </div>
              <Button size="s" variant="ghost" onClick={() => saved.shareDossier(object, { remove: s.id }).then(shares.reload, (error) => setProblem(describe(error)))}>{t("Stop sharing")}</Button>
            </div>
          ))}
        </div>
      ) : null}
    </Dialog>
  );
}

type DossierExport = SemanticObject & { kind: "dossier"; view: ExportView };

/** A dossier exported as a PDF: the record as the person exporting reads it, every part of it, saying whose view
 * it is. What they can't read is withheld and isn't counted. Its times are in UTC, since the PDF is passed on. */
export function DossierReport(props: ReportProps) {
  return <InUtc value><Report {...props} /></InUtc>;
}

type ReportProps = { me: Me; onSignedOut: () => void; typeName: string; id: string };

function Report({ me, onSignedOut, typeName, id }: ReportProps) {
  const object = `${typeName}/${id}`;
  const read = useLoad<DossierExport>(() => tool("export", { object }), [object], onSignedOut);
  const r = read.data;
  const type = me.catalog.types.find((t) => t.name === typeName);
  const withheldLine = (n: number | undefined, one: string, many: string) => (n ? <p className="meta"><IconLock size={13} aria-hidden="true" /> {t("{count} withheld", { count: plural(n, one, many) })}</p> : null);
  return (
    <div className="report" data-loaded={r ? "" : undefined}>
      <header className="report-bar">
        <Link className="btn ghost" href={recordPath(object)}>{t("Back to the dossier")}</Link>
        <span className="grow" />
        <Button icon={<IconPrinter className="icon" aria-hidden="true" />} onClick={() => window.print()} disabled={!r}>{t("Save as PDF")}</Button>
      </header>
      {read.problem ? <p className="problem">{read.problem}</p> : null}
      {r ? (
        <article className="card paper" aria-label={t("Dossier export")}>
          <div className="eyebrow">Sepia · {typeLabel(typeName)}</div>
          <h1 className="h1"><Value value={r.identity.title} /></h1>
          <dl className="pairs mt-6">
            <dt>{t("Whose view")}</dt><dd data-whose>{whoseView(r.view, me)}</dd>
            <dt>{t("Exported")}</dt><dd>{formatUtc(r.view.at)} UTC</dd>
            <dt>{t("Record")}</dt><dd className="source">{r.object}</dd>
          </dl>
          <p className="meta">{t("Withheld values aren't counted.")} {t("Times are in UTC.")}</p>
          {r.measures?.measures.length ? (
            <section className="section" aria-label={t("Measures")}>
              <h2 className="h2">{t("Measures")}</h2>
              <dl className="pairs">
                {r.measures.measures.map((m) => (
                  <div key={m.name} className="contents"><dt>{label(m.name, m.unit)}</dt><dd><Value value={m.value} unit={m.unit} /></dd></div>
                ))}
              </dl>
              {withheldLine(r.measures.withheld, t("measure"), t("measures"))}
            </section>
          ) : null}
          <section className="section" aria-label={t("Values")}>
            <h2 className="h2">{t("Values")}</h2>
            <table className="table">
              <thead><tr><th>{t("Property")}</th><th>{t("Value")}</th><th>{t("From")}</th></tr></thead>
              <tbody>
                {(r.values?.values ?? []).map((v) => (
                  <tr key={v.name} data-value={v.name}>
                    <td className="soft">{label(v.name, v.unit)}</td>
                    <td><Value value={v.value} unit={v.unit} /></td>
                    <td className="source">{v.source ? `${v.source.system}` : ""}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            {withheldLine(r.values?.withheld, t("value"), t("values"))}
          </section>
          {r.links?.links.length || r.links?.withheld ? (
            <section className="section" aria-label={t("Linked")}>
              <h2 className="h2">{t("Linked")}</h2>
              <dl className="pairs">
                {(r.links?.links ?? []).map((l) => (
                  <div key={l.link} className="contents" data-link={l.link}>
                    <dt>{label(l.link)}</dt>
                    <dd>
                      <span data-count>{l.to ? plural(l.count, typeLabel(l.to).toLowerCase(), typePlural(l.to).toLowerCase()) : plural(l.count, t("record"), t("records"))}</span>
                      {l.first.length ? <span className="meta"> · {l.first.map((x, i) => <span key={x.object}>{i ? ", " : ""}<Value value={x.title} /></span>)}{l.count > l.first.length ? ", …" : ""}</span> : null}
                    </dd>
                  </div>
                ))}
              </dl>
              {withheldLine(r.links?.withheld, t("link"), t("links"))}
            </section>
          ) : null}
          {r.history?.events.length ? (
            <section className="section" aria-label={t("Timeline")}>
              <h2 className="h2">{t("Timeline")}</h2>
              <table className="table">
                <tbody>
                  {r.history.events.map((e) => (
                    <tr key={e.part}><td className="meta report-when">{formatUtc(e.at)}</td><td>{eventText(e, type)}</td></tr>
                  ))}
                </tbody>
              </table>
            </section>
          ) : null}
          {!r.values && !r.links ? <p className="soft"><Withheld /></p> : null}
        </article>
      ) : null}
    </div>
  );
}
