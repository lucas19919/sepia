// Side-by-side semantic ontology diff: compares Version N (live) against Version N+1 (draft) across types, fields,
// links, functions, rules, actions, and effective clearance requirements, spotlighting security relaxations and
// breaking changes before a person approves and publishes.

import { useState, type ReactNode } from "react";
import { IconAlertTriangle, IconArrowRight, IconBolt, IconFlag, IconLock, IconShieldAlert } from "@tabler/icons-react";
import type { Me } from "../api";
import { formatNumber, label, levelName, typePlural } from "../format";
import { Badge, Button, LinkButton, None } from "../ui";
import { TypeIcon } from "./TypeIcon";
import { t } from "../i18n";
import type { ActionDiff, ChangeKind, FunctionDiff, LinkDiff, NeedSpec, OntologyDiff as DiffData, PropertyDiff, RuleDiff, SecurityDiff, TypeDiff } from "../pages/ChangeShared";

type Filter = "all" | "security" | "breaking";

function formatNeed(need?: NeedSpec | null): string {
  if (!need) return "—";
  const base = levelName(need.level);
  return need.compartments.length ? `${base} · ${need.compartments.join(", ")}` : base;
}

function changeTone(kind: ChangeKind): "ok" | "alert" | "decide" {
  if (kind === "added") return "ok";
  if (kind === "removed") return "alert";
  return "decide";
}

function changeLabel(kind: ChangeKind): string {
  if (kind === "added") return t("Added");
  if (kind === "removed") return t("Removed");
  return t("Changed");
}

function SecurityTag({ diff, eyesRelaxed }: { diff: SecurityDiff; eyesRelaxed?: boolean }) {
  if (diff.direction === "relaxed" || eyesRelaxed) {
    return (
      <Badge tone="alert">
        <IconShieldAlert size={13} aria-hidden="true" />
        {eyesRelaxed && diff.direction !== "relaxed" ? t("Fewer approvals") : t("Access widened")}
      </Badge>
    );
  }
  if (diff.direction === "tightened") {
    return (
      <Badge tone="ok">
        <IconLock size={13} aria-hidden="true" />
        {t("Tightened")}
      </Badge>
    );
  }
  return null;
}

function SideRow({
  kind,
  name,
  before,
  after,
  security,
  breaking,
  eyesRelaxed,
  icon,
}: {
  kind: ChangeKind;
  name: string;
  before: string;
  after: string;
  security: SecurityDiff;
  breaking?: boolean;
  eyesRelaxed?: boolean;
  icon?: ReactNode;
}) {
  const relaxed = security.direction === "relaxed" || Boolean(eyesRelaxed);
  return (
    <div className={`odiff-row${relaxed ? " odiff-row-alert" : ""}`}>
      <div className="odiff-name">
        <span className={`odiff-mark ${kind}`}>{kind === "added" ? "+" : kind === "removed" ? "−" : "~"}</span>
        {icon}
        <span className="mono">{name}</span>
        <div className="odiff-flags">
          <SecurityTag diff={security} eyesRelaxed={eyesRelaxed} />
          {breaking ? <Badge tone="decide">{t("Breaking")}</Badge> : null}
        </div>
      </div>
      <div className={`odiff-cell${kind === "removed" ? " odiff-del" : ""}`}>
        <div>{before}</div>
        {security.before ? <div className="meta">{formatNeed(security.before)}</div> : null}
      </div>
      <div className={`odiff-cell${kind === "added" ? " odiff-add" : ""}`}>
        <div>{after}</div>
        {security.after ? <div className={`meta${security.direction === "relaxed" ? " odiff-alert-text" : ""}`}>{formatNeed(security.after)}</div> : null}
      </div>
    </div>
  );
}

function describeProp(spec?: PropertyDiff["before"]): string {
  if (!spec) return "—";
  const parts = [spec.ty];
  if (spec.required) parts.push(t("required"));
  if (spec.personal) parts.push(t("personal"));
  if (spec.unit) parts.push(spec.unit);
  if (spec.values.length) parts.push(`(${formatNumber(spec.values.length)})`);
  return parts.join(" · ");
}

function describeLink(spec?: LinkDiff["before"]): string {
  if (!spec) return "—";
  return `${spec.to} (${spec.cardinality}${spec.required ? `, ${t("required")}` : ""})`;
}

