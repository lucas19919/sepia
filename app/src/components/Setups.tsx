// Settings' chats and sign-ins as tiles, each opening a sheet of numbered steps. What's pasted is checked, sealed and
// never shown again, and a key set by its variable where Sepia runs wins.

import { useState } from "react";
import { IconDownload, IconLock } from "@tabler/icons-react";
import { navigate } from "../router";
import { Badge, Field, Problem, TextInput } from "../ui";
import { t } from "../i18n";
import { type SetupsRead, type Spec, SPECS, CHAT_TILES, SIGN_IN_TILES, isSetup, nameOf, Mark } from "./SetupSpecs";
import { SetupSheet } from "./SetupSheet";
import { Block, EditBlock, FactLine } from "./RecordParts";
import { accessHref } from "./AccessSettings";
import { Loading } from "./Loading";
import { Tile } from "./Tile";
import type { Where } from "../spaces";
import { pathFor } from "../spaces";

/** One that can be set up. Once it's on, its tile says so and what it's set to. */
export function SetupTile({ spec, state, on, flag, where }: { spec: Spec; state?: string | null; on?: boolean; flag?: string; where: Where }) {
  return (
    <Tile
      mark={<Mark spec={spec} />}
      name={nameOf(spec)}
      // One with nothing more to say than that it's on says it once.
      sub={on && state !== "On" ? state : undefined}
      state={flag ? { text: flag, as: "decide" } : on ? { text: t("On") } : undefined}
      size={on || flag ? "wide" : undefined}
      data-setup={spec.id}
      data-on={on ? "" : undefined}
      onOpen={() => navigate(pathFor(where, spec.id))}
    />
  );
}

/** What stands where a board will, while it's read or once that failed. */
export function Unread({ problem }: { problem?: string }) {
  return problem ? <Problem className="mb-4">{problem}</Problem> : <Loading as="tiles" n={5} />;
}

/** Channels: Slack, Teams, Discord and Email, each a tile, and the firm's mailbox where an app keeps one, and the open
 * one's sheet. */
export function ChannelsBoard({ open, read: r, onChanged, onSignedOut }: { open?: string; read: SetupsRead; onChanged: () => void; onSignedOut?: () => void }) {
  const spec = isSetup(open) && SPECS[open].where === "channels" ? SPECS[open] : undefined;
  return (
    <div data-loaded>
      <section className="bento" aria-label={t("Channels")}>
        {CHAT_TILES.map((id) => {
          const c = r.chats.find((x) => x.id === id);
          return <SetupTile key={id} spec={SPECS[id]} where="channels" on={c?.on} state={c?.summary} flag={c?.waiting ? t("{n} to sort", { n: c.waiting }) : undefined} />;
        })}
        {r.mailbox ? <SetupTile spec={SPECS.mailbox} where="channels" on={r.mailbox.login.set} state={r.mailbox.pairs.find(([k]) => k === "Mailbox")?.[1] ?? t("Set where Sepia runs")} /> : null}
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
      <div className="bento" aria-label={t("Sign-in")}>
        <Tile
          mark={<span className="glyph"><IconLock size={16} aria-hidden="true" /></span>}
          name={t("Password")}
          sub={on ? t("For accounts outside sign-in") : t("Everyone")}
          state={{ text: t("On") }}
          size="wide"
          title={t("Passwords stay on for anyone single sign-on doesn't cover.")}
          data-setup="password"
        />
        {SIGN_IN_TILES.map((id) => <SetupTile key={id} spec={SPECS[id]} where="access" on={on === id} state={t("On beside passwords")} />)}
      </div>
      {spec ? <SetupSheet key={spec.id} spec={spec} read={r} onChanged={onChanged} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

/** Access' audit log: the SIEM it's sent to, and an export of any stretch of it as NDJSON, which is on the log itself. */
export function AuditBoard({ open, read: r, onChanged, onSignedOut }: { open?: string; read: SetupsRead; onChanged: () => void; onSignedOut?: () => void }) {
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const sink = r.siem;
  const range = new URLSearchParams();
  if (from) range.set("from", from);
  if (to) range.set("to", to);
  const query = range.toString();
  const href = `/api/audit/export${query ? `?${query}` : ""}`;
  return (
    <div data-loaded className="cards">
      <EditBlock
        title={nameOf(SPECS.siem)}
        data-setup="siem"
        filled={sink?.on}
        open={open === "siem"}
        onOpen={(on) => navigate(on ? pathFor("access", "siem") : accessHref("audit"))}
        form={<SetupSheet spec={SPECS.siem} read={r} onChanged={onChanged} onSignedOut={onSignedOut} />}
      >
        <FactLine name={t("Sends to")}>{sink?.summary}</FactLine>
        {sink?.problem ? <FactLine name={t("State")}><Badge tone="decide">{t("Not sending")}</Badge></FactLine> : null}
      </EditBlock>
      <Block title={t("Export")} data-setting="export">
        <form className="block-form sheet-form" onSubmit={(e) => e.preventDefault()}>
          <div className="field-pair">
            <Field label={t("From")}>
              <TextInput type="date" value={from} onChange={(e) => setFrom(e.target.value)} />
            </Field>
            <Field label={t("Until")}>
              <TextInput type="date" value={to} onChange={(e) => setTo(e.target.value)} />
            </Field>
          </div>
          <div className="sheet-foot">
            <a className="btn primary" href={href} download="sepia-audit.ndjson" data-export>
              <IconDownload size={14} aria-hidden="true" />{t("Export NDJSON")}
            </a>
          </div>
        </form>
      </Block>
    </div>
  );
}

/** Which setup an older address opens: Integrations' and Channels' `channel=slack` or `#slack`, and Mail as Email. */
export function setupFromAddress(search: URLSearchParams): string | undefined {
  const wanted = search.get("setup") ?? search.get("channel") ?? window.location.hash.slice(1);
  if (!wanted) return undefined;
  return wanted === "mail" ? "email" : wanted;
}
