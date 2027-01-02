// The firm's profile, Settings' company details: who the firm is on its own documents, such as an invoice or a quote. An
// app's templates read it as `firm`. Only someone who may manage sees or changes it, and each change is on the record.

import { useRef, type ChangeEvent } from "react";
import { t } from "../i18n";
import { Button, useToast } from "../ui";
import type { Attempt } from "./AccessSettings";
import { SettingPage, type Setting, type Typed } from "./SettingForm";

export type Firm = {
  legal_name?: string;
  street?: string;
  postcode?: string;
  city?: string;
  country?: string;
  email?: string;
  phone?: string;
  website?: string;
  about?: string;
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

type Words = Exclude<keyof Firm, "small_business" | "default_tax_rate" | "payment_days" | "logo_base64">;

/** The kind of picture a logo's base64 holds, for its preview. */
function logoType(base64: string): string {
  return base64.startsWith("/9j/") ? "image/jpeg" : "image/png";
}

export function FirmPage({ title, firm, attempt }: { title: string; firm: Firm; attempt: Attempt }) {
  const picker = useRef<HTMLInputElement>(null);
  const toast = useToast();
  // The profile is saved whole, so each change is made on what the one before it left, one after the other.
  const kept = useRef(firm);
  const last = useRef<Promise<unknown>>(Promise.resolve());
  const save = (change: Partial<Firm>) => {
    const saved = last.current.then(async () => {
      const next = { ...kept.current, ...change };
      const why = await attempt({ do: "set_firm", firm: next }, t("Saved the firm's profile."));
      if (!why) kept.current = next;
      return why;
    });
    last.current = saved;
    return saved;
  };
  const say = async (why: Promise<string | undefined>) => {
    const said = await why;
    if (said) toast({ text: said });
  };
  const pickLogo = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    if (!["image/png", "image/jpeg"].includes(file.type)) return toast({ text: t("The logo is a PNG or a JPEG. Choose one of those.") });
    if (file.size > LARGEST_LOGO) return toast({ text: t("The logo is larger than 512 KB. Choose a smaller picture.") });
    const reader = new FileReader();
    reader.onload = () => {
      const data = String(reader.result ?? "");
      void say(save({ logo_base64: data.slice(data.indexOf(",") + 1) }));
    };
    reader.readAsDataURL(file);
  };

  const [who, contact, tax, bank, accountant] = [t("Name and address"), t("Contact"), t("Tax and payment"), t("Bank"), t("Accountant's export")];
  const typed = (field: Words, input: Partial<Typed> = {}): Typed => ({ value: firm[field] ?? "", save: (value) => save({ [field]: value || undefined }), ...input });
  const words = (field: Words, part: string, name: string, input?: Partial<Typed>): Setting => ({ id: field, part, name, typed: [typed(field, input)] });
  const number = (field: "default_tax_rate" | "payment_days", name: string, placeholder: string): Setting => ({
    id: field,
    part: tax,
    name,
    typed: [{
      inputMode: "decimal",
      placeholder,
      value: firm[field] === undefined ? "" : String(firm[field]),
      clean: (text) => text.replace(field === "payment_days" ? /\D/g : /[^\d.,]/g, ""),
      save: async (value) => {
        const given = value ? Number(value.replace(",", ".")) : undefined;
        return Number.isNaN(given) ? t("The tax rate is a percentage, such as 19.") : save({ [field]: given });
      },
    }],
  });
  const logo = firm.logo_base64;
  const settings: Setting[] = [
    words("legal_name", who, t("Legal name"), { autoComplete: "organization" }),
    {
      id: "logo",
      part: who,
      name: t("Logo"),
      control: (
        <>
          {logo ? <img src={`data:${logoType(logo)};base64,${logo}`} alt={t("Logo")} className="firm-logo-image" /> : null}
          <Button onClick={() => picker.current?.click()}>{logo ? t("Replace") : t("Choose a picture")}</Button>
          {logo ? <Button variant="ghost" onClick={() => void say(save({ logo_base64: undefined }))}>{t("Remove")}</Button> : null}
        </>
      ),
    },
    words("about", who, t("What you do"), { placeholder: t("In a sentence or two, for your AI to know") }),
    words("street", who, t("Street"), { autoComplete: "street-address" }),
    { id: "city", part: who, name: t("Postcode and city"), typed: [typed("postcode", { name: t("Postcode"), autoComplete: "postal-code" }), typed("city", { name: t("City"), autoComplete: "address-level2" })] },
    words("country", who, t("Country code"), { placeholder: "DE", autoComplete: "country" }),
    words("managing_directors", who, t("Managing directors")),
    words("register", who, t("Commercial register"), { placeholder: "HRB 12345" }),
    words("email", contact, t("Email"), { inputMode: "email", autoComplete: "email" }),
    words("phone", contact, t("Phone"), { inputMode: "tel", autoComplete: "tel" }),
    words("website", contact, t("Website"), { inputMode: "url", autoComplete: "url" }),
    words("tax_number", tax, t("Tax number")),
    words("vat_id", tax, t("VAT ID"), { placeholder: "DE123456789" }),
    {
      id: "small_business",
      part: tax,
      name: t("Charges VAT"),
      picked: { value: firm.small_business ? "no" : "yes", options: [{ value: "yes", label: t("Yes") }, { value: "no", label: t("No, a small business") }], pick: (value) => void say(save({ small_business: value === "no" })) },
    },
    ...(firm.small_business ? [] : [number("default_tax_rate", t("Default tax rate (%)"), "19")]),
    number("payment_days", t("Days to pay"), "14"),
    words("bank_name", bank, t("Bank")),
    words("iban", bank, t("IBAN"), { placeholder: "DE00 0000 0000 0000 0000 00" }),
    words("bic", bank, t("BIC")),
    words("datev_consultant", accountant, t("Consultant number"), { inputMode: "numeric" }),
    words("datev_client", accountant, t("Client number"), { inputMode: "numeric" }),
  ];
  return (
    <SettingPage title={title} settings={settings}>
      <input ref={picker} type="file" accept="image/png,image/jpeg" hidden aria-label={t("Logo")} onChange={pickLogo} />
    </SettingPage>
  );
}
