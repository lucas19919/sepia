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
import { Loading } from "../components/Loading";
import { RowsTable, type Col } from "../components/RowsTable";
import { Button, PageHead, Problem } from "../ui";
import { plainText } from "../values";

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
  const cols: Col<Flag>[] = [
    { key: "record", label: t("Record"), cell: (f) => <><span className={`severity ${f.severity}`}><span className="sr-only">{label(f.severity)}</span></span><Value value={f.title} /></> },
    ...(rule ? [] : [{ key: "signal", label: t("Signal"), cell: (f: Flag) => (f.rule ? label(f.rule) : <Value value={f.message} />) }]),
    { key: "opened", label: t("Opened"), by: (f) => f.opened_at, cell: (f) => formatStamp(f.opened_at) },
  ];
  return (
    <div className="page list-page">
      <PageHead
        title={rule ? label(rule) : known ? t("Signals: {type}", { type: typePlural(typeName) }) : t("Open signals")}
        count={listed.data?.total ? formatNumber(listed.data.total) : undefined}
      />
      <Problem>{listed.problem}</Problem>
      {listed.data ? (
        <RowsTable label={t("Open signals")} fill rows={listed.data.flags} cols={cols} rowKey={(f) => String(f.id)} rowName={(f) => plainText(f.title) || f.object} attr="data-signal" onOpen={(f) => navigate(recordPath(f.object))} empty={t("No open signals.")} />
      ) : listed.problem ? null : <Loading as="table" />}
      {listed.data?.more ? (
        <Button className="mt-3" onClick={() => setShown((n) => Math.min(n + PAGE, 200))} disabled={shown >= 200}>
          {shown >= 200 ? t("Showing the first 200") : t("Show more")}
        </Button>
      ) : null}
    </div>
  );
}
