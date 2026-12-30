// What models cost and what the firm may spend on them: a cap a month, a price per model, and each active agent's spend
// against its own cap. An agent past its own cap, or the firm past its cap, doesn't start again until the month turns.

import { useRef } from "react";
import { Badge } from "../ui";
import { formatAmount, formatNumber, shortModel } from "../format";
import { t } from "../i18n";
import type { Attempt } from "./AccessSettings";
import { SettingTable, type Setting } from "./SettingTable";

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

const said = (m: Money) => formatAmount(m.amount, m.currency);
/** What was spent, and what may be. */
const against = (spent: Money, most?: Money | null) => (most ? `${said(spent)} ${t("of {amount}", { amount: said(most) })}` : `${said(spent)} · ${t("No cap")}`);
const digits = (raw: string) => raw.replace(/[^\d.]/g, "");

const amount = (value: string) => (value === "" ? null : Number(value));

/** What was spent this month against the cap, what each agent spent, and what each model costs. */
export function SpendPage({ spend, endpoints, agents, attempt }: { spend: SpendRead; endpoints: { name: string; model: string }[]; agents: AgentSpend[]; attempt: Attempt }) {
  // A price is both figures or neither, so one alone waits here for the other.
  const typed = useRef(new Map<string, { input: string; output: string }>());
  const [month, prices] = [t("This month"), t("Price per million tokens ({currency})", { currency: spend.currency })];
  const price = ({ name: endpoint, model }: { name: string; model: string }): Setting => {
    const set = spend.prices.find((p) => p.endpoint === endpoint);
    const was = { input: set ? String(set.input_per_million) : "", output: set ? String(set.output_per_million) : "" };
    const save = async (now: Partial<typeof was>) => {
      const next = { ...was, ...typed.current.get(endpoint), ...now };
      typed.current.set(endpoint, next);
      if (Boolean(next.input) !== Boolean(next.output)) return undefined;
      const why = await attempt(
        { do: "set_price", id: endpoint, input_per_million: amount(next.input), output_per_million: amount(next.output) },
        next.input ? t("Saved pricing for {endpoint}.", { endpoint }) : t("Cleared pricing for {endpoint}.", { endpoint }),
      );
      if (!why) typed.current.delete(endpoint);
      return why;
    };
    return {
      id: `price:${endpoint}`,
      part: prices,
      name: shortModel(model),
      typed: [
        { name: t("In"), inputMode: "decimal", value: was.input, clean: digits, save: (input) => save({ input }) },
        { name: t("Out"), inputMode: "decimal", value: was.output, clean: digits, save: (output) => save({ output }) },
      ],
    };
  };
  const settings: Setting[] = [
    { id: "spent", part: month, name: t("Spent"), said: said(spend.this_month) },
    ...(spend.unpriced_calls ? [{ id: "unpriced", part: month, name: t("Unpriced calls"), said: formatNumber(spend.unpriced_calls) }] : []),
    {
      id: "cap",
      part: month,
      name: t("Cap"),
      said: spend.most_per_month ? said(spend.most_per_month) : <span className="same">{t("No cap")}</span>,
      typed: [{
        inputMode: "decimal",
        placeholder: spend.currency,
        value: spend.most_per_month ? String(spend.most_per_month.amount) : "",
        clean: digits,
        save: (cap) => attempt({ do: "set_spend_cap", most_per_month: amount(cap) }, cap ? t("Spend cap saved.") : t("Spend cap removed.")),
      }],
    },
    ...agents.filter((a) => a.enabled).map((a) => ({
      id: `agent:${a.id}`,
      part: t("Agents"),
      name: a.id,
      said: a.spend ? <>{against(a.spend.this_month, a.spend.most_per_month)} {a.spend.reached ? <Badge tone="decide">{t("Spend cap reached")}</Badge> : null}</> : null,
      href: `/build/agents/${encodeURIComponent(a.id)}`,
    })),
    ...endpoints.map(price),
  ];
  return <SettingTable title={t("Spend")} settings={settings} />;
}
