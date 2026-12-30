// Model evaluations, in Build's Agents: lets a manager check any configured model endpoint against the live
// ontology's test questions, inspect case-by-case grounding and tool usage, and verify pass rates before agent use.

import { useState } from "react";
import { IconFlask } from "@tabler/icons-react";
import { evals as evalsApi, type EvalResult, type EvalSummary } from "../api";
import { ago, shortModel, typeLabel } from "../format";
import { describe } from "../load";
import { Button, Dialog, Problem, useToast } from "../ui";
import { t } from "../i18n";
import { RowsTable, type Col } from "./RowsTable";

type EvalEndpoint = { name: string; model: string };
type EvalCase = EvalResult["cases"][number];

export function EvalsPanel({ endpoints, data, reload }: { endpoints: EvalEndpoint[]; data?: { evals: EvalSummary[] }; reload: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState<string>();
  const [problem, setProblem] = useState<string>();
  const [detail, setDetail] = useState<EvalResult>();

  const latestByEndpoint = new Map<string, EvalSummary>();
  for (const item of data?.evals ?? []) {
    if (!latestByEndpoint.has(item.endpoint)) latestByEndpoint.set(item.endpoint, item);
  }

  const checkEndpoint = async (ep: EvalEndpoint) => {
    setBusy(ep.name);
    setProblem(undefined);
    try {
      const result = await evalsApi.check({ endpoint: ep.name, limit: 10 });
      setDetail(result);
      toast({
        text: `${ep.model}: ${Math.round(result.pass_rate * 100)}% (${result.passed}/${result.total})`,
      });
      reload();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(undefined);
    }
  };

  const last = (ep: EvalEndpoint) => latestByEndpoint.get(ep.name);
  const share = (r: { pass_rate: number; passed: number; total: number }) => `${Math.round(r.pass_rate * 100)}% (${r.passed}/${r.total})`;
  const cols: Col<EvalEndpoint>[] = [
    { key: "model", label: t("Model"), by: (ep) => ep.model, cell: (ep) => <><IconFlask size={14} aria-hidden="true" />{shortModel(ep.model)}</> },
    { key: "name", label: t("Endpoint"), cell: (ep) => ep.name },
    {
      key: "result",
      label: t("Result"),
      by: (ep) => last(ep)?.pass_rate,
      cell: (ep) => {
        const latest = last(ep);
        return latest ? <span className={latest.ok ? "kind ok" : "kind decide"}>{latest.ok ? t("Passed") : t("Failed")} · {share(latest)}</span> : <span className="same">{t("Not checked")}</span>;
      },
    },
    { key: "at", label: t("Checked"), by: (ep) => last(ep)?.finished_at, cell: (ep) => { const at = last(ep)?.finished_at; return at ? ago(at) : null; } },
    {
      key: "check",
      label: t("Check"),
      cell: (ep) => (
        <Button variant="ghost" size="s" disabled={Boolean(busy)} aria-label={t("Check {model}", { model: ep.model })} onClick={() => void checkEndpoint(ep)}>
          {busy === ep.name ? t("Checking…") : t("Check model")}
        </Button>
      ),
    },
  ];
  const caseCols: Col<EvalCase>[] = [
    { key: "type", label: t("Type"), by: (c) => c.type, cell: (c) => typeLabel(c.type) },
    { key: "question", label: t("Question"), said: true, cell: (c) => <span title={c.problem ?? c.question}>{c.question}{c.problem ? <span className="same"> · {c.problem}</span> : null}</span> },
    { key: "grounded", label: t("Grounded"), cell: (c) => (c.grounded ? t("Yes") : t("No")) },
    { key: "tools", label: t("Expected tools"), cell: (c) => (c.used_expected ? t("Yes") : t("No")) },
    { key: "result", label: t("Result"), cell: (c) => <span className={c.passed ? "kind ok" : "kind decide"}>{c.passed ? t("Pass") : t("Fail")}</span> },
  ];
  return (
    <>
      <Problem className="mb-3">{problem}</Problem>
      <RowsTable label={t("Evaluations")} fill rows={endpoints} cols={cols} rowKey={(ep) => ep.name} rowName={(ep) => ep.model} attr="data-eval-endpoint" empty={t("No models to evaluate yet.")} />
      {detail ? (
        <Dialog open onOpenChange={(open) => { if (!open) setDetail(undefined); }} wide title={t("Evaluation · {model}", { model: detail.model })}>
          <p className="meta mb-3">
            {detail.ok ? t("Passed") : t("Below threshold")} ·{" "}
            {t("{pct}% ({passed}/{total}, minimum {min}%)", { pct: Math.round(detail.pass_rate * 100), passed: detail.passed, total: detail.total, min: Math.round(detail.min_pass_rate * 100) })}
          </p>
          <RowsTable label={t("Questions")} rows={detail.cases} cols={caseCols} rowKey={(c) => `${c.type} ${c.question}`} rowName={(c) => c.question} empty={t("No questions.")} />
        </Dialog>
      ) : null}
    </>
  );
}
