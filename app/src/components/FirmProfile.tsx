// The firm's profile, in Settings' Firm: who the firm is on its own documents, such as an invoice or a quote. An
// app's templates read it as `firm`. Only someone who may manage sees or changes it, and each change is on the record.

import { useRef, useState, type ChangeEvent, type FormEvent, type ReactNode } from "react";
import { IconBuilding, IconBuildingBank, IconFileExport, IconPhoto, IconReceiptTax } from "@tabler/icons-react";
import { t } from "../i18n";
import { navigate } from "../router";
import { Button, Checkbox, Field, TextInput } from "../ui";
import type { Attempt } from "./AccessSettings";
import { SettingRows, type SettingItem } from "./SideSheet";

export type Firm = {
  legal_name?: string;
  street?: string;
  postcode?: string;
  city?: string;
  country?: string;
  email?: string;
  phone?: string;
  website?: string;
  tax_number?: string;
  vat_id?: string;
  iban?: string;
  bic?: string;
  bank_name?: string;
  register?: string;
  managing_directors?: string;
  datev_consultant?: string;
  datev_client?: string;
  small_business?: boolean;
  default_tax_rate?: number;
  payment_days?: number;
  logo_base64?: string;
};

/** The largest logo Sepia keeps, as the engine checks it. */
const LARGEST_LOGO = 512 * 1024;

type Text = Exclude<keyof Firm, "small_business" | "default_tax_rate" | "payment_days" | "logo_base64">;

/** The kind of picture a logo's base64 holds, for its preview. */
function logoType(base64: string): string {
  return base64.startsWith("/9j/") ? "image/jpeg" : "image/png";
}

const href = (setting?: string) => `/settings?tab=firm${setting ? `&sheet=${setting}` : ""}`;

type Part = "firm" | "tax" | "bank" | "accounting";

