// One type of a change, or a part of its own, beside the page: what it will hold, what else changes about it, and its approval.

import { useState } from "react";
import { IconAdjustments, IconBolt, IconCheck, IconFlag } from "@tabler/icons-react";
import type { Me } from "../api";
import { formatNumber, label, levelName, plural, typePlural } from "../format";
import { Badge, Button } from "../ui";
import { SideSheet } from "../components/SideSheet";
import { TypeIcon } from "../components/TypeIcon";
import { Link } from "../router";
import { t } from "../i18n";
import { type Change, type Part, who } from "./ChangeShared";
import { actionName, DiffLines, WrittenDiff } from "./ChangeParts";
import { typeWords } from "./Model";

/** Where a value is read from, short: "erp · clients.name" is `name`. */
const column = (from?: string | null) => (from?.includes(" · ") ? from.split(/[.,]/).pop()?.trim() : undefined);

/** The systems a type's new values are read from. */
function sourcesOf(part?: Part): string[] {
  return [...new Set((part?.lines ?? []).map((l) => (l.from?.includes(" · ") ? l.from.split(" · ")[0] : undefined)).filter((s): s is string => Boolean(s)))];
}

/** A type's parts of a change: itself and its actions, those there's something to approve in. */
function toApprove(c: Change, type: string): Part[] {
  return c.parts.filter((p) => (p.part === type || p.type === type) && p.change !== "unchanged" && p.change !== "removed" && p.review.state !== "approved");
}

export function ChangeTypeSheet({ me, c, name, can, busy, onApprove, onClose }: { me: Me; c: Change; name: string; can: boolean; busy: boolean; onApprove: (parts: Part[]) => void; onClose: () => void }) {
  const [code, setCode] = useState(false);
  const part = c.parts.find((p) => p.part === name);
  const live = me.catalog.types.find((ty) => ty.name === name);
  const its = c.parts.filter((p) => p.kind === "action" && p.type === name && p.change !== "unchanged");
  const change = part?.change ?? "unchanged";
  const still = change === "unchanged" && !its.length;
  const lines = still ? [] : (part?.lines ?? []);
  const isNew = change === "new";

  // What it is and who may see it are said in the head and the foot, so they aren't lines as well.
  const isType = c.map.types.some((ty) => ty.name === name) || part?.kind === "type";
  const rest = lines.filter((l) => !l.field && !(l.mark === "+" && l.member) && !(isType && isNew && !l.from));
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
  const written = [part, ...its].filter((p): p is Part => Boolean(p && p.change !== "unchanged" && (p.written.draft || p.written.live)));
  const waiting = can ? toApprove(c, name) : [];
  const approved = !still && change !== "removed" && part?.review.state === "approved" ? part.review : undefined;

  return (
    <SideSheet
      title={isType ? typePlural(name) : (part?.name ?? name)}
      sub={what || undefined}
      mark={<span className="glyph">{isType || part?.type ? <TypeIcon me={me} type={part?.type ?? name} /> : <IconAdjustments size={16} aria-hidden="true" />}</span>}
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
          <h3 className="change-sheet-head">{change === "changed" ? t("New properties") : t("Properties")}</h3>
          <ul className="change-sheet-rows">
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
          <h3 className="change-sheet-head">{t("Changed")}</h3>
          <DiffLines lines={rest} />
        </section>
      ) : null}
      {links.length ? (
        <section aria-label={t("Links")}>
          <h3 className="change-sheet-head">{t("Links")}</h3>
          <div className="change-sheet-chips">
            {links.map((l, i) => (
              <span key={`${l.to} ${i}`} className="change-sheet-link" title={l.title ?? undefined}><TypeIcon me={me} type={l.to} />{typePlural(l.to)}</span>
            ))}
          </div>
        </section>
      ) : null}
      {rules.length ? (
        <section aria-label={t("Rules")}>
          <h3 className="change-sheet-head">{t("Rules")}</h3>
          <div className="change-sheet-chips">{rules.map((r) => <Badge key={r.name} tone="decide" title={r.title ?? undefined}><IconFlag size={14} aria-hidden="true" />{r.name}</Badge>)}</div>
        </section>
      ) : null}
      {actions.length || changedActions.length ? (
        <section aria-label={t("Actions")}>
          <h3 className="change-sheet-head">{t("Actions")}</h3>
          {actions.length ? <div className="change-sheet-chips">{actions.map((a) => <Badge key={a.name} title={a.title ?? undefined}><IconBolt size={14} aria-hidden="true" />{a.name}</Badge>)}</div> : null}
          {changedActions.map((a) => (
            <div key={a.part}>
              <p className="row-title">{actionName(a)}</p>
              <DiffLines lines={a.lines} />
            </div>
          ))}
        </section>
      ) : null}
      {part?.tried?.quarantined ? <p className="meta">{t("{n} rows left out", { n: formatNumber(part.tried.quarantined) })}</p> : null}
      {part?.widens && toApprove(c, name).length ? <p className="tools-warn">{t("More people can read this than before.")}</p> : null}
      {written.length ? (
        <section aria-label={t("Code")}>
          <Button variant="ghost" size="s" aria-expanded={code} onClick={() => setCode(!code)}>{code ? t("Hide code") : t("Show code")}</Button>
          {code ? written.map((p) => <WrittenDiff key={p.part} draft={p.written.draft} live={p.written.live} />) : null}
        </section>
      ) : null}
      {still ? <p className="meta flex-row"><IconCheck size={14} aria-hidden="true" />{t("Stays as it is")}</p> : null}
    </SideSheet>
  );
}
