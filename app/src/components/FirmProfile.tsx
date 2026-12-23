// The firm's profile, in Settings' Firm: who the firm is on its own documents, such as an invoice or a quote. An
// app's templates read it as `firm`. Only someone who may manage sees or changes it, and each change is on the record.

import { useEffect, useRef, useState, type ChangeEvent } from "react";
import { IconPhoto, IconTrash } from "@tabler/icons-react";
import { t } from "../i18n";
import { Button, Checkbox, Field, TextInput } from "../ui";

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

export function FirmProfile({ firm, onSave }: { firm: Firm; onSave: (firm: Firm) => Promise<boolean> }) {
  const [draft, setDraft] = useState<Firm>(firm);
  const [rate, setRate] = useState(firm.default_tax_rate === undefined ? "" : String(firm.default_tax_rate));
  const [days, setDays] = useState(firm.payment_days === undefined ? "" : String(firm.payment_days));
  const [problem, setProblem] = useState<string>();
  const [saving, setSaving] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  useEffect(() => {
    setDraft(firm);
    setRate(firm.default_tax_rate === undefined ? "" : String(firm.default_tax_rate));
    setDays(firm.payment_days === undefined ? "" : String(firm.payment_days));
  }, [firm]);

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

  const save = async () => {
    setProblem(undefined);
    const number = (raw: string) => (raw.trim() === "" ? undefined : Number(raw.replace(",", ".")));
    const given: Firm = { ...draft, default_tax_rate: number(rate), payment_days: number(days) };
    if (given.default_tax_rate !== undefined && Number.isNaN(given.default_tax_rate)) return setProblem(t("The tax rate is a percentage, such as 19."));
    setSaving(true);
    const done = await onSave(given);
    setSaving(false);
    if (!done) return;
  };

  return (
    <form
      className="firm-profile"
      aria-label={t("Firm profile")}
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {problem ? <p className="problem mb-4" role="alert">{problem}</p> : null}

      <section className="card firm-section" aria-labelledby="firm-who">
        <h3 id="firm-who" className="section-title">{t("Firm")}</h3>
        <div className="firm-logo">
          {draft.logo_base64 ? (
            <img src={`data:${logoType(draft.logo_base64)};base64,${draft.logo_base64}`} alt={t("Logo")} className="firm-logo-image" />
          ) : (
            <span className="firm-logo-empty" aria-hidden="true"><IconPhoto size={20} /></span>
          )}
          <div className="settings-inline-form">
            <Button type="button" variant="ghost" size="s" onClick={() => picker.current?.click()}>{draft.logo_base64 ? t("Change logo") : t("Add logo")}</Button>
            {draft.logo_base64 ? (
              <Button type="button" variant="ghost" size="s" onClick={() => setDraft({ ...draft, logo_base64: undefined })}>
                <IconTrash size={14} aria-hidden="true" />
                {t("Remove")}
              </Button>
            ) : null}
            <input ref={picker} type="file" accept="image/png,image/jpeg" hidden onChange={pickLogo} />
          </div>
          <span className="quiet t-s">{t("PNG or JPEG, up to 512 KB.")}</span>
        </div>
        <div className="firm-grid">
          {text("legal_name", t("Legal name"), { autoComplete: "organization" })}
          {text("managing_directors", t("Managing directors"))}
          {text("street", t("Street"), { autoComplete: "street-address" })}
          <div className="firm-pair">
            {text("postcode", t("Postcode"), { autoComplete: "postal-code" })}
            {text("city", t("City"), { autoComplete: "address-level2" })}
          </div>
          {text("country", t("Country code"), { placeholder: "DE", autoComplete: "country" })}
          {text("register", t("Commercial register"))}
          {text("email", t("Email"), { inputMode: "email", autoComplete: "email" })}
          {text("phone", t("Phone"), { inputMode: "tel", autoComplete: "tel" })}
          {text("website", t("Website"), { inputMode: "url", autoComplete: "url" })}
        </div>
      </section>

      <section className="card firm-section" aria-labelledby="firm-tax">
        <h3 id="firm-tax" className="section-title">{t("Tax")}</h3>
        <div className="firm-grid">
          {text("tax_number", t("Tax number"))}
          {text("vat_id", t("VAT ID"), { placeholder: "DE123456789" })}
          <Field label={t("Default tax rate (%)")}>
            <TextInput value={rate} onChange={(e) => setRate(e.target.value.replace(/[^\d.,]/g, ""))} inputMode="numeric" placeholder="19" />
          </Field>
          <Field label={t("Days to pay")}>
            <TextInput value={days} onChange={(e) => setDays(e.target.value.replace(/\D/g, ""))} inputMode="numeric" placeholder="14" />
          </Field>
        </div>
        <Checkbox
          checked={Boolean(draft.small_business)}
          onChange={(small_business) => setDraft({ ...draft, small_business })}
          label={t("Small business, charging no VAT")}
          hint={t("Its invoices charge no VAT and say why (§ 19 UStG).")}
        />
      </section>

      <section className="card firm-section" aria-labelledby="firm-bank">
        <h3 id="firm-bank" className="section-title">{t("Bank")}</h3>
        <div className="firm-grid">
          {text("iban", t("IBAN"))}
          {text("bic", t("BIC"))}
          {text("bank_name", t("Bank"))}
        </div>
      </section>

      <section className="card firm-section" aria-labelledby="firm-accounting">
        <h3 id="firm-accounting" className="section-title">{t("Accountant's export")}</h3>
        <div className="firm-grid">
          {text("datev_consultant", t("Consultant number"), { inputMode: "numeric" })}
          {text("datev_client", t("Client number"), { inputMode: "numeric" })}
        </div>
      </section>

      <div className="settings-end">
        <Button type="submit" variant="primary" disabled={saving}>{saving ? t("Saving…") : t("Save")}</Button>
      </div>
    </form>
  );
}
