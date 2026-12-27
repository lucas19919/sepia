// One type of a change, beside its map: what it will hold, what else changes about it, and its approval.

import { IconBolt, IconCheck, IconFlag } from "@tabler/icons-react";
import type { Me } from "../api";
import { formatNumber, label, levelName, plural, typePlural } from "../format";
import { Button } from "../ui";
import { TitledSheet } from "../components/SideSheet";
import { TypeIcon } from "../components/TypeIcon";
import { Link } from "../router";
import { t } from "../i18n";
import { type Change, type Part, who } from "./ChangeShared";
import { actionName, DiffLines, useChangeColours } from "./ChangeParts";
import { typeWords } from "./Model";

/** Where a value is read from, short: "erp · clients.name" is `name`. */
const column = (from?: string | null) => (from?.includes(" · ") ? from.split(/[.,]/).pop()?.trim() : undefined);

/** The systems a type's new values are read from. */
export function sourcesOf(part?: Part): string[] {
  return [...new Set((part?.lines ?? []).map((l) => (l.from?.includes(" · ") ? l.from.split(" · ")[0] : undefined)).filter((s): s is string => Boolean(s)))];
}

/** A type's parts of a change: itself and its actions, those there's something to approve in. */
export function toApprove(c: Change, type: string): Part[] {
  return c.parts.filter((p) => p.type === type && p.change !== "unchanged" && p.change !== "removed" && p.review.state !== "approved");
}

