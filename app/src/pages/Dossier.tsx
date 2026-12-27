// The dossier: the page every record opens to, made from the model with nothing built for any type. It's the record's
// semantic object, the same `read` an agent makes, through the same guard at the reader's clearance, laid out for a
// person to read: measures first, each value with where it came from, links grouped with counts, the timeline, and
// the neighbourhood. What the reader can't see is counted as withheld, never left out.
//
// It can be set to a date, `?as_of=` in its address, to show the record as it stood then, at the reader's clearance
// now. It says so at the top, and it says which parts are worked out on today's data. Nothing can be done from it.

import { Fragment, useState, type ReactNode } from "react";
import { IconDownload, IconFileText, IconFlag, IconPrinter, IconShare } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { Link, useSearch } from "../router";
import { useTabTitle } from "../tabs";
import { asOfPath, formatDate, formatStamp, knownId, label, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { RecordLink, Value } from "../components/Value";
import { RunBanner, type Run } from "../components/Runs";
import { NotesSection } from "../components/Notes";
import { Moves } from "../components/Moves";
import { appHref, entryOf, featuredActions, useApps } from "../apps";
import { RecordGraph } from "./Graph";
import { MentionedIn, WhatItSays } from "../components/FactView";
import { DocumentReader, RecordFiles } from "../components/Documents";
import { RecordWork } from "../components/Work";
import { typeLinks } from "../components/ModelGraph";
import { RecordNotices } from "../components/RecordParts";
import { Button } from "../ui";
import { ShareDossier } from "./Exports";
import { OutsideLinks, OutsideSignal, SendForSigning, SignatureCard, useOutside } from "../components/Outside";
import { PartGrids } from "../components/PartGrid";
import { EraseSheet, ErasureCertificate, ErasureDecision, useErasures } from "../components/Erasure";
import { type SemanticObject, type SectionName, sectionOrder } from "./DossierTypes";
import { fill, plainText, MeasuresSection, ValuesSection, LinksSection } from "./DossierSections";
import { HistorySection, UndoMerge } from "./DossierTimeline";
import { QuoteProvider, QuoteSheet, type Opened } from "../components/Quote";
import { Signals, AsOf } from "./DossierSignals";

/** A dossier's read, as it is or as it stood on a date, shared with `ahead.ts`. */
export const dossierRead = (object: string, asOf?: string): Promise<SemanticObject> => tool("read", asOf ? { object, as_of: asOf } : { object });

export function Dossier({ me, typeName, id, onSignedOut }: { me: Me; typeName: string; id: string; onSignedOut: () => void }) {
  const object = `${typeName}/${id}`;
  const type = me.catalog.types.find((t) => t.name === typeName);
  const asOf = useSearch().get("as_of") ?? undefined;
  const read = useLoad<SemanticObject>(() => dossierRead(object, asOf), [object, asOf], onSignedOut);
  // Every run still live on it, each read through the guard on its own, so a person can decide or settle it here.
  // As it stood on a date, nothing can be done from it.
  const waiting = asOf ? [] : read.data?.actions?.runs ?? [];
  const runs = useLoad<Run[]>(() => Promise.all(waiting.map((id) => tool("proposal", { id }) as Promise<Run>)), [object, waiting.join(",")], onSignedOut);
  const [showRead, setShowRead] = useState(false);
  const [raising, setRaising] = useState(false);
  const [sharing, setSharing] = useState(false);
  // Read again whenever the record changes, so its grids lock once it's finalized.
  const [round, setRound] = useState(0);
  // An installed app's own moves on its records come first, such as making a client of a lead.
  const apps = useApps();
  const featured = featuredActions(apps, typeName);
  // A type an installed app has a table of leads back to that tab, where the person came from.
  const inApp = entryOf(apps, typeName);
  // A record an installed app lets be sent for signing has its links for people outside.
  const signs = Boolean(apps?.some((a) => a.signs?.includes(typeName))) && !asOf && me.kind === "person";
  const outside = useOutside(object, signs);
  // Erasing a person: only someone cleared for everything sees any of it, and only on a model's own records.
  const eraser = Boolean(me.may_manage) && me.kind === "person" && !type?.builtin;
  const erasures = useErasures(object, eraser, round);
  const [erasing, setErasing] = useState(false);
  // A document's own text, open over its dossier.
  const [reading, setReading] = useState(false);
  // A document open beside the dossier at a passage a value or a note cites.
  const [opened, setOpened] = useState<Opened | null>(null);
  // The tab is named after the record, as the person may read its title; a withheld or erased one leaves the tab's
  // own name, the type and the key.
  const identity = read.data?.identity;
  const named = identity && !identity.erased?.title ? identity.title : undefined;
  useTabTitle(typeof named === "string" ? named : named && typeof named === "object" && "untrusted_text" in named ? String((named as { untrusted_text: unknown }).untrusted_text) : undefined);

  if (read.problem) {
    return (
      <div className="page" data-dossier-missing={object}>
        <div className="eyebrow">{typeLabel(typeName)}</div>
        <h1 className="h1">{t("Nothing here")}</h1>
        <p className="lead">{read.problem}</p>
        {asOf ? (
          <div className="btn-row dossier-moves">
            <AsOf asOf={asOf} />
            <Link className="btn" href={asOfPath(object)}>{t("Back to now")}</Link>
          </div>
        ) : null}
      </div>
    );
  }
  const r = read.data;
  if (!r) return <div className="page quiet">{t("Loading…")}</div>;
  const past = Boolean(r.as_of);
  const todayLinks = (r.links?.links ?? []).filter((l) => l.shows === "today").map((l) => label(l.link).toLowerCase());
  const reload = () => {
    read.reload();
    runs.reload();
    outside.reload();
    setRound((n) => n + 1);
  };
  const requests = erasures.data?.requests ?? [];
  const asked = requests.find((q) => q.state === "asked");
  const erased = requests.find((q) => q.state === "done");
  const keptUntil = erased?.kept_erased ? null : erased?.kept_until;
  const isDocument = Boolean(type?.builtin) && typeName === "Document";
  const kept = (name: string) => r.values?.values.find((v) => v.name === name)?.value;
  const hasGraph = isDocument || typeLinks(me.catalog.types).some((p) => p.from === typeName || p.to === typeName);
  // Sepia's own things, such as a decision or an agent, open the same way, but nothing raises a signal on them.
  const own = !!type?.builtin;
  // A document's page leaves out what its name and its Read button already say, and a kind it hasn't got.
  const beside = (v: { name: string; value: unknown }) => !(v.name === "has_text" || (v.name === "filename" && plainText(v.value) === plainText(r.identity.title)) || (v.name === "kind" && !v.value));
  const shown = isDocument && r.values ? { ...r, values: { ...r.values, values: r.values.values.filter(beside) } } : r;
  const sections: Record<SectionName, ReactNode> = {
    measures: <MeasuresSection key="measures" r={r} type={type} />,
    values: (
      <Fragment key="values">
        {isDocument && !past ? <WhatItSays document={id} me={me} /> : null}
        <ValuesSection r={shown} type={type} me={me} object={object} names={own || past || me.kind !== "person" ? undefined : reload} />
      </Fragment>
    ),
    links: (
      <Fragment key="links">
        <LinksSection r={r} object={object} />
        {past || own ? null : <MentionedIn object={object} round={round} canDecide={me.kind === "person"} />}
      </Fragment>
    ),
    history: <HistorySection key="history" r={r} type={type} onChanged={reload} />,
  };

  // The value the open passage was read for, as the record has it now, to show beside the document.
  const quotedValue = opened?.value ? (r.values?.values ?? []).find((v) => v.name === opened.value && v.read_from) : undefined;
  const quoted = quotedValue?.read_from ? { name: quotedValue.name, kind: quotedValue.type, unit: quotedValue.unit, now: quotedValue.value, read: quotedValue.read_from } : undefined;

  // Sepia's own records have no work, files or signing beside them, so without a graph theirs is one column.
  const aside = hasGraph || !own;

  return (
    <QuoteProvider opened={opened} open={setOpened}>
    <div className="page dossier" data-dossier={object}>
      <div className="dossier-head">
        <div className="grow">
          <div className="eyebrow">
            {inApp ? (
              <Link href={appHref(inApp.app.app, inApp.entry.name)}>{t(inApp.entry.label)}</Link>
            ) : (
              <Link href={`/explore/${typeName}`}>{typePlural(typeName)}</Link>
            )}
            <span>/</span>
            <span className="type">
              {[typeLabel(typeName), isDocument ? "" : knownId(id)].filter(Boolean).join(" · ")}
            </span>
          </div>
          <h1 className="h1">
            {r.identity.erased?.title ? <span className="erased">{t("Erased")}</span> : <Value value={r.identity.title} />}
          </h1>
          {r.identity.other_names?.length ? (
            <p className="meta" data-other-names>{t("Also {names}", { names: r.identity.other_names.map((n) => plainText(n.name)).join(", ") })}</p>
          ) : null}
        </div>
        {own ? null : <AsOf asOf={asOf} shown={r.as_of} />}
      </div>

      <div className="btn-row dossier-moves">
        {past || !outside.data ? null : <SendForSigning object={object} outside={outside.data} onSent={reload} />}
        {past ? null : <Moves me={me} target={{ kind: "record", object, actions: r.actions?.actions ?? [] }} featured={featured} onActed={reload} />}
        {isDocument && kept("has_text") ? (
          <Button variant="primary" icon={<IconFileText size={16} aria-hidden="true" />} onClick={() => setReading(true)}>{t("Read")}</Button>
        ) : null}
        {!past && r.identity.can_download ? (
          <a className="btn" href={`/api/files/download?object=${encodeURIComponent(object)}`} download>
            <IconDownload size={16} aria-hidden="true" />
            {t("Download")}
          </a>
        ) : null}
        <span className="grow" />
        {eraser && !past && erasures.data && !asked && !erased ? (
          <Button onClick={() => setErasing(true)} data-erase>
            {t("Erase personal data")}
          </Button>
        ) : null}
        {past || own ? null : <Button variant="ghost" icon={<IconFlag size={16} aria-hidden="true" />} onClick={() => setRaising(true)}>{t("Raise a signal")}</Button>}
        {/* Shared as its address, so each person reads it again at their own clearance. */}
        {past || me.kind !== "person" ? null : <Button variant="ghost" icon={<IconShare size={16} aria-hidden="true" />} onClick={() => setSharing(true)}>{t("Share")}</Button>}
        {past || me.kind !== "person" ? null : (
          <Link className="btn ghost" href={`${window.location.pathname}?report`}>
            <IconPrinter size={16} aria-hidden="true" />
            {t("Export PDF")}
          </Link>
        )}
      </div>

      {r.as_of ? (
        <div className="signal info mt-4" data-as-of={r.as_of}>
          <span className="grow">
            {t("Snapshot from {when}. Measures{links} and graph are current.", { when: formatStamp(r.as_of), links: todayLinks.length ? `, ${todayLinks.join(", ")}` : "" })}
          </span>
          <Link href={asOfPath(object)}>{t("Back to now")}</Link>
        </div>
      ) : null}
      {r.identity.erased ? (
        <div className="signal info mt-2" data-erased-signal>
          {t("Personal data erased on {date}.", { date: formatStamp(r.identity.erased.at) })}
          {keptUntil ? ` ${t("{records} kept by law until {date}.", { records: plural(erased?.kept?.length ?? 0, t("frozen record"), t("frozen records")), date: formatDate(keptUntil) })}` : null}
        </div>
      ) : null}
      {asked && !past ? (
        <div className="signal mt-2" data-erasure-asked>
          <span className="grow">{t("Erasure asked by {name} on {date}, waiting for another manager.", { name: asked.started_by, date: formatStamp(asked.started_at) })}</span>
          {asked.you_can_decide ? <Link href={`/decisions?choice=${encodeURIComponent(`erasure:${asked.id}:erase`)}`}>{t("In Decisions")}</Link> : null}
        </div>
      ) : null}
      {asked && !past ? (
        <div className="mt-2">
          <ErasureDecision request={asked} onDecided={reload} />
        </div>
      ) : null}
      {erased && !past ? (
        <div className="mt-2">
          <ErasureCertificate request={erased} />
        </div>
      ) : null}
      {erasing ? <EraseSheet object={object} title={r.identity.title ? <Value value={r.identity.title} /> : null} onClose={() => setErasing(false)} onAsked={reload} /> : null}
      <RecordNotices state={r.identity.state} className="mt-2" />
      {(r.identity.merges ?? []).map((m) => (
        <div className="signal info mt-2" key={m.object} data-merged={m.object}>
          <span className="grow">
            {t("Merged with {type} {id}{by}{at}.", {
              type: typeLabel(typeName).toLowerCase(),
              id: m.object.slice(m.object.indexOf("/") + 1),
              by: m.by ? t(", by {name}", { name: m.by }) : t(", by the sync"),
              at: m.at ? `, ${formatStamp(m.at)}` : "",
            })}
          </span>
          {m.can_undo && !past ? <UndoMerge object={object} merged={m.object} onDone={reload} /> : null}
        </div>
      ))}
      {(r.identity.confirmed_matches ?? []).map((m) => {
        const other = m.from === object ? m.to : m.from;
        return (
          <div className="signal info mt-2" key={m.match} data-confirmed-match={m.match}>
            <span className="grow">
              {fill(t("Confirmed as the same as {type} {record}{by}{at}"), {
                type: typeLabel(other.slice(0, other.indexOf("/"))).toLowerCase(),
                record: <RecordLink object={other} />,
                by: m.by ? t(", by {name}", { name: m.by }) : "",
                at: m.at ? `, ${formatStamp(m.at)}` : "",
              })}
              {m.why ? <>: <Value value={m.why} /></> : "."}
            </span>
          </div>
        );
      })}
      {outside.data && !past ? <OutsideSignal outside={outside.data} /> : null}
      {(runs.data ?? []).map((run) => (
        <div className="mt-2" key={run.run}>
          <RunBanner run={run} me={me.id} onChanged={reload} />
        </div>
      ))}

      {reading ? <DocumentReader doc={{ id, filename: plainText(kept("filename")), title: plainText(r.identity.title), source: String(kept("source") ?? ""), page_count: Number(kept("pages") ?? 1) }} onClose={() => setReading(false)} /> : null}
      {sharing ? <ShareDossier object={object} title={<Value value={r.identity.title} />} onClose={() => setSharing(false)} /> : null}
      <div className="fold-box">
        <div className={aside ? "with-aside section" : "section"}>
          <div>
            <Signals object={object} signals={r.signals?.open ?? []} onChanged={reload} canClose={me.kind === "person" && !past} raising={raising && !past} setRaising={setRaising} />
            {outside.data && !past ? <SignatureCard object={object} outside={outside.data} /> : null}
            {/* Its parts as grids, such as its lines, saved row by row through its app's own actions. */}
            {past || own ? null : <PartGrids object={object} round={round} onChanged={() => read.reload()} />}
            {/* The record's notes go just before its timeline, wherever the model puts that. */}
            {sectionOrder(type).flatMap((name) =>
              name === "history" ? [<NotesSection key="notes" object={object} events={r.history?.events ?? []} canWrite={me.kind === "person" && !past} onChanged={reload} />, sections[name]] : [sections[name]],
            )}
          </div>
          {aside ? <aside>
            {hasGraph ? (
              <section aria-label={t("Neighbourhood")}>
                <div className="section-head">
                  <h2 className="h2">{t("Neighbourhood")}</h2>
                </div>
                <RecordGraph me={me} start={object} height={260} onSignedOut={onSignedOut} compact />
              </section>
            ) : null}
            {me.kind === "person" && !past && !own ? (
              <div className="section">
                <RecordWork object={object} me={me.id} />
              </div>
            ) : null}
            {outside.data && !past && (outside.data.links.length || outside.data.offers.length) ? (
              <div className="section">
                <OutsideLinks outside={outside.data} onChanged={reload} />
              </div>
            ) : null}
            {!own ? (
              <div className="section">
                <RecordFiles object={object} canAdd={me.kind === "person" && !past} />
              </div>
            ) : null}
          </aside> : null}
        </div>
        <div className="section">
          <Button size="s" variant="ghost" onClick={() => setShowRead((s) => !s)}>{showRead ? t("Hide JSON") : t("View JSON")}</Button>
          {showRead ? <pre className="source dossier-raw">{JSON.stringify(r, null, 2)}</pre> : null}
        </div>
      </div>
      {opened && !past ? <QuoteSheet key={opened.passage.cite + (opened.value ?? "")} opened={opened} quoted={quoted} runs={runs.data ?? []} onClose={() => setOpened(null)} onDecided={reload} /> : null}
    </div>
    </QuoteProvider>
  );
}
