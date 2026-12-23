// Settings' setups, for someone who may manage: each chat and sign-in is a tile with its state, and a
// tile opens one sheet, the way Build's Connect does (AI providers and their models are Providers.tsx). The sheet numbers the steps the setup waits on; only the first one
// not done is open, a done one is a line with its result, and the ones to come show their titles. Once nothing waits,
// what to choose (what it may show, where it posts, which model) shows under a rule, then the foot's button turns it on.
// An on setup opens to what it's set to, with Turn off, which deletes what was sealed for it.
//
// Codes, tokens and keys are pasted once, sent to Sepia, checked with their own system and sealed there: never shown
// again, and never kept on the page once it's on. A key set by its variable where Sepia runs wins, and the sheet says
// it's set there. Without SEPIA_SECRETS_KEY nothing can be sealed, and the sheet says how to set it.
//
// Where an app keeps the firm's mail as threads, such as Email, Channels has a Mailbox tile too: the firm's own
// mailbox, apart from Sepia's own Email. Its sheet takes the address, the password or API key, and the server and
// account only where Sepia can't find them. Sepia tries JMAP first, as Stalwart speaks it, and IMAP and SMTP after.

import { useState, type ReactNode } from "react";
import { IconDownload, IconLock } from "@tabler/icons-react";
import { setups } from "../api";
import { useLoad } from "../load";
import { navigate } from "../router";
import { Field, Section, TextInput } from "../ui";
import { t } from "../i18n";
import { type SetupsRead, type Where, type Spec, SPECS, CHAT_TILES, SIGN_IN_TILES, isSetup, nameOf, Mark, pathFor } from "./SetupSpecs";
import { SetupSheet } from "./SetupSheet";

export function Tile({ spec, state, on, flag, where }: { spec: Spec; state?: string | null; on?: boolean; flag?: ReactNode; where: Where }) {
  return (
    <button type="button" className="bento-tile setup-tile" data-setup={spec.id} data-on={on ? "" : undefined} aria-label={nameOf(spec)} onClick={() => navigate(pathFor(where, spec.id))}>
      <Mark spec={spec} />
      {flag ? <span className="setup-flag">{flag}</span> : on ? <span className="bento-on">{t("On")}</span> : null}
      <span className="setup-tile-text">
        <span className="bento-name">{nameOf(spec)}</span>
        {state === undefined ? null : <span className="setup-tile-state">{state || t("Not set up")}</span>}
      </span>
    </button>
  );
}

export function Problem({ text }: { text: string }) {
  return <p className="problem mb-4" role="alert">{text}</p>;
}

/** Channels: Slack, Teams, Discord and Email, each a tile, and the firm's mailbox where an app keeps one, and the open
 * one's sheet. */