function describeFn(spec?: FunctionDiff["before"]): string {
  if (!spec) return "—";
  return `${spec.returns} (${spec.over})`;
}

function describeRule(spec?: RuleDiff["before"]): string {
  if (!spec) return "—";
  return [spec.kind, spec.severity].filter(Boolean).join(" · ");
}

function describeAction(spec?: ActionDiff["before"]): string {
  if (!spec) return "—";
  return `${spec.target} · ${t("{n} eyes", { n: formatNumber(spec.eyes) })}`;
}

function TypeDiffCard({ me, ty, filter, onOpenType }: { me: Me; ty: TypeDiff; filter: Filter; onOpenType?: (name: string) => void }) {
  const props = ty.properties.filter((p) => (filter === "security" ? p.security.direction !== "same" : filter === "breaking" ? p.breaking : true));
  const links = ty.links.filter((l) => (filter === "security" ? l.security.direction !== "same" : filter === "breaking" ? l.breaking : true));
  const fns = ty.functions.filter((f) => (filter === "security" ? f.security.direction !== "same" : filter !== "breaking"));
  const rules = ty.rules.filter((r) => (filter === "security" ? r.security.direction !== "same" : filter !== "breaking"));
  const actions = ty.actions.filter((a) => (filter === "security" ? a.run_security.direction !== "same" || a.eyes_relaxed || a.eyes_tightened : filter !== "breaking"));
  const showReadSec = ty.read_security.direction !== "same" || ty.change !== "changed";

  return (
    <article className={`odiff-card${ty.has_security_relaxation ? " odiff-card-alert" : ""}`} data-diff-type={ty.name}>
      <header className="odiff-card-head">
        <div className="odiff-card-title">
          <TypeIcon me={me} type={ty.name} />
          {onOpenType ? (
            <LinkButton onClick={() => onOpenType(ty.name)}>{typePlural(ty.name)}</LinkButton>
          ) : (
            <strong>{typePlural(ty.name)}</strong>
          )}
          <Badge tone={changeTone(ty.change)}>{changeLabel(ty.change)}</Badge>
          {ty.has_security_relaxation ? (
            <Badge tone="alert">
              <IconShieldAlert size={13} aria-hidden="true" />
              {t("Access widened")}
            </Badge>
          ) : null}
          {ty.has_breaking_change ? <Badge tone="decide">{t("Breaking")}</Badge> : null}
        </div>
        {showReadSec ? (
          <div className="odiff-read-sec meta">
            <span>{formatNeed(ty.read_security.before)}</span>
            <IconArrowRight size={13} aria-hidden="true" />
            <span className={ty.read_security.direction === "relaxed" ? "odiff-alert-text" : undefined}>{formatNeed(ty.read_security.after)}</span>
          </div>
        ) : null}
      </header>

      <div className="odiff-cols-head">
        <span>{t("Member")}</span>
        <span>{t("Before (live)")}</span>
        <span>{t("After (draft)")}</span>
      </div>

      {ty.meaning ? (
        <div className="odiff-row">
          <div className="odiff-name">
            <span className="odiff-mark changed">~</span>
            <span>{t("Meaning")}</span>
          </div>
          <div className="odiff-cell">{ty.meaning.before}</div>
          <div className="odiff-cell">{ty.meaning.after}</div>
        </div>
      ) : null}

      {props.map((p) => (
        <SideRow
          key={`prop:${p.name}`}
          kind={p.change}
          name={p.name}
          before={describeProp(p.before)}
          after={describeProp(p.after)}
          security={p.security}
          breaking={p.breaking}
        />
      ))}

      {links.map((l) => (
        <SideRow
          key={`link:${l.name}`}
          kind={l.change}
          name={`${l.name} →`}
          before={describeLink(l.before)}
          after={describeLink(l.after)}
          security={l.security}
          breaking={l.breaking}
        />
      ))}

      {fns.map((f) => (
        <SideRow
          key={`fn:${f.name}`}
          kind={f.change}
          name={`${f.name}()`}
          before={describeFn(f.before)}
          after={describeFn(f.after)}
          security={f.security}
        />
      ))}

      {rules.map((r) => (
        <SideRow
          key={`rule:${r.name}`}
          kind={r.change}
          name={label(r.name)}
          before={describeRule(r.before)}
          after={describeRule(r.after)}
          security={r.security}
          icon={<IconFlag size={13} aria-hidden="true" />}
        />
      ))}

      {actions.map((a) => (
        <SideRow
          key={`act:${a.name}`}
          kind={a.change}
          name={label(a.name)}
          before={describeAction(a.before)}
          after={describeAction(a.after)}
          security={a.run_security}
          eyesRelaxed={a.eyes_relaxed}
          icon={<IconBolt size={13} aria-hidden="true" />}
        />
      ))}
    </article>
  );
}

