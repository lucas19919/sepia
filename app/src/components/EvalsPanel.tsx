// Model evaluations under Settings -> AI & Spend: lets a manager check any configured model endpoint against the live
// ontology's test questions, inspect case-by-case grounding and tool usage, and verify pass rates before agent use.

import { useState } from "react";
import { IconCheck, IconFlask, IconX } from "@tabler/icons-react";
import { evals as evalsApi, type EvalResult, type EvalSummary } from "../api";
import { ago } from "../format";
import { describe, useLoad } from "../load";
import { Button, Dialog, Section, useToast } from "../ui";
import { t } from "../i18n";

export type EvalEndpoint = { name: string; model: string; sees: string };

export function EvalsPanel({
  endpoints,
  data,
  reload,
  bare,
  onSignedOut,
}: {
  endpoints: EvalEndpoint[];
  data?: { evals: EvalSummary[]; total: number };
  reload?: () => void;
  bare?: boolean;
  onSignedOut?: () => void;
}) {
  const toast = useToast();
  const own = useLoad<{ evals: EvalSummary[]; total: number }>(
    () => (data ? Promise.resolve(data) : evalsApi.list()),
    [Boolean(data)],
    onSignedOut,
  );
  const listed = data ?? own.data;
  const refresh = reload ?? own.reload;
  const [busy, setBusy] = useState<string>();
  const [problem, setProblem] = useState<string>();
  const [detail, setDetail] = useState<EvalResult>();

  const latestByEndpoint = new Map<string, EvalSummary>();
  for (const item of listed?.evals ?? []) {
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
      refresh();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(undefined);
    }
  };

  const body = (
    <>
      {problem ? (
        <p className="problem mb-3" role="alert">
          {problem}
        </p>
      ) : null}
      {!endpoints.length ? (
        <div className="card rows"><div className="row soft small">{t("No models to evaluate yet.")}</div></div>
      ) : (
        <div className="card rows setup-rows">
          {endpoints.map((ep) => {
            const latest = latestByEndpoint.get(ep.name);
            const pct = latest ? Math.round(latest.pass_rate * 100) : null;
            const checking = busy === ep.name;
            return (
              <div key={ep.name} className="row setup-row" data-eval-endpoint={ep.name}>
                <IconFlask size={16} aria-hidden="true" />
                <span className="grow row-title">
                  {ep.model} <span className="quiet t-s">· {ep.name}</span>
                </span>
                {latest ? (
                  <span className={latest.ok ? "badge" : "badge decision-badge"}>
                    {latest.ok ? t("Passed") : t("Failed")} · {pct}% ({latest.passed}/{latest.total})
                  </span>
                ) : (
                  <span className="meta">{t("Not checked")}</span>
                )}
                {latest ? <span className="meta">{ago(latest.finished_at)}</span> : null}
                <Button
                  variant="ghost"
                  size="s"
                  disabled={Boolean(busy)}
                  aria-label={t("Check {model}", { model: ep.model })}
                  onClick={() => void checkEndpoint(ep)}
                >
                  {checking ? t("Checking…") : t("Check model")}
                </Button>
              </div>
            );
          })}
        </div>
      )}

      {detail ? (
        <Dialog
          open={Boolean(detail)}
          onOpenChange={(open) => {
            if (!open) setDetail(undefined);
          }}
          wide
          title={t("Evaluation · {model}", { model: detail.model })}
        >
          <p className="quiet t-s mb-3">
            {detail.ok ? t("Passed") : t("Below threshold")} ·{" "}
            {t("{pct}% ({passed}/{total}, minimum {min}%)", { pct: Math.round(detail.pass_rate * 100), passed: detail.passed, total: detail.total, min: Math.round(detail.min_pass_rate * 100) })}
          </p>
          <div className="table-wrap">
            <table className="table data">
              <thead>
                <tr>
                  <th>{t("Type")}</th>
                  <th>{t("Question")}</th>
                  <th>{t("Grounded")}</th>
                  <th>{t("Expected tools")}</th>
                  <th>{t("Result")}</th>
                </tr>
              </thead>
              <tbody>
                {detail.cases.map((c, idx) => (
                  <tr key={`${c.type}-${idx}`}>
                    <td className="strong">{c.type}</td>
                    <td>
                      <div>{c.question}</div>
                      {c.problem ? <div className="quiet t-s">{c.problem}</div> : null}
                    </td>
                    <td>{c.grounded ? t("Yes") : t("No")}</td>
                    <td>{c.used_expected ? t("Yes") : t("No")}</td>
                    <td>
                      <span className={c.passed ? "badge" : "badge decision-badge"}>
                        {c.passed ? <IconCheck size={12} aria-hidden="true" /> : <IconX size={12} aria-hidden="true" />}{" "}
                        {c.passed ? t("Pass") : t("Fail")}
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Dialog>
      ) : null}
    </>
  );

  if (bare) return body;
  return (
    <Section title={t("Model evaluations")} className="setup-section">
      {body}
    </Section>
  );
}
