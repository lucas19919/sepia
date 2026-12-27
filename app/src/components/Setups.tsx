// Settings' chats and sign-ins as tiles, each opening a sheet of numbered steps. What's pasted is checked, sealed and
// never shown again, and a key set by its variable where Sepia runs wins.

import { useState, type ReactNode } from "react";
import { IconDownload, IconLock } from "@tabler/icons-react";
import { navigate, useSearch } from "../router";
import { Field, TextInput } from "../ui";
import { t } from "../i18n";
import { type SetupsRead, type Where, type Spec, SPECS, CHAT_TILES, SIGN_IN_TILES, isSetup, nameOf, Mark, pathFor } from "./SetupSpecs";
import { SetupSheet } from "./SetupSheet";
import { OpenRow, SideSheet } from "./SideSheet";
import { accessHref } from "./AccessSettings";

export function Tile({ spec, state, on, flag, where }: { spec: Spec; state?: string | null; on?: boolean; flag?: ReactNode; where: Where }) {
  return (
    <button type="button" className="bento-tile setup-tile" data-setup={spec.id} data-on={on ? "" : undefined} aria-label={nameOf(spec)} onClick={() => navigate(pathFor(where, spec.id))}>
      <Mark spec={spec} />
      {flag ? <span className="setup-flag">{flag}</span> : on ? <span className="bento-on">{t("On")}</span> : null}
      <span className="setup-tile-text">
        <span className="bento-name">{nameOf(spec)}</span>
        {state === undefined ? null : <span className="meta truncate">{state || t("Not set up")}</span>}
      </span>
    </button>
  );
}

/** What stands where a board will, while it's read or once that failed. */
export function Unread({ problem }: { problem?: string }) {
  return problem ? <p className="problem mb-4" role="alert">{problem}</p> : <div className="skeleton tall" aria-label={t("Loading")} />;
}

/** Channels: Slack, Teams, Discord and Email, each a tile, and the firm's mailbox where an app keeps one, and the open
 * one's sheet. */
export function ChannelsBoard({ open, read: r, onChanged, onSignedOut }: { open?: string; read: SetupsRead; onChanged: () => void; onSignedOut?: () => void }) {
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
      {spec ? <SetupSheet key={spec.id} spec={spec} read={r} onChanged={onChanged} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

/** Access's sign-in: Password, which stays on beside single sign-on, and a tile for each identity provider. */
export function SignInBoard({ open, read: r, onChanged, onSignedOut }: { open?: string; read: SetupsRead; onChanged: () => void; onSignedOut?: () => void }) {
  const spec = isSetup(open) && SPECS[open].where === "access" && open !== "siem" ? SPECS[open] : undefined;
  const on = r.sign_in?.provider;
  return (
    <div data-loaded>
      <div className="setup-board five" aria-label={t("Sign-in")}>
        <div className="bento-tile setup-tile setup-static" data-setup="password" title={t("Passwords stay on for anyone single sign-on doesn't cover.")}>
          <span className="glyph"><IconLock size={16} aria-hidden="true" /></span>
          {on ? null : <span className="bento-on">{t("On")}</span>}
          <span className="setup-tile-text">
            <span className="bento-name">{t("Password")}</span>
            <span className="meta truncate">{on ? t("For accounts outside sign-in") : t("Everyone")}</span>
          </span>
        </div>
        {SIGN_IN_TILES.map((id) => <Tile key={id} spec={SPECS[id]} where="access" on={on === id} state={on === id ? t("On beside passwords") : ""} />)}
      </div>
      {spec ? <SetupSheet key={spec.id} spec={spec} read={r} onChanged={onChanged} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

/** Access' audit log: the SIEM it's sent to, and an export of any stretch of it as NDJSON, which is on the log itself. */
export function AuditBoard({ open, read: r, onChanged, onSignedOut }: { open?: string; read: SetupsRead; onChanged: () => void; onSignedOut?: () => void }) {
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const exporting = useSearch().get("sheet") === "export";
  const sink = r.siem;
  const mark = <span className="glyph brand"><IconDownload size={16} aria-hidden="true" /></span>;
  const range = new URLSearchParams();
  if (from) range.set("from", from);
  if (to) range.set("to", to);
  const query = range.toString();
  const href = `/api/audit/export${query ? `?${query}` : ""}`;
  return (
    <div data-loaded>
      <div className="card rows" aria-label={t("Audit log")}>
        <OpenRow
          data-setup="siem"
          title={nameOf(SPECS.siem)}
          sub={(sink?.on && sink.summary) || t("Not set up")}
          end={sink?.on && sink.problem ? <span className="tag decide">{t("Not sending")}</span> : undefined}
          onOpen={() => navigate(pathFor("access", "siem"))}
        />
        <OpenRow data-setting="export" title={t("Export")} sub={t("NDJSON, each entry with its hash")} onOpen={() => navigate(accessHref("export"))} />
      </div>
      {exporting ? <SideSheet mark={mark} label={t("Export")} onClose={() => navigate(accessHref("audit"))}>
        <h2 className="h2 connect-title">{t("Export the audit log")}</h2>
        <form className="sheet-form" onSubmit={(e) => e.preventDefault()}>
          <Field label={t("From")}>
            <TextInput type="date" value={from} onChange={(e) => setFrom(e.target.value)} />
          </Field>
          <Field label={t("Until")}>
            <TextInput type="date" value={to} onChange={(e) => setTo(e.target.value)} />
          </Field>
          <div className="connect-foot">
            <a className="btn primary wide" href={href} download="sepia-audit.ndjson" data-export>
              <IconDownload size={14} aria-hidden="true" />{t("Export NDJSON")}
            </a>
          </div>
        </form>
      </SideSheet> : null}
      {open === "siem" ? <SetupSheet key="siem" spec={SPECS.siem} read={r} onChanged={onChanged} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

/** Which setup an older address opens: Integrations' and Channels' `channel=slack` or `#slack`, and Mail as Email. */
export function setupFromAddress(search: URLSearchParams): string | undefined {
  const wanted = search.get("setup") ?? search.get("channel") ?? window.location.hash.slice(1);
  if (!wanted) return undefined;
  return wanted === "mail" ? "email" : wanted;
}
