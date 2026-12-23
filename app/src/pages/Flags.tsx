// The open flags of one type, most severe first, including those raised by hand. One rule's flags are a list of the
// records it's open on, with the same columns, conditions and links as any other list.

import { useEffect, useState } from "react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { Link, navigate, replace } from "../router";
import { formatDate, formatNumber, label, recordPath, typePlural } from "../format";
import { t } from "../i18n";
import { listHref } from "../listquery";
import { Value } from "../components/Value";
import { Button, PageHead } from "../ui";

type Flag = { id: number; kind: string; severity: string; opened_at: string; rule?: string; meaning?: string; message?: unknown; object: string; title: unknown };

const PAGE = 50;

export function FlagList({ me, typeName, rule, onSignedOut }: { me: Me; typeName: string; rule?: string; onSignedOut: () => void }) {
  const [shown, setShown] = useState(PAGE);
  const isRule = !!rule && !!me.catalog.types.find((x) => x.name === typeName)?.rules?.some((r) => r.name === rule);
  useEffect(() => {
    // A rule's signals are a set, carried from Decisions into Explore as a list of the records they're on.
    if (isRule) replace(listHref(typeName, { flagged: rule, from: { space: "decisions" } }));
  }, [isRule, typeName, rule]);
  const listed = useLoad<{ total: number; flags: Flag[]; more?: boolean }>(
    () => (isRule ? Promise.resolve({ total: 0, flags: [] }) : tool("flags", { type: typeName, ...(rule ? { rule } : {}), limit: shown })),
    [typeName, rule, shown, isRule],
    onSignedOut,
  );
  const known = me.catalog.types.some((x) => x.name === typeName);
  return (
    <div className="page">
      <PageHead
        eyebrow={
          known ? (
            <nav aria-label={t("Breadcrumb")}>
              <Link href={`/explore/${typeName}`}>{typePlural(typeName)}</Link>
              <span aria-hidden="true"> / </span>{t("Signals")}
            </nav>
          ) : (
            t("Signals")
          )
        }
        title={rule ? label(rule) : t("Open signals")}
      />
      {listed.problem ? <p className="problem">{listed.problem}</p> : null}
      <div className="quiet small mb-2">{listed.data?.total === 0 ? t("No open signals.") : listed.data ? t("{n} open", { n: formatNumber(listed.data.total) }) : t("Loading…")}</div>
      {listed.data?.flags.length ? <div className="table-wrap">
        <table className="table data">
          <thead>
            <tr>
              <th className="flag-dot-cell" />
              <th>{t("Record")}</th>
              {rule ? null : <th>{t("Signal")}</th>}
              <th>{t("Opened")}</th>
            </tr>
          </thead>
          <tbody>
            {listed.data.flags.map((f) => (
              <tr key={f.id} className="clickable" onClick={() => navigate(recordPath(f.object))}>
                <td className="flag-dot-cell"><span className={`severity ${f.severity}`} aria-label={f.severity} /></td>
                <td><Value value={f.title} /></td>
                {rule ? null : <td>{f.rule ? label(f.rule) : <Value value={f.message} />}</td>}
                <td className="quiet">{formatDate(f.opened_at.replace(" ", "T").replace(/\+00$/, "Z"))}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div> : null}
      {listed.data?.more ? (
        <Button className="mt-3" onClick={() => setShown((n) => Math.min(n + PAGE, 200))} disabled={shown >= 200}>
          {shown >= 200 ? t("Showing the first 200") : t("Show more")}
        </Button>
      ) : null}
    </div>
  );
}