/** One part of the profile, in its sheet. Saving keeps the rest as it is. */
function PartForm({ part, firm, attempt }: { part: Part; firm: Firm; attempt: Attempt }) {
  const [draft, setDraft] = useState<Firm>(firm);
  const [rate, setRate] = useState(firm.default_tax_rate === undefined ? "" : String(firm.default_tax_rate));
  const [days, setDays] = useState(firm.payment_days === undefined ? "" : String(firm.payment_days));
  const [problem, setProblem] = useState<string>();
  const [saving, setSaving] = useState(false);
  const picker = useRef<HTMLInputElement>(null);

  const text = (name: Text, labelText: string, props: { placeholder?: string; autoComplete?: string; inputMode?: "numeric" | "email" | "tel" | "url" } = {}) => (
    <Field label={labelText}>
      <TextInput value={draft[name] ?? ""} onChange={(e) => setDraft({ ...draft, [name]: e.target.value })} autoComplete={props.autoComplete ?? "off"} placeholder={props.placeholder} inputMode={props.inputMode} />
    </Field>
  );

  const pickLogo = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    if (!["image/png", "image/jpeg"].includes(file.type)) return setProblem(t("The logo is a PNG or a JPEG. Choose one of those."));
    if (file.size > LARGEST_LOGO) return setProblem(t("The logo is larger than 512 KB. Choose a smaller picture."));
    const reader = new FileReader();
    reader.onload = () => {
      const data = String(reader.result ?? "");
      setProblem(undefined);
      setDraft((d) => ({ ...d, logo_base64: data.slice(data.indexOf(",") + 1) }));
    };
    reader.readAsDataURL(file);
  };

  const save = async (event: FormEvent) => {
    event.preventDefault();
    const number = (raw: string) => (raw.trim() === "" ? undefined : Number(raw.replace(",", ".")));
    const given: Firm = { ...draft, default_tax_rate: number(rate), payment_days: number(days) };
    if (given.default_tax_rate !== undefined && Number.isNaN(given.default_tax_rate)) return setProblem(t("The tax rate is a percentage, such as 19."));
    setSaving(true);
    const why = await attempt({ do: "set_firm", firm: given }, t("Saved the firm's profile."));
    setSaving(false);
    setProblem(why);
    if (!why) navigate(href());
  };

  return (
    <form className="sheet-form" aria-label={t("Firm profile")} onSubmit={save}>
      {part === "firm" ? (
        <>
          <div className="firm-logo">
            {draft.logo_base64 ? (
              <img src={`data:${logoType(draft.logo_base64)};base64,${draft.logo_base64}`} alt={t("Logo")} className="firm-logo-image" />
            ) : (
              <span className="firm-logo-empty" aria-hidden="true"><IconPhoto size={20} /></span>
            )}
            <Button type="button" size="s" onClick={() => picker.current?.click()}>{draft.logo_base64 ? t("Change logo") : t("Add logo")}</Button>
            {draft.logo_base64 ? <Button type="button" variant="ghost" size="s" onClick={() => setDraft({ ...draft, logo_base64: undefined })}>{t("Remove")}</Button> : null}
            <input ref={picker} type="file" accept="image/png,image/jpeg" hidden onChange={pickLogo} />
          </div>
          {text("legal_name", t("Legal name"), { autoComplete: "organization" })}
          {text("street", t("Street"), { autoComplete: "street-address" })}
          <div className="firm-pair">
            {text("postcode", t("Postcode"), { autoComplete: "postal-code" })}
            {text("city", t("City"), { autoComplete: "address-level2" })}
          </div>
          {text("country", t("Country code"), { placeholder: "DE", autoComplete: "country" })}
          {text("email", t("Email"), { inputMode: "email", autoComplete: "email" })}
          {text("phone", t("Phone"), { inputMode: "tel", autoComplete: "tel" })}
          {text("website", t("Website"), { inputMode: "url", autoComplete: "url" })}
          {text("managing_directors", t("Managing directors"))}
          {text("register", t("Commercial register"))}
        </>
      ) : null}
      {part === "tax" ? (
        <>
          {text("tax_number", t("Tax number"))}
          {text("vat_id", t("VAT ID"), { placeholder: "DE123456789" })}
          <Field label={t("Default tax rate (%)")}>
            <TextInput value={rate} onChange={(e) => setRate(e.target.value.replace(/[^\d.,]/g, ""))} inputMode="numeric" placeholder="19" />
          </Field>
          <Field label={t("Days to pay")}>
            <TextInput value={days} onChange={(e) => setDays(e.target.value.replace(/\D/g, ""))} inputMode="numeric" placeholder="14" />
          </Field>
          <Checkbox checked={Boolean(draft.small_business)} onChange={(small_business) => setDraft({ ...draft, small_business })} label={t("Small business, charging no VAT")} />
        </>
      ) : null}
      {part === "bank" ? (
        <>
          {text("iban", t("IBAN"))}
          {text("bic", t("BIC"))}
          {text("bank_name", t("Bank"))}
        </>
      ) : null}
      {part === "accounting" ? (
        <>
          {text("datev_consultant", t("Consultant number"), { inputMode: "numeric" })}
          {text("datev_client", t("Client number"), { inputMode: "numeric" })}
        </>
      ) : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="connect-foot"><Button type="submit" className="wide" variant="primary" disabled={saving}>{saving ? t("Saving…") : t("Save")}</Button></div>
    </form>
  );
}

/** The profile's parts, a row each, saying what's filled in. */
export function FirmProfile({ firm, attempt }: { firm: Firm; attempt: Attempt }) {
  const part = (id: Part, name: string, said: (string | undefined)[], icon: ReactNode): SettingItem => ({
    id, name, state: said.filter(Boolean).join(" · ") || t("Not filled in"), mark: <span className="glyph brand">{icon}</span>, body: <PartForm part={id} firm={firm} attempt={attempt} />,
  });
  return (
    <SettingRows
      label={t("Firm")}
      href={href}
      items={[
        part("firm", t("Name and address"), [firm.legal_name, firm.street, [firm.postcode, firm.city].filter(Boolean).join(" ")], <IconBuilding size={16} aria-hidden="true" />),
        part("tax", t("Tax"), [firm.vat_id || firm.tax_number, firm.small_business ? t("No VAT") : firm.default_tax_rate === undefined ? undefined : `${firm.default_tax_rate} %`, firm.payment_days ? t("{n} days to pay", { n: firm.payment_days }) : undefined], <IconReceiptTax size={16} aria-hidden="true" />),
        part("bank", t("Bank"), [firm.bank_name, firm.iban ? `… ${firm.iban.slice(-4)}` : undefined], <IconBuildingBank size={16} aria-hidden="true" />),
        part("accounting", t("Accountant's export"), [firm.datev_consultant, firm.datev_client], <IconFileExport size={16} aria-hidden="true" />),
      ]}
    />
  );
}