export function OntologyDiff({ me, diff, onOpenType }: { me: Me; diff: DiffData; onOpenType?: (name: string) => void }) {
  const [filter, setFilter] = useState<Filter>("all");
  const { summary } = diff;

  const visibleTypes = diff.types.filter((ty) => {
    if (filter === "security") return ty.has_security_relaxation || ty.read_security.direction !== "same" || ty.properties.some((p) => p.security.direction !== "same") || ty.actions.some((a) => a.run_security.direction !== "same" || a.eyes_relaxed || a.eyes_tightened);
    if (filter === "breaking") return ty.has_breaking_change;
    return true;
  });

  const visibleDocs = diff.documents.filter((d) => (filter === "security" ? d.security.direction !== "same" : filter === "breaking" ? d.change === "removed" : true));

  return (
    <div className="odiff" data-ontology-diff="">
      {summary.security_relaxations > 0 ? (
        <p className="odiff-banner">
          <IconAlertTriangle size={16} aria-hidden="true" />
          <span>
            {t("{n} security relaxations in this draft. Review widened access or reduced approvals before publishing.", { n: formatNumber(summary.security_relaxations) })}
          </span>
        </p>
      ) : null}

      <div className="odiff-bar">
        <div className="odiff-counts">
          {summary.types_added > 0 ? <Badge tone="ok">+{formatNumber(summary.types_added)} {t("types")}</Badge> : null}
          {summary.types_changed > 0 ? <Badge tone="decide">~{formatNumber(summary.types_changed)} {t("types")}</Badge> : null}
          {summary.types_removed > 0 ? <Badge tone="alert">−{formatNumber(summary.types_removed)} {t("types")}</Badge> : null}
          {summary.breaking_changes > 0 ? <Badge tone="decide">{t("{n} breaking", { n: formatNumber(summary.breaking_changes) })}</Badge> : null}
          {summary.security_tightenings > 0 ? <Badge tone="ok">{t("{n} tightened", { n: formatNumber(summary.security_tightenings) })}</Badge> : null}
        </div>
        <div className="odiff-filters">
          <Button size="s" variant={filter === "all" ? "primary" : "ghost"} onClick={() => setFilter("all")}>{t("All changes")}</Button>
          <Button size="s" variant={filter === "security" ? "primary" : "ghost"} onClick={() => setFilter("security")}>{t("Security")}</Button>
          <Button size="s" variant={filter === "breaking" ? "primary" : "ghost"} onClick={() => setFilter("breaking")}>{t("Breaking")}</Button>
        </div>
      </div>

      {diff.compartments.length > 0 && filter !== "breaking" ? (
        <article className="odiff-card">
          <header className="odiff-card-head">
            <strong>{t("Compartments")}</strong>
          </header>
          <div className="odiff-chips">
            {diff.compartments.map((comp) => (
              <Badge key={comp.name} tone={changeTone(comp.change)}>
                {comp.change === "added" ? "+" : "−"} {comp.name}
              </Badge>
            ))}
          </div>
        </article>
      ) : null}

      {visibleDocs.length > 0 ? (
        <article className="odiff-card">
          <header className="odiff-card-head">
            <strong>{t("Document kinds")}</strong>
          </header>
          <div className="odiff-cols-head">
            <span>{t("Kind")}</span>
            <span>{t("Before (live)")}</span>
            <span>{t("After (draft)")}</span>
          </div>
          {visibleDocs.map((doc) => (
            <SideRow
              key={doc.name}
              kind={doc.change}
              name={label(doc.name)}
              before={formatNeed(doc.security.before)}
              after={formatNeed(doc.security.after)}
              security={doc.security}
            />
          ))}
        </article>
      ) : null}

      {visibleTypes.length > 0 ? (
        visibleTypes.map((ty) => <TypeDiffCard key={ty.name} me={me} ty={ty} filter={filter} onOpenType={onOpenType} />)
      ) : (
        <None>{t("No matching changes in this view.")}</None>
      )}
    </div>
  );
}