export function ChangeTypeSheet({ me, c, name, can, busy, onApprove, onClose }: { me: Me; c: Change; name: string; can: boolean; busy: boolean; onApprove: (parts: Part[]) => void; onClose: () => void }) {
  const colourOf = useChangeColours(me, c);
  const part = c.parts.find((p) => p.part === name);
  const live = me.catalog.types.find((ty) => ty.name === name);
  const its = c.parts.filter((p) => p.kind === "action" && p.type === name && p.change !== "unchanged");
  const change = part?.change ?? "unchanged";
  const still = change === "unchanged" && !its.length;
  const lines = still ? [] : (part?.lines ?? []);
  const isNew = change === "new";

  // What it is and who may see it are said in the head and the foot, so they aren't lines as well.
  const rest = lines.filter((l) => !l.field && !(l.mark === "+" && l.member) && !(isNew && !l.from));
  const properties = still
    ? (live?.members ?? []).filter((m) => m.kind === "property").map((m) => ({ name: m.label ?? label(m.name), kind: typeWords(m.type ?? "", m.values), from: undefined, title: m.meaning }))
    : lines.flatMap((l) =>
        l.field
          ? [{ name: l.field.name, kind: typeWords(l.field.kind, Array(l.field.values).fill("")), from: column(l.from), title: [l.text, l.from].filter(Boolean).join(" · ") }]
          : l.mark === "+" && l.member?.of === "function"
            ? [{ name: l.member.name, kind: t("Worked out"), from: undefined, title: l.text }]
            : [],
      );
  const links = still
    ? (live?.members ?? []).filter((m) => m.kind === "link" && m.to).map((m) => ({ to: m.to!, title: m.meaning }))
    : lines.filter((l) => l.mark === "+" && l.member?.of === "link").map((l) => ({ to: l.member!.to!, title: l.text }));
  const rules = still ? (live?.rules ?? []).map((r) => ({ name: label(r.name), title: r.meaning })) : lines.filter((l) => l.mark === "+" && l.member?.of === "rule").map((l) => ({ name: l.member!.name, title: l.text }));
  const actions = still ? (live?.actions ?? []).map((a) => ({ name: label(a.name), title: a.meaning })) : its.filter((a) => a.change === "new").map((a) => ({ name: actionName(a), title: a.lines[0]?.text }));
  const changedActions = its.filter((a) => a.change !== "new");
  const from = sourcesOf(part);
  const records = part?.tried?.records;
  const what = [records != null ? plural(records, t("record"), t("records")) : undefined, from.length ? from.join(", ") : undefined].filter(Boolean).join(" · ");
  const waiting = can ? toApprove(c, name) : [];
  const approved = !still && change !== "removed" && part?.review.state === "approved" ? part.review : undefined;

  return (
    <TitledSheet
      title={typePlural(name)}
      what={what || undefined}
      icon={<TypeIcon me={me} type={name} colour={colourOf(name)} />}
      onClose={onClose}
      foot={
        still ? (
          live ? <Link className="btn" href={`/build/model/${encodeURIComponent(name)}`}>{t("Open in Ontology")}</Link> : undefined
        ) : (
          <>
            {part ? <span className="grow meta" data-readers>{t("Who can read: {level}", { level: levelName(part.needs) })}</span> : <span className="grow" />}
            {waiting.length ? (
              <Button variant="primary" disabled={busy} onClick={() => onApprove(waiting)}>{t("Approve")}</Button>
            ) : approved ? (
              <span className="kind ok">{approved.kept_from ? t("Approved (v{n})", { n: approved.kept_from }) : t("Approved by {who}", { who: who(me, approved.by) })}</span>
            ) : null}
          </>
        )
      }
    >
      {properties.length ? (
        <section aria-label={t("Properties")}>
          <h3 className="cs-head">{change === "changed" ? t("New properties") : t("Properties")}</h3>
          <ul className="cs-rows">
            {properties.map((p) => (
              <li key={p.name} title={p.title ?? undefined}>
                <span>{p.name}</span>
                <span className="meta">{p.kind}</span>
                {/* A value several columns make has no column of its own to name. */}
                <span className={p.from === "worked out in its query" ? "meta" : "meta mono truncate"}>{p.from === "worked out in its query" ? t("Worked out") : (p.from ?? "")}</span>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
      {rest.length ? (
        <section aria-label={t("Changed")}>
          <h3 className="cs-head">{t("Changed")}</h3>
          <DiffLines lines={rest} />
        </section>
      ) : null}
      {links.length ? (
        <section aria-label={t("Links")}>
          <h3 className="cs-head">{t("Links")}</h3>
          <div className="cs-chips">
            {links.map((l, i) => (
              <span key={`${l.to} ${i}`} className="cs-link" title={l.title ?? undefined}><TypeIcon me={me} type={l.to} colour={colourOf(l.to)} />{typePlural(l.to)}</span>
            ))}
          </div>
        </section>
      ) : null}
      {rules.length ? (
        <section aria-label={t("Rules")}>
          <h3 className="cs-head">{t("Rules")}</h3>
          <div className="cs-chips">{rules.map((r) => <span key={r.name} className="tag decide" title={r.title ?? undefined}><IconFlag size={14} aria-hidden="true" />{r.name}</span>)}</div>
        </section>
      ) : null}
      {actions.length || changedActions.length ? (
        <section aria-label={t("Actions")}>
          <h3 className="cs-head">{t("Actions")}</h3>
          {actions.length ? <div className="cs-chips">{actions.map((a) => <span key={a.name} className="tag" title={a.title ?? undefined}><IconBolt size={14} aria-hidden="true" />{a.name}</span>)}</div> : null}
          {changedActions.map((a) => (
            <div key={a.part}>
              <p className="row-title">{actionName(a)}</p>
              <DiffLines lines={a.lines} />
            </div>
          ))}
        </section>
      ) : null}
      {part?.tried?.quarantined ? <p className="meta">{t("{n} rows left out", { n: formatNumber(part.tried.quarantined) })}</p> : null}
      {part?.widens && toApprove(c, name).length ? <p className="x-warn">{t("More people can read this than before.")}</p> : null}
      {still ? <p className="meta cs-same"><IconCheck size={14} aria-hidden="true" />{t("Stays as it is")}</p> : null}
    </TitledSheet>
  );
}
