// The page every record opens to, made from the model with nothing built for any type. Its name and what can be done to
// it come first, then what needs someone, its main numbers, and two columns: what it leads to and what happened on the
// left, what it holds on the right. What the reader can't see is counted as withheld. Set to a date (`?as_of=`), it
// shows the record as it stood, and nothing can be done from it.

import { useState } from "react";
import { IconBraces, IconDots, IconDownload, IconEraser, IconEye, IconFileText, IconFlag, IconHistory, IconPrinter, IconShare, IconSubtask } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { Link, navigate, useSearch } from "../router";
import { useTabTitle } from "../tabs";
import { asOfPath, formatDate, formatStamp, knownId, label, plural, typeLabel } from "../format";
import { t } from "../i18n";
import { Value } from "../components/Value";
import { RunBanner, type Run } from "../components/Runs";
import { Moves, watchedOf } from "../components/Moves";
import { WatchDialog } from "../components/Watch";
import { featuredActions, useApps } from "../apps";
import { MentionedIn, WhatItSays } from "../components/FactView";
import { DocumentReader, RecordFiles } from "../components/Documents";
import { typeLinks } from "../components/ModelGraph";
import { Notice, RecordNotices } from "../components/RecordParts";
import { Button, Dialog, Menu, NoPage, type MenuItem } from "../ui";
import { ShareDossier } from "./Exports";
import { OutsideLinks, OutsideSignal, SendForSigning, SignatureCard, useOutside } from "../components/Outside";
import { PartGrids } from "../components/PartGrid";
import { EraseSheet, ErasureCertificate, ErasureDecision, useErasures } from "../components/Erasure";
import { type SemanticObject, sectionOrder } from "./DossierTypes";
import { ByAction, Details, Figures, placed, RecordName, Tags } from "./DossierSections";
import { Related, tabbed } from "./DossierLinks";
import { Activity } from "./DossierTimeline";
import { QuoteProvider, QuoteSheet, type Opened } from "../components/Quote";
import { AsOf, AsOfDialog, Attention, RaiseSignal } from "./DossierSignals";
import { plainText } from "../values";
import { LoadingRecord } from "../components/Loading";

/** A dossier's read, as it is or as it stood on a date, shared with `ahead.ts`. */
export const dossierRead = (object: string, asOf?: string): Promise<SemanticObject> => tool("read", asOf ? { object, as_of: asOf } : { object });

