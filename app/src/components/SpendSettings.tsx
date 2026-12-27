// What models cost and what the firm may spend on them: a cap a month, a price per model, and each active agent's spend
// against its own cap, a row each. An agent past its own cap, or the firm past its cap, doesn't start again until the month turns.

import { useState, type FormEvent } from "react";
import { IconCoins } from "@tabler/icons-react";
import { navigate } from "../router";
import { Button, Field, Section, TextInput } from "../ui";
import { formatAmount } from "../format";
import { t } from "../i18n";
import type { Attempt } from "./AccessSettings";
import { OpenRow, SettingRows, type SettingItem } from "./SideSheet";
import { shortModel } from "./SetupSpecs";

type Money = { amount: number; currency: string };
export type SpendRead = {
  currency: string;
  prices: { endpoint: string; input_per_million: number; output_per_million: number }[];
  this_month: Money;
  most_per_month?: Money | null;
  unpriced_calls?: number;
};
/** An agent as the agents list gives it, with what it spent this month against its own cap. */
export type AgentSpend = { id: string; enabled: boolean; spend?: { this_month: Money; most_per_month?: Money | null; reached?: boolean } };

const href = (setting?: string) => `/settings?tab=spend${setting ? `&sheet=${encodeURIComponent(setting)}` : ""}`;
const said = (m: Money) => formatAmount(m.amount, m.currency);
/** What was spent, and what may be. */
const against = (spent: Money, most?: Money | null) => (most ? `${said(spent)} ${t("of {amount}", { amount: said(most) })}` : `${said(spent)} · ${t("No cap")}`);
const digits = (raw: string) => raw.replace(/[^\d.]/g, "");

function CapSheet({ spend, attempt }: { spend: SpendRead; attempt: Attempt }) {
  const saved = spend.most_per_month ? String(spend.most_per_month.amount) : "";
  const [cap, setCap] = useState(saved);
  const [problem, setProblem] = useState<string>();
  const save = async (event: FormEvent) => {
    event.preventDefault();
    const why = await attempt({ do: "set_spend_cap", most_per_month: cap === "" ? null : Number(cap) }, cap === "" ? t("Spend cap removed.") : t("Spend cap saved."));
    setProblem(why);
    if (!why) navigate(href());
  };
  return (
    <form className="sheet-form" onSubmit={save}>
      <Field label={t("Most a month ({currency})", { currency: spend.currency })}>
        <TextInput inputMode="decimal" placeholder={t("No cap")} value={cap} onChange={(e) => setCap(digits(e.target.value))} />
      </Field>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="connect-foot"><Button type="submit" className="wide" variant="primary" disabled={cap === saved}>{t("Save")}</Button></div>
    </form>
  );
}

function PriceSheet({ endpoint, price, currency, attempt }: { endpoint: string; price?: SpendRead["prices"][number]; currency: string; attempt: Attempt }) {
  const [input, setInput] = useState(price ? String(price.input_per_million) : "");
  const [output, setOutput] = useState(price ? String(price.output_per_million) : "");
  const [problem, setProblem] = useState<string>();
  const changed = input !== (price ? String(price.input_per_million) : "") || output !== (price ? String(price.output_per_million) : "");
  const save = async (event: FormEvent) => {
    event.preventDefault();
    const why = await attempt(
      { do: "set_price", id: endpoint, input_per_million: input === "" ? null : Number(input), output_per_million: output === "" ? null : Number(output) },
      input === "" && output === "" ? t("Cleared pricing for {endpoint}.", { endpoint }) : t("Saved pricing for {endpoint}.", { endpoint }),
    );
    setProblem(why);
    if (!why) navigate(href());
  };
  return (
    <form className="sheet-form" onSubmit={save} data-price-endpoint={endpoint}>
      <Field label={t("In, per million tokens ({currency})", { currency })}>
        <TextInput inputMode="decimal" value={input} onChange={(e) => setInput(digits(e.target.value))} placeholder="0" />
      </Field>
      <Field label={t("Out, per million tokens ({currency})", { currency })}>
        <TextInput inputMode="decimal" value={output} onChange={(e) => setOutput(digits(e.target.value))} placeholder="0" />
      </Field>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="connect-foot"><Button type="submit" className="wide" variant="primary" disabled={!changed}>{t("Save")}</Button></div>
    </form>
  );
}

export function SpendSettings({ spend, endpoints, agents, attempt }: { spend: SpendRead; endpoints: { name: string; model: string }[]; agents: AgentSpend[]; attempt: Attempt }) {
  const month: SettingItem = {
    id: "cap",
    name: t("This month"),
    state: against(spend.this_month, spend.most_per_month),
    end: spend.unpriced_calls ? <span className="meta">{t("{n} unpriced calls", { n: spend.unpriced_calls })}</span> : undefined,
    mark: <span className="glyph brand"><IconCoins size={16} aria-hidden="true" /></span>,
    body: <CapSheet spend={spend} attempt={attempt} />,
  };
  const models = endpoints.map((e): SettingItem => {
    const price = spend.prices.find((p) => p.endpoint === e.name);
    const name = shortModel(e.model);
    return {
      id: `price:${e.name}`,
      name,
      state: price ? t("{input} in, {output} out per million tokens", { input: formatAmount(price.input_per_million, spend.currency), output: formatAmount(price.output_per_million, spend.currency) }) : t("No price"),
      mark: <span className="glyph letter" aria-hidden="true">{name.slice(0, 1).toUpperCase()}</span>,
      body: <PriceSheet endpoint={e.name} price={price} currency={spend.currency} attempt={attempt} />,
    };
  });
  const working = agents.filter((a) => a.enabled);
  return (
    <>
      <Section><SettingRows label={t("Spend")} items={[month]} href={href} /></Section>
      {models.length ? <Section title={t("Models")}><SettingRows label={t("Models")} items={models} href={href} /></Section> : null}
      {working.length ? (
        <Section title={t("Agents")}>
          <div className="card rows" aria-label={t("Agent spend")}>
            {working.map((a) => (
              <OpenRow
                key={a.id}
                data-agent={a.id}
                title={a.id}
                sub={a.spend ? against(a.spend.this_month, a.spend.most_per_month) : undefined}
                end={a.spend?.reached ? <span className="tag decide">{t("Spend cap reached")}</span> : undefined}
                onOpen={() => navigate(`/build/agents/${encodeURIComponent(a.id)}`)}
              />
            ))}
          </div>
        </Section>
      ) : null}
    </>
  );
}