export function ChannelsBoard({ open, data, reload, onSignedOut }: { open?: string; data?: SetupsRead; reload?: () => void; onSignedOut?: () => void }) {
  const own = useLoad<SetupsRead>(() => (data ? Promise.resolve(data) : setups.read()), [Boolean(data)], onSignedOut);
  const r = data ?? own.data;
  const refresh = reload ?? own.reload;
  if (!r && own.problem) return <Problem text={own.problem} />;
  if (!r) return <div className="quiet">{t("Loading…")}</div>;
  const spec = isSetup(open) && SPECS[open].where === "channels" ? SPECS[open] : undefined;
  return (
    <div data-loaded>
      <section className="ui-section setup-section" aria-label={t("Channels")}>
        <div className={`setup-board${r.mailbox ? " five" : ""}`} aria-label={t("Channels")}>
          {CHAT_TILES.map((id) => {
            const c = r.chats.find((x) => x.id === id);
            const flag = c?.waiting ? <span className="tag decide">{t("{n} to sort", { n: c.waiting })}</span> : null;
            return <Tile key={id} spec={SPECS[id]} where="channels" on={c?.on} state={c?.on ? c.summary : ""} flag={flag} />;
          })}
          {r.mailbox ? <Tile spec={SPECS.mailbox} where="channels" on={r.mailbox.login.set} state={r.mailbox.login.set ? r.mailbox.pairs.find(([k]) => k === "Mailbox")?.[1] ?? t("Set where Sepia runs") : ""} /> : null}
        </div>
      </section>
      {spec ? <SetupSheet key={spec.id} spec={spec} read={r} onChanged={refresh} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

/** Access's sign-in: Password, which stays on beside single sign-on, and a tile for each identity provider. */
export function SignInBoard({ open, data, reload, bare, onChanged, onSignedOut }: { open?: string; data?: SetupsRead; reload?: () => void; bare?: boolean; onChanged?: () => void; onSignedOut?: () => void }) {
  const own = useLoad<SetupsRead>(() => (data ? Promise.resolve(data) : setups.read()), [Boolean(data)], onSignedOut);
  const r = data ?? own.data;
  const changed = () => {
    (reload ?? own.reload)();
    onChanged?.();
  };
  if (!r && own.problem) return <Problem text={own.problem} />;
  if (!r) return <div className="quiet">{t("Loading…")}</div>;
  const spec = isSetup(open) && SPECS[open].where === "access" && open !== "siem" ? SPECS[open] : undefined;
  const on = r.sign_in?.provider;
  const board = (
    <div className="setup-board five" aria-label={t("Sign-in")}>
      <div className="bento-tile setup-tile setup-static" data-setup="password" title={t("Passwords stay on for anyone single sign-on doesn't cover.")}>
        <span className="glyph"><IconLock size={16} aria-hidden="true" /></span>
        {on ? null : <span className="bento-on">{t("On")}</span>}
        <span className="setup-tile-text">
          <span className="bento-name">{t("Password")}</span>
          <span className="setup-tile-state">{on ? t("For accounts outside sign-in") : t("Everyone")}</span>
        </span>
      </div>
      {SIGN_IN_TILES.map((id) => <Tile key={id} spec={SPECS[id]} where="access" on={on === id} state={on === id ? t("On beside passwords") : ""} />)}
    </div>
  );
  return (
    <div data-loaded>
      {bare ? board : <Section title={t("Sign-in")} className="setup-section">{board}</Section>}
      {spec ? <SetupSheet key={spec.id} spec={spec} read={r} onChanged={changed} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

/** Access' audit log: the SIEM it's sent to, as a tile opening its sheet, and an export of any stretch of it as NDJSON,
 * which is on the log itself. */
export function AuditBoard({ open, data, reload, onSignedOut }: { open?: string; data?: SetupsRead; reload?: () => void; onSignedOut?: () => void }) {
  const own = useLoad<SetupsRead>(() => (data ? Promise.resolve(data) : setups.read()), [Boolean(data)], onSignedOut);
  const r = data ?? own.data;
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  if (!r && own.problem) return <Problem text={own.problem} />;
  if (!r) return <div className="quiet">{t("Loading…")}</div>;
  const sink = r.siem;
  const flag = sink?.on && sink.problem ? <span className="tag decide">{t("Not sending")}</span> : null;
  const range = new URLSearchParams();
  if (from) range.set("from", from);
  if (to) range.set("to", to);
  const query = range.toString();
  const href = `/api/audit/export${query ? `?${query}` : ""}`;
  return (
    <div data-loaded>
      <Section title={t("Sent to")} className="setup-section">
        <div className="setup-board" aria-label={t("Sent to")}>
          <Tile spec={SPECS.siem} where="access" on={sink?.on} state={sink?.on ? sink.summary : ""} flag={flag} />
        </div>
      </Section>
      <Section title={t("Export")} meaning={t("NDJSON audit entries with hashes.")} className="setup-section">
        <form className="audit-export" onSubmit={(e) => e.preventDefault()}>
          <Field label={t("From")}>
            <TextInput type="date" value={from} onChange={(e) => setFrom(e.target.value)} />
          </Field>
          <Field label={t("Until")}>
            <TextInput type="date" value={to} onChange={(e) => setTo(e.target.value)} />
          </Field>
          <a className="btn" href={href} download="sepia-audit.ndjson" data-export>
            <IconDownload size={14} aria-hidden="true" />{t("Export NDJSON")}
          </a>
        </form>
      </Section>
      {open === "siem" ? <SetupSheet key="siem" spec={SPECS.siem} read={r} onChanged={reload ?? own.reload} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

/** Which setup an older address opens: Integrations' and Channels' `channel=slack` or `#slack`, and Mail as Email. */
export function setupFromAddress(search: URLSearchParams): string | undefined {
  const wanted = search.get("setup") ?? search.get("channel") ?? window.location.hash.slice(1);
  if (!wanted) return undefined;
  return wanted === "mail" ? "email" : wanted;
}
