// What Settings' search finds: each setting by its name, and by other words people know it by, with the page and the line
// it's on. What's set up in Build is found here too, since people look for it here first.

import { k, t } from "./i18n";
import type { SettingsTab } from "./components/SettingsFrame";

export type Place = SettingsTab | "build";
/** `also` is other words for it. `at` is its line on the page, and `href` where it is when that isn't in Settings. */
type Entry = { place: Place; name: string; also?: string; at?: string; href?: string };

const ENTRIES: Entry[] = [
  { place: "me", name: k("Your name"), at: "name" },
  { place: "me", name: k("Language"), at: "language" },
  { place: "me", name: k("Appearance"), also: k("dark mode light theme colours"), at: "appearance" },
  { place: "me", name: k("Table density"), also: k("row height compact spacious"), at: "density" },
  { place: "me", name: k("Your AI"), also: k("token MCP Claude Cursor ChatGPT"), at: "ai" },
  { place: "notices", name: k("Mentions"), at: "notice:mention" },
  { place: "notices", name: k("Your watches"), at: "notice:watch" },
  { place: "notices", name: k("Past due"), at: "notice:past_due" },
  { place: "notices", name: k("Linked accounts"), also: "Slack Teams Discord" },
  { place: "firm", name: k("Logo"), at: "logo" },
  { place: "firm", name: k("Legal name"), at: "legal_name" },
  { place: "firm", name: k("What you do"), at: "about" },
  { place: "firm", name: k("Address"), also: k("street postcode city country"), at: "street" },
  { place: "firm", name: k("Email"), at: "email" },
  { place: "firm", name: k("Phone"), at: "phone" },
  { place: "firm", name: k("Website"), at: "website" },
  { place: "firm", name: k("Managing directors"), at: "managing_directors" },
  { place: "firm", name: k("Commercial register"), at: "register" },
  { place: "firm", name: k("Tax number"), at: "tax_number" },
  { place: "firm", name: k("VAT ID"), at: "vat_id" },
  { place: "firm", name: k("Default tax rate (%)"), also: k("VAT"), at: "default_tax_rate" },
  { place: "firm", name: k("Days to pay"), at: "payment_days" },
  { place: "firm", name: k("Bank"), also: "IBAN BIC", at: "iban" },
  { place: "firm", name: k("Accountant's export"), also: "DATEV", at: "datev_consultant" },
  { place: "channels", name: "Slack", href: "/settings?tab=channels&setup=slack" },
  { place: "channels", name: "Microsoft Teams", href: "/settings?tab=channels&setup=teams" },
  { place: "channels", name: "Discord", href: "/settings?tab=channels&setup=discord" },
  { place: "channels", name: k("Email"), also: k("send mail SMTP"), href: "/settings?tab=channels&setup=email" },
  { place: "routing", name: k("Who handles what"), also: k("signals responsible owner routing") },
  { place: "spend", name: k("Cap"), also: k("limit budget month"), at: "cap" },
  { place: "spend", name: k("Model prices"), also: k("tokens cost") },
  { place: "access", name: k("Add person"), also: k("invite user account"), href: "/settings?tab=access&sheet=person" },
  { place: "access", name: k("People"), also: k("password reset clearance disable") },
  { place: "access", name: k("Roles"), also: k("clearance rights"), href: "/settings?tab=access&sheet=roles" },
  { place: "access", name: k("Teams"), href: "/settings?tab=access&sheet=teams" },
  { place: "signin", name: k("Sign-in"), also: "SSO Microsoft Entra Okta Google OpenID" },
  { place: "signin", name: k("Directory"), also: k("SCIM groups sync"), at: "scim" },
  { place: "audit", name: k("Export"), also: k("log history who did what"), at: "export" },
  { place: "audit", name: "SIEM", also: "Splunk", at: "siem" },
  { place: "build", name: k("AI models"), also: "Anthropic OpenAI Mistral Gemini Ollama API", href: "/build/agents?view=models" },
  { place: "build", name: k("Connected systems"), also: k("source database connect mailbox"), href: "/build/data" },
  { place: "build", name: k("External tools"), also: "Power BI Excel Tableau SQL MCP", href: "/build/data?view=tools" },
  { place: "build", name: k("Backups"), also: k("restore"), href: "/build/apps?view=systems" },
  { place: "build", name: "Apps", also: "CRM", href: "/build/apps" },
];

/** What matches every word typed, those named so first. Someone who doesn't manage Sepia finds only their own. */
export function findSettings(typed: string, manager: boolean): { place: Place; name: string; href: string }[] {
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
  const mine = (e: Entry) => manager || e.place === "me" || e.place === "notices";
  const has = (text: string) => words.every((w) => text.toLowerCase().includes(w));
  const entries = ENTRIES.filter(mine).map((e) => ({ ...e, name: t(e.name), also: e.also ? t(e.also) : "" }));
  const named = entries.filter((e) => has(e.name));
  return [...named, ...entries.filter((e) => !named.includes(e) && has(`${e.name} ${e.also}`))]
    .map((e) => ({ place: e.place, name: e.name, href: e.href ?? `/settings?tab=${e.place}${e.at ? `&at=${encodeURIComponent(e.at)}` : ""}` }));
}
