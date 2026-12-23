// What a link for people outside opens: the one page, and nothing else of Sepia. No rail, no search, no sign-in.
// `/sign/SECRET` is a record's signing page: read it, confirm it's you with a code sent to your email, and sign with
// your full name. `/in/ADDRESS` is an app's request form. Everything comes from `/api/public/...`, which answers as the
// link or the form, cleared for this page only. An expired, revoked or mistyped link opens the same page, which names
// nothing. The page is in German for a browser that asks for German.

import { useEffect, useRef, useState, type FormEvent } from "react";
import { IconDownload } from "@tabler/icons-react";
import { describe, useLoad } from "../load";
import { formatDate } from "../format";
import { setLanguage, t } from "../i18n";
import { Button, Checkbox, Field, TextArea, TextInput } from "../ui";

/** What a public address answered that it won't do, with the words to show. */
class Refusal extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

async function ask(path: string, body?: unknown): Promise<any> {
  const response = await fetch(path, {
    method: body === undefined ? "GET" : "POST",
    headers: { "Content-Type": "application/json", "X-Sepia": "1" },
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "omit",
    referrerPolicy: "no-referrer",
  });
  const value = await response.json().catch(() => ({ error: "cant", message: t("This couldn't be done just now.") }));
  if (value && typeof value.error === "string") throw new Refusal(value.error, value.message ?? value.error);
  return value;
}

/** The browser's own language picks the page's: German for German, otherwise English. Nothing is kept. */
function useOutsideLanguage() {
  const set = useRef(false);
  if (!set.current) {
    set.current = true;
    const german = (navigator.languages ?? [navigator.language]).some((l) => l?.toLowerCase().startsWith("de"));
    setLanguage(german ? "de" : "en");
  }
}

function Firm({ name }: { name?: string | null }) {
  if (!name) return null;
  return (
    <div className="out-firm">
      <span className="out-logo" aria-hidden="true">{name.trim().charAt(0).toUpperCase()}</span>
      {name}
    </div>
  );
}

function Shell({ children, state }: { children: React.ReactNode; state: string }) {
  return (
    <main className="outside" data-outside={state}>
      <div className="out-card">{children}</div>
    </main>
  );
}

/** The page every link that opens nothing gets: it names no firm, no record and no reason. */
function Nothing() {
  return (
    <Shell state="nothing">
      <h1 className="h2 out-title">{t("This link doesn't open anything")}</h1>
      <p className="soft">{t("It may have expired, been withdrawn, or been copied wrong. Ask whoever sent it for a new one.")}</p>
    </Shell>
  );
}

type Shown = { name: string; type: string; value: unknown };

type SignPage = {
  state: "waiting" | "confirmed" | "signed" | "locked";
  firm: string;
  title?: string;
  values?: Shown[];
  signer_name?: string | null;
  address?: string;
  expires_at?: string;
  code_sent?: boolean;
  tries_left?: number;
  file_name?: string | null;
  page_count?: number | null;
  signed_at?: string;
  signed_name?: string;
};

function shownValue(v: Shown): string {
  const value = v.value as any;
  if (value === null || value === undefined || value === "") return "";
  if (typeof value === "object" && "amount" in value) {
    try {
      return new Intl.NumberFormat(undefined, { style: "currency", currency: value.currency ?? "EUR" }).format(Number(value.amount));
    } catch {
      return `${value.amount} ${value.currency ?? ""}`;
    }
  }
  if (v.type === "date" && typeof value === "string") return formatDate(value);
  return String(value);
}