export function Dossier({ me, typeName, id, onSignedOut }: { me: Me; typeName: string; id: string; onSignedOut: () => void }) {
  const object = `${typeName}/${id}`;
  const type = me.catalog.types.find((t) => t.name === typeName);
  const asOf = useSearch().get("as_of") ?? undefined;
  // Notes others write, agents' answers, runs and new values show as they happen. As it stood on a date, nothing does.
  const read = useLoad<SemanticObject>(() => dossierRead(object, asOf), [object, asOf], onSignedOut, { live: asOf ? undefined : { kinds: ["notes", "runs", "records"], types: [typeName] } });
  // Every run still live on it, each read through the guard on its own, so a person can decide or settle it here.
  // As it stood on a date, nothing can be done from it.
  const waiting = asOf ? [] : read.data?.actions?.runs ?? [];
  const runs = useLoad<Run[]>(() => Promise.all(waiting.map((id) => tool("proposal", { id }) as Promise<Run>)), [object, waiting.join(",")], onSignedOut, { live: { kinds: ["runs"], types: [typeName] } });
  // What the page's menu opens.
  const [json, setJson] = useState(false);
  const [raising, setRaising] = useState(false);
  const [making, setMaking] = useState(false);
  const [sharing, setSharing] = useState(false);
  const [watching, setWatching] = useState(false);
  const [dating, setDating] = useState(false);
  // Read again whenever the record changes, so its grids lock once it's finalized.
  const [round, setRound] = useState(0);
  // An installed app's own moves on its records come first, such as making a client of a lead.
  const apps = useApps();
  const featured = featuredActions(apps, typeName);
  // A record an installed app lets be sent for signing has its links for people outside.
  const signs = Boolean(apps?.some((a) => a.signs?.includes(typeName))) && !asOf && me.kind === "person";
  const outside = useOutside(object, signs);
  // Erasing a person: only someone cleared for everything sees any of it, and only on a model's own records.
  const eraser = Boolean(me.may_manage) && me.kind === "person" && !type?.builtin;
  const erasures = useErasures(object, eraser, round);
  const [erasing, setErasing] = useState(false);
  // The links shown as grids, whose records aren't listed again.
  const [grids, setGrids] = useState<string[]>([]);
  // A document's own text, open over its page.
  const [reading, setReading] = useState(false);
  // A document open beside the dossier at a passage a value or a note cites.
  const [opened, setOpened] = useState<Opened | null>(null);
  // The tab is named after the record, as the person may read its title; a withheld or erased one leaves the tab's
  // own name, the type and the key.
  const identity = read.data?.identity;
  const named = identity && !identity.erased?.title ? identity.title : undefined;
  useTabTitle(plainText(named) || undefined);

  if (read.problem) {
    return (
      <NoPage
        title={t("Nothing here")}
        data-dossier-missing={object}
        action={asOf ? (
          <div className="btn-row">
            <AsOf asOf={asOf} />
            <Link className="btn" href={asOfPath(object)}>{t("Back to now")}</Link>
          </div>
        ) : undefined}
      >
        {read.problem}
      </NoPage>
    );
  }
  const r = read.data;
  if (!r) return <LoadingRecord />;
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
  const { title, tags, figures, rows, more } = placed(shown, type);
  const links = tabbed(r, grids);
  const person = me.kind === "person";
  const menu: MenuItem[] = [
    ...(person && !past && !own ? [{ label: t("Open work"), icon: <IconSubtask size={15} />, onSelect: () => setMaking(true) }] : []),
    ...(past || own ? [] : [{ label: t("Raise a signal"), icon: <IconFlag size={15} />, onSelect: () => setRaising(true) }]),
    ...(person && !past ? [{ label: t("Watch"), icon: <IconEye size={15} />, onSelect: () => setWatching(true) }] : []),
    ...(own || past ? [] : [{ label: t("See an earlier day"), icon: <IconHistory size={15} />, onSelect: () => setDating(true) }]),
    ...(person && !past ? [
      // Shared as its address, so each person reads it again at their own clearance.
      { label: t("Share"), icon: <IconShare size={15} />, onSelect: () => setSharing(true) },
      { label: t("Export PDF"), icon: <IconPrinter size={15} />, onSelect: () => navigate(`${window.location.pathname}?report`) },
    ] : []),
    { label: t("View JSON"), icon: <IconBraces size={15} />, onSelect: () => setJson(true) },
    ...(eraser && !past && erasures.data && !asked && !erased ? ["divider" as const, { label: t("Erase personal data"), icon: <IconEraser size={15} />, danger: true, onSelect: () => setErasing(true) }] : []),
  ];

  // The value the open passage was read for, as the record has it now, to show beside the document.
  const quotedValue = opened?.value ? (r.values?.values ?? []).find((v) => v.name === opened.value && v.read_from) : undefined;
  const quoted = quotedValue?.read_from ? { name: quotedValue.name, kind: quotedValue.type, unit: quotedValue.unit, now: quotedValue.value, read: quotedValue.read_from } : undefined;

  return (
    <QuoteProvider opened={opened} open={setOpened}>
    <div className="page" data-dossier={object}>
      <header className="record-head">
        <div className="record-who">
          <div className="record-line">
            <RecordName r={r} e={title} object={object} onNames={own || past || !person ? undefined : reload} />
            <Tags tags={tags} />
          </div>
          <p className="meta record-sub">
            <span>{[typeLabel(typeName), isDocument ? "" : knownId(id)].filter(Boolean).join(" · ")}</span>
            {r.identity.other_names?.length ? (
              <span data-other-names>{t("Also {names}", { names: r.identity.other_names.map((n) => plainText(n.name)).join(", ") })}</span>
            ) : null}
          </p>
        </div>
        <div className="record-moves">
          {past || !outside.data ? null : <SendForSigning object={object} outside={outside.data} onSent={reload} />}
          {isDocument && kept("has_text") ? (
            <Button variant="primary" icon={<IconFileText size={16} aria-hidden="true" />} onClick={() => setReading(true)}>{t("Read")}</Button>
          ) : null}
          {!past && r.identity.can_download ? (
            <a className="btn" href={`/api/files/download?object=${encodeURIComponent(object)}`} download>
              <IconDownload size={16} aria-hidden="true" />
              {t("Download")}
            </a>
          ) : null}
          {past ? null : <Moves me={me} target={{ kind: "record", object, actions: r.actions?.actions ?? [] }} featured={featured} watch={false} onActed={reload} />}
          {asOf ? <AsOf asOf={asOf} shown={r.as_of} /> : null}
          <Menu label={t("More")} items={menu} trigger={<Button icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} data-record-menu />} />
        </div>
      </header>

      <div className="record">
        <Attention
          object={object}
          signals={r.signals?.open ?? []}
          me={me.id}
          works={person && !past && !own}
          canClose={person && !past}
          making={making}
          setMaking={setMaking}
          onChanged={reload}
        >
          {r.as_of ? (
            <Notice data-as-of={r.as_of} end={<Link href={asOfPath(object)}>{t("Back to now")}</Link>}>
              {t("Snapshot from {when}. Measures{links} and graph are current.", { when: formatStamp(r.as_of), links: todayLinks.length ? `, ${todayLinks.join(", ")}` : "" })}
            </Notice>
          ) : null}
          {r.identity.erased ? (
            <Notice data-erased-signal>
              {t("Personal data erased on {date}.", { date: formatStamp(r.identity.erased.at) })}
              {keptUntil ? ` ${t("{records} kept by law until {date}.", { records: plural(erased?.kept?.length ?? 0, t("frozen record"), t("frozen records")), date: formatDate(keptUntil) })}` : null}
            </Notice>
          ) : null}
          {asked && !past ? (
            <Notice wrong data-erasure-asked end={asked.you_can_decide ? <Link href={`/decisions?choice=${encodeURIComponent(`erasure:${asked.id}:erase`)}`}>{t("In Decisions")}</Link> : null}>
              {t("Erasure asked by {name} on {date}, waiting for another manager.", { name: asked.started_by, date: formatStamp(asked.started_at) })}
            </Notice>
          ) : null}
          <RecordNotices state={r.identity.state} />
          {outside.data && !past ? <OutsideSignal outside={outside.data} /> : null}
        </Attention>
        {(runs.data ?? []).map((run) => <RunBanner key={run.run} run={run} me={me.id} onChanged={reload} />)}
        {asked && !past ? (
          <section className="card erasure-card" aria-label={t("Decision")}>
            <ErasureDecision request={asked} onDecided={reload} />
          </section>
        ) : null}
        {erased && !past ? <ErasureCertificate request={erased} /> : null}
        <Figures figures={figures} />

        <div className="record-grid">
          <div className="record-main">
            {isDocument && !past ? <WhatItSays document={id} me={me} /> : null}
            {/* Its parts as grids, such as its lines, saved row by row through its app's own actions. */}
            {past || own ? null : <PartGrids object={object} round={round} onChanged={() => read.reload()} onShown={setGrids} />}
            {r.measures?.by_action?.length ? <ByAction records={r.measures.by_action} /> : null}
            {sectionOrder(type).map((name) =>
              name === "links" ? (
                <Related key={name} r={r} me={me} object={object} links={links} map={hasGraph} onSignedOut={onSignedOut} />
              ) : name === "history" ? (
                <Activity key={name} r={r} type={type} object={object} canWrite={person && !past} onChanged={reload} refresh={read.refresh} />
              ) : null,
            )}
          </div>
          <aside className="record-side">
            <Details r={r} me={me} object={object} rows={rows} more={more} past={past} onChanged={reload} />
            {outside.data && !past ? <SignatureCard object={object} outside={outside.data} /> : null}
            {outside.data && !past ? <OutsideLinks outside={outside.data} onChanged={reload} /> : null}
            {past || own ? null : <MentionedIn object={object} round={round} canDecide={person} />}
            {own ? null : <RecordFiles object={object} canAdd={person && !past} />}
          </aside>
        </div>
      </div>

      {erasing ? <EraseSheet object={object} title={r.identity.title ? <Value value={r.identity.title} /> : null} onClose={() => setErasing(false)} onAsked={reload} /> : null}
      {watching ? <WatchDialog me={me} watched={watchedOf({ kind: "record", object, actions: [] })} onClose={() => setWatching(false)} /> : null}
      {dating ? <AsOfDialog onClose={() => setDating(false)} /> : null}
      {raising ? <RaiseSignal object={object} onClose={() => setRaising(false)} onRaised={reload} /> : null}
      {json ? <Dialog open wide onOpenChange={(open) => (open ? null : setJson(false))} title="JSON"><pre className="source dossier-raw">{JSON.stringify(r, null, 2)}</pre></Dialog> : null}
      {reading ? <DocumentReader doc={{ id, filename: plainText(kept("filename")), title: plainText(r.identity.title), source: String(kept("source") ?? ""), page_count: Number(kept("pages") ?? 1) }} onClose={() => setReading(false)} /> : null}
      {sharing ? <ShareDossier object={object} title={<Value value={r.identity.title} />} onClose={() => setSharing(false)} /> : null}
      {opened && !past ? <QuoteSheet key={opened.passage.cite + (opened.value ?? "")} opened={opened} quoted={quoted} runs={runs.data ?? []} onClose={() => setOpened(null)} onDecided={reload} /> : null}
    </div>
    </QuoteProvider>
  );
}
