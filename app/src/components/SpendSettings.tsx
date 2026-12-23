// What models cost and what the firm may spend on them: a price per model, a cap a month, and each active agent's spend
// against its own cap. An agent past its own cap, or the firm past its cap, doesn't start again until the month turns.

import { useEffect, useState, type FormEvent } from "react";
import { agents } from "../api";
import { useLoad } from "../load";
import { Link } from "../router";
import { Button, Section, TextInput } from "../ui";
import { formatAmount } from "../format";
import { t } from "../i18n";

type Money = { amount: number; currency: string };
export type SpendRead = {
  currency: string;
  prices: { endpoint: string; input_per_million: number; output_per_million: number }[];
  this_month: Money;
  most_per_month?: Money | null;
  unpriced_calls?: number;
};

/** An agent as the agents list gives it, with what it spent this month against its own cap. */
type AgentSpend = { id: string; enabled: boolean; spend?: { this_month: Money; most_per_month?: Money | null; reached?: boolean } };

function amount(m: Money): string {
  return formatAmount(m.amount, m.currency);
}

function PriceRow({ endpoint, price, currency, onChange }: { endpoint: string; price?: SpendRead["prices"][number]; currency: string; onChange: (body: Record<string, unknown>, said?: string) => Promise<boolean> }) {
  const [input, setInput] = useState(price ? String(price.input_per_million) : "");
  const [output, setOutput] = useState(price ? String(price.output_per_million) : "");
  const changed = input !== (price ? String(price.input_per_million) : "") || output !== (price ? String(price.output_per_million) : "");
  const save = (event: FormEvent) => {
    event.preventDefault();
    void onChange(
      { do: "set_price", id: endpoint, input_per_million: input === "" ? null : Number(input), output_per_million: output === "" ? null : Number(output) },
      input === "" && output === "" ? t("Cleared pricing for {endpoint}.", { endpoint }) : t("Saved pricing for {endpoint}.", { endpoint }),
    );
  };
  return (
    <form className="row" onSubmit={save} data-price-endpoint={endpoint}>
      <div className="grow">
        <div className="row-title">{endpoint}</div>
        <div className="row-sub">{t("{currency} / 1M tokens (in · out)", { currency })}</div>
      </div>
      <div className="settings-row-actions">
        <TextInput
          className="settings-price-input"
          aria-label={t("{endpoint}: {currency} per million tokens in", { endpoint, currency })}
          inputMode="decimal"
          value={input}
          onChange={(e) => setInput(e.target.value.replace(/[^\d.]/g, ""))}
          placeholder={t("In")}
        />
        <TextInput
          className="settings-price-input"
          aria-label={t("{endpoint}: {currency} per million tokens out", { endpoint, currency })}
          inputMode="decimal"
          value={output}
          onChange={(e) => setOutput(e.target.value.replace(/[^\d.]/g, ""))}
          placeholder={t("Out")}
        />
        <Button size="s" type="submit" disabled={!changed}>{t("Save")}</Button>
      </div>
    </form>
  );
}

function AgentSpendList({ active }: { active: AgentSpend[] }) {
  if (!active.length) return null;
  return (
    <div className="card rows mb-3" aria-label={t("Agent spend")}>
      {active.map((a) => (
        <Link key={a.id} href={`/build/agents/${encodeURIComponent(a.id)}`} className="row" data-agent={a.id}>
          <div className="grow">
            <div className="row-title">{a.id}</div>
            <div className="row-sub">{a.spend?.most_per_month ? t("Cap {amount}", { amount: amount(a.spend.most_per_month) }) : t("No cap")}</div>
          </div>
          <span className={a.spend?.reached ? "problem t-s" : "meta"}>{a.spend ? amount(a.spend.this_month) : "—"}</span>
        </Link>
      ))}
    </div>
  );
}

/** Each active agent's spend this month and its own cap, each opening the agent in Build, where its cap is set. */
function AgentSpending() {
  const listed = useLoad<{ agents: AgentSpend[] }>(() => agents.list(), []);
  return <AgentSpendList active={(listed.data?.agents ?? []).filter((a) => a.enabled)} />;
}

export function SpendSettings({ spend, endpoints, activeAgents, bare, onChange }: { spend?: SpendRead; endpoints: string[]; activeAgents?: AgentSpend[]; bare?: boolean; onChange: (body: Record<string, unknown>, said?: string) => Promise<boolean> }) {
  const savedCap = spend?.most_per_month ? String(spend.most_per_month.amount) : "";
  const [cap, setCap] = useState(savedCap);
  useEffect(() => {
    setCap(savedCap);
  }, [savedCap]);
  if (!spend) return null;
  const currency = spend.currency;
  const changed = cap !== savedCap;
  const body = (
    <>
      <div className="card rows mb-3">
        <form
          className="row"
          onSubmit={(e) => {
            e.preventDefault();
            void onChange({ do: "set_spend_cap", most_per_month: cap === "" ? null : Number(cap) }, cap === "" ? t("Spend cap removed.") : t("Spend cap saved."));
          }}
        >
          <div className="grow">
            <div className="row-title">
              {t("This month")} · <b>{amount(spend.this_month)}</b>
              {spend.most_per_month ? <span className="quiet t-s"> {t("of {amount}", { amount: amount(spend.most_per_month) })}</span> : <span className="quiet t-s"> · {t("No cap")}</span>}
            </div>
            <div className="row-sub">
              {t("Monthly spend cap ({currency})", { currency })}{spend.unpriced_calls ? ` · ${t("{n} unpriced calls", { n: spend.unpriced_calls })}` : ""}
            </div>
          </div>
          <div className="settings-row-actions">
            <TextInput
              className="settings-cap-input"
              aria-label={t("Monthly spend cap ({currency})", { currency })}
              inputMode="decimal"
              placeholder={t("No cap")}
              value={cap}
              onChange={(e) => setCap(e.target.value.replace(/[^\d.]/g, ""))}
            />
            <Button size="s" type="submit" disabled={!changed}>{t("Save cap")}</Button>
          </div>
        </form>
        {endpoints.map((e) => (
          <PriceRow key={e} endpoint={e} price={spend.prices.find((p) => p.endpoint === e)} currency={currency} onChange={onChange} />
        ))}
      </div>
      {activeAgents ? <AgentSpendList active={activeAgents.filter((a) => a.enabled)} /> : <AgentSpending />}
    </>
  );
  if (bare) return body;
  return <Section title={t("Model spend")}>{body}</Section>;
}