function niceName(name: string): string {
  const words = name.replace(/_/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function SignView({ secret }: { secret: string }) {
  useOutsideLanguage();
  const base = `/api/public/sign/${encodeURIComponent(secret)}`;
  const read = useLoad<SignPage>(() => ask(base), [secret]);
  const [digits, setDigits] = useState("");
  const [name, setName] = useState("");
  const [agree, setAgree] = useState(false);
  const [said, setSaid] = useState<{ wrong?: number; asked?: boolean; problem?: string }>({});
  const [busy, setBusy] = useState(false);
  const [page, setPage] = useState<SignPage>();
  useEffect(() => {
    if (read.data) setPage(read.data);
  }, [read.data]);
  // Opening the link emails its code, as its email says, unless one was sent in the last quarter of an hour.
  const asked = useRef(false);
  useEffect(() => {
    const opened = read.data;
    if (!opened || asked.current || opened.state !== "waiting" || opened.code_sent) return;
    asked.current = true;
    ask(`${base}/code`, {})
      .then((r) => (r.state === "locked" ? setPage({ ...opened, state: "locked" }) : setSaid({ asked: true })))
      .catch((error) => setSaid({ problem: describe(error) }));
  }, [read.data, base]);
  if (read.problem) return <Nothing />;
  const p = page;
  if (!p) return <Shell state="loading"><p className="soft">{t("Loading…")}</p></Shell>;

  const act = async (what: () => Promise<void>) => {
    setBusy(true);
    try {
      await what();
    } catch (error) {
      // A link that stopped opening while it was open, such as one revoked, shows what any such link shows.
      if (error instanceof Refusal && error.code === "not_found") {
        read.reload();
      } else {
        setSaid((s) => ({ ...s, problem: describe(error) }));
      }
    } finally {
      setBusy(false);
    }
  };
  const sendCode = () =>
    act(async () => {
      setSaid((s) => ({ asked: s.asked }));
      const r = await ask(`${base}/code`, {});
      if (r.state === "locked") setPage({ ...p, state: "locked" });
      else setSaid({ asked: true });
    });
  const confirm = (event: FormEvent) => {
    event.preventDefault();
    void act(async () => {
      const r = await ask(`${base}/confirm`, { code: digits });
      if (r.state === "confirmed") {
        setPage({ ...p, state: "confirmed" });
        setSaid({});
      } else if (r.state === "locked") {
        setPage({ ...p, state: "locked" });
      } else {
        // The code was sent, so its field stays, with how many tries are left.
        setSaid({ asked: true, wrong: r.tries_left });
        setDigits("");
      }
    });
  };
  const sign = (event: FormEvent) => {
    event.preventDefault();
    void act(async () => {
      const r = await ask(`${base}/sign`, { name, agree });
      if (r.state === "signed") setPage({ ...p, state: "signed", signed_at: r.signed_at, signed_name: r.signed_name, address: r.address });
      else if (r.state === "locked") setPage({ ...p, state: "locked" });
    });
  };

  if (p.state === "locked") {
    return (
      <Shell state="locked">
        <Firm name={p.firm} />
        <h1 className="h2 out-title">{t("This link is locked")}</h1>
        <p className="soft">{t("The code was wrong five times, so the link no longer works. Ask {firm} to send you a new one.", { firm: p.firm })}</p>
      </Shell>
    );
  }
  if (p.state === "signed") {
    if (!p.signed_at) return <Nothing />;
    return (
      <Shell state="signed">
        <Firm name={p.firm} />
        <h1 className="h2 out-title">{t("Signed. Thank you.")}</h1>
        <p className="soft">
          {t("You signed {title} on {when}. A copy of the signed PDF is on its way to {address}.", { title: p.title ?? "", when: formatDate(p.signed_at), address: p.address ?? "" })}
        </p>
        <a className="btn" href={`${base}/document?download`} rel="noreferrer" data-download-signed>
          <IconDownload size={16} aria-hidden="true" />
          {t("Download the signed document")}
        </a>
        <p className="out-foot">{t("This link won't open again.")}</p>
      </Shell>
    );
  }

  const confirmed = p.state === "confirmed";
  const pages = p.page_count === 1 ? t("PDF, 1 page") : p.page_count ? t("PDF, {n} pages", { n: p.page_count }) : t("PDF");
  return (
    <Shell state={p.state}>
      <Firm name={p.firm} />
      <h1 className="h2 out-title">{t("Sign {title}", { title: p.title ?? "" })}</h1>
      <p className="soft">
        {p.signer_name ? t("{firm} asks you, {name}, to sign this.", { firm: p.firm, name: p.signer_name }) : t("{firm} asks you to sign this.", { firm: p.firm })}
      </p>

      <div className="out-step done">
        <span className="out-num">1</span>
        <div>
          <h2 className="h3">{t("Read it")}</h2>
          <dl className="pairs out-values">
            {(p.values ?? []).filter((v) => shownValue(v)).map((v) => (
              <div key={v.name} className="out-pair">
                <dt>{niceName(v.name)}</dt>
                <dd>{shownValue(v)}</dd>
              </div>
            ))}
          </dl>
          <a className="btn" href={`${base}/document`} target="_blank" rel="noreferrer" data-open-document>
            <IconDownload size={16} aria-hidden="true" />
            {t("Open the document ({pages})", { pages })}
          </a>
        </div>
      </div>

      <div className={`out-step${confirmed ? " done" : ""}`}>
        <span className="out-num">2</span>
        <div>
          <h2 className="h3">{t("Confirm it's you")}</h2>
          {confirmed ? (
            <p className="soft small">{t("Confirmed with the code sent to {address}.", { address: p.address ?? "" })}</p>
          ) : (
            <form onSubmit={confirm}>
              <p className="soft small">
                {p.code_sent || said.asked ? t("We sent a 6-digit code to {address}.", { address: p.address ?? "" }) : t("We'll send a 6-digit code to {address}.", { address: p.address ?? "" })}
              </p>
              {p.code_sent || said.asked ? (
                <>
                  <Field label={t("The code")} error={said.wrong !== undefined ? t("That code isn't right. {n} tries left.", { n: said.wrong }) : undefined}>
                    <TextInput
                      className="out-code"
                      inputMode="numeric"
                      autoComplete="one-time-code"
                      maxLength={6}
                      value={digits}
                      onChange={(e) => setDigits(e.target.value.replace(/\D/g, "").slice(0, 6))}
                      data-code
                    />
                  </Field>
                  <div className="btn-row">
                    <Button type="submit" variant="primary" disabled={busy || digits.length !== 6} data-confirm>{t("Confirm")}</Button>
                    <Button variant="ghost" disabled={busy} onClick={() => void sendCode()} data-new-code>{t("Send a new code")}</Button>
                  </div>
                </>
              ) : (
                <Button variant="primary" disabled={busy} onClick={() => void sendCode()} data-send-code>{t("Send me a code")}</Button>
              )}
            </form>
          )}
        </div>
      </div>

      <div className={`out-step${confirmed ? "" : " later"}`}>
        <span className="out-num">3</span>
        <div>
          <h2 className="h3">{t("Sign")}</h2>
          <form onSubmit={sign}>
            <Field label={t("Your full name")}>
              <TextInput value={name} disabled={!confirmed} autoComplete="name" maxLength={200} onChange={(e) => setName(e.target.value)} data-name />
            </Field>
            <Checkbox checked={agree} disabled={!confirmed} onChange={setAgree} label={t("I've read it and sign it.")} />
            <div className="btn-row out-sign">
              <Button type="submit" variant="primary" disabled={!confirmed || busy || name.trim().length < 2 || !agree} data-sign>{t("Sign")}</Button>
            </div>
          </form>
        </div>
      </div>
      {said.problem ? <p className="problem">{said.problem}</p> : null}
      {p.expires_at ? (
        <p className="out-foot">{t("Expires on {when}.", { when: formatDate(p.expires_at) })}</p>
      ) : null}
    </Shell>
  );
}

type FormPage = {
  firm: string;
  label: string;
  summary?: string | null;
  fields: { param: string; label: string; type: string; required: boolean; values?: string[] }[];
};

export function RequestView({ address }: { address: string }) {
  useOutsideLanguage();
  const base = `/api/public/form/${encodeURIComponent(address)}`;
  const read = useLoad<FormPage>(() => ask(base), [address]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [problem, setProblem] = useState<string>();
  const [sent, setSent] = useState(false);
  const [busy, setBusy] = useState(false);
  if (read.problem) return <Nothing />;
  const f = read.data;
  if (!f) return <Shell state="loading"><p className="soft">{t("Loading…")}</p></Shell>;
  if (sent) {
    return (
      <Shell state="thanks">
        <Firm name={f.firm} />
        <h1 className="h2 out-title">{t("Thank you")}</h1>
        <p className="soft">{t("Your request reached {firm}. They'll get back to you.", { firm: f.firm })}</p>
      </Shell>
    );
  }
  const send = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      await ask(base, { values });
      setSent(true);
    } catch (error) {
      if (error instanceof Refusal && error.code === "not_found") read.reload();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Shell state="intake">
      <Firm name={f.firm} />
      <h1 className="h2 out-title">{t(f.label)}</h1>
      {f.summary ? <p className="soft">{t(f.summary)}</p> : null}
      <form onSubmit={send} className="out-form">
        {f.fields.map((field) => (
          <Field key={field.param} label={t(field.label)}>
            {field.type === "text" ? (
              <TextArea value={values[field.param] ?? ""} maxLength={2000} required={field.required} onChange={(e) => setValues({ ...values, [field.param]: e.target.value })} data-field={field.param} />
            ) : (
              <TextInput
                type={field.param === "email" ? "email" : field.type === "integer" || field.type === "decimal" ? "number" : "text"}
                value={values[field.param] ?? ""}
                maxLength={2000}
                required={field.required}
                onChange={(e) => setValues({ ...values, [field.param]: e.target.value })}
                data-field={field.param}
              />
            )}
          </Field>
        ))}
        {problem ? <p className="problem">{problem}</p> : null}
        <div className="btn-row">
          <Button type="submit" variant="primary" disabled={busy} data-request>{t("Send")}</Button>
        </div>
      </form>
      <p className="out-foot">{t("What you send goes to {firm} only.", { firm: f.firm })}</p>
    </Shell>
  );
}
