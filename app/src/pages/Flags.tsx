// The open flags of one type, most severe first, including those raised by hand. One rule's flags are a list of the
// records it's open on, with the same columns, conditions and links as any other list.

import { useEffect, useState } from "react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { navigate, replace } from "../router";
import { formatNumber, formatStamp, label, recordPath, typePlural } from "../format";
import { t } from "../i18n";
import { listHref } from "../listquery";
import { Value } from "../components/Value";
import { Button, EmptyState, PageHead } from "../ui";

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
        title={rule ? label(rule) : known ? t("Signals: {type}", { type: typePlural(typeName) }) : t("Open signals")}
        count={listed.data?.total ? formatNumber(listed.data.total) : undefined}
      />
      {listed.problem ? <p className="problem">{listed.problem}</p> : null}
      {listed.data?.total === 0 ? <EmptyState>{t("No open signals.")}</EmptyState> : null}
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
                <td className="quiet">{formatStamp(f.opened_at)}</td>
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
