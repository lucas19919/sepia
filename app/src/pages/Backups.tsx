// Backups, the `backups` view of the Backups app: the last backup and the last restore checked, every backup with
// where it went and whether a restore of it was checked, and the destinations. It's on the rail only of whoever may
// manage sources, and everything on it is read through the engine's guard (crates/engine/src/backups): nobody else is
// told there's anything here.
//
// Setting up is three steps in one sheet: where backups go (a destination, checked step by step and sealed), the
// recovery key, and when. The recovery key is made here, in the browser: its private half is downloaded once, as a
// file to keep off this server, and only its public half is sent to Sepia, which encrypts every backup to it. Sepia
// never has the private half, so a backup can't be read with what's on this server alone.
//
// A destination's login is typed once and sealed on Check; it's never shown again. A NAS or server on a private
// network is pinned to its one address. Storage on this server is Sepia's own Garage, turned on from Build's Systems
// (Systems.tsx), and is lost with the server, so another destination is kept beside it. Systems' Backups tile opens a
// destination or the recovery key here at `?sheet=destination` or `?sheet=key`.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconCheck, IconCircleDot, IconDownload, IconHistory, IconLock, IconPlus, IconServer, IconX } from "@tabler/icons-react";
import { backupsApi, SignedOut, type CheckStep } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { formatStamp } from "../format";
import { t } from "../i18n";
import { Button, Checkbox, Drawer, Field, Segmented, Select, TextInput, useToast } from "../ui";

type Check = { id: number; ok: boolean | null; at?: string | null; dismissed?: boolean } | null;
type Backup = {
  id: number;
  stamp: string;
  state: "running" | "done" | "failed";
  started_at: string;
  finished_at?: string | null;
  contents: string[];
  size?: number | null;
  tables?: number | null;
  sent_to: number;
  sent_of: number;
  not_sent: { source: string; said?: string }[];
  problem?: string | null;
  check: Check;
};
type Destination = { source: string; label: string; kind: string; active: boolean; last_ok_at?: string | null; last_error?: string | null; used?: number | null; line?: string; pinned?: string | null };
type Overview = {
  recipient?: string | null;
  started: boolean;
  keep: { daily: number; weekly: number; monthly: number };
  hour: number;
  check_weekday: number;
  next?: { backup: string; check: string } | null;
  backups: Backup[];
  last_check?: { ok: boolean | null; at: string; tables?: number | null; matched?: number | null; backup: string } | null;
  destinations: Destination[];
  storage_here?: { state: string; details: Record<string, unknown> } | null;
  running: boolean;
};

/** A size as people read it, in decimal units like a disk's. */
export function bytes(n: number | null | undefined): string {
  if (n === null || n === undefined) return "—";
  if (n >= 1e12) return `${(n / 1e12).toFixed(1)} TB`;
  if (n >= 1e9) return `${(n / 1e9).toFixed(2)} GB`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)} MB`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} KB`;
  return `${n} B`;
}

const CONTENTS: Record<string, string> = { store: "Store", files: "files", storage: "storage", mail: "mail" };
const contentsWords = (c: string[]) => c.map((part, i) => (i === 0 ? t(CONTENTS[part] ?? part) : t(CONTENTS[part] ?? part).toLowerCase())).join(", ");

export function BackupsView({ onSignedOut }: { onSignedOut: () => void }) {
  const read = useLoad<Overview>(() => backupsApi.read(), [], onSignedOut, { live: { kinds: ["decisions"] } });
  // Systems' Backups tile links straight to a sheet.
  const [sheet, setSheet] = useState<"destination" | "key" | undefined>(() => {
    const asked = new URLSearchParams(window.location.search).get("sheet");
    return asked === "destination" || asked === "key" ? asked : undefined;
  });
  const toast = useToast();
  const data = read.data;
  // While a backup or a check runs, it's read again every few seconds until it's done.
  useEffect(() => {
    if (!data?.running) return;
    const every = window.setInterval(read.reload, 4000);
    return () => window.clearInterval(every);
  }, [data?.running, read.reload]);

  if (read.problem && !read.data) {
    return (
      <div className="not-yours" data-backups-nothing>
        <h2 className="h2">{t("Nothing here")}</h2>
        <p className="meaning">{t("This page doesn't exist, or isn't yours to see.")}</p>
      </div>
    );
  }
  if (!data) return <p className="soft small">{t("Loading…")}</p>;

  const setUp = Boolean(data.recipient) && data.started;
  const now = async (what: "backup" | "check") => {
    try {
      await backupsApi.run(what);
      toast({ text: what === "backup" ? t("Backing up now.") : t("Checking a restore now.") });
      read.reload();
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      toast({ text: describe(error) });
    }
  };
  const last = data.backups.find((b) => b.state !== "running");
  const lastDone = data.backups.find((b) => b.state === "done");

  return (
    <div className="backups" data-backups data-set-up={setUp ? "" : undefined}>
      <div className="backups-actions">
        {setUp ? (
          <Button icon={<IconHistory size={16} aria-hidden="true" />} onClick={() => now("backup")} disabled={data.running} data-back-up-now>
            {data.running ? t("Running…") : t("Back up now")}
          </Button>
        ) : null}
        <Button variant={setUp ? "primary" : "secondary"} icon={<IconPlus size={16} aria-hidden="true" />} onClick={() => setSheet("destination")} data-add-destination>
          {t("Add destination")}
        </Button>
        {!setUp ? (
          <Button variant="primary" icon={<IconLock size={16} aria-hidden="true" />} onClick={() => setSheet("key")} data-set-up-backups>
            {t("Set up backups")}
          </Button>
        ) : null}
      </div>

      <div className="backups-sum">
        <section className="card backups-tile" aria-label={t("Last backup")}>
          <div className="figure-label">{t("Last backup")}</div>
          <div className={`figure-value${last?.state === "failed" ? " bad" : ""}`}>{last ? formatStamp(last.started_at) : t("None yet")}</div>
          <div className="meta">{last ? (last.state === "failed" ? t("Failed") : `${bytes(last.size)} · ${t("{n} of {of}", { n: last.sent_to, of: last.sent_of })}`) : setUp ? t("Tonight") : t("Not set up")}</div>
        </section>
        <section className="card backups-tile" aria-label={t("Last restore check")}>
          <div className="figure-label">{t("Last restore check")}</div>
          {data.last_check ? (
            <>
              <div className={`figure-value ${data.last_check.ok ? "ok" : "bad"}`}>{formatStamp(data.last_check.at)}</div>
              <div className="meta">
                {data.last_check.ok
                  ? t("{n} tables, rows match", { n: data.last_check.tables ?? 0 })
                  : t("{matched} of {tables} tables match", { matched: data.last_check.matched ?? 0, tables: data.last_check.tables ?? 0 })}
              </div>
            </>
          ) : (
            <>
              <div className="figure-value">{t("None yet")}</div>
              <div className="meta">{lastDone ? <button type="button" className="link-button" onClick={() => now("check")} data-check-now>{t("Check one now")}</button> : t("After the first backup")}</div>
            </>
          )}
        </section>
        <section className="card backups-tile" aria-label={t("Next")}>
          <div className="figure-label">{t("Next")}</div>
          <div className="figure-value">{data.next ? formatStamp(data.next.backup) : t("Not set up")}</div>
          <div className="meta">{data.next ? t("Check on {when}", { when: formatStamp(data.next.check) }) : t("Add a destination and a recovery key")}</div>
        </section>
      </div>

      <section className="section">
        <div className="section-head">
          <h2 className="h2">{t("Backups")}</h2>
          <span className="grow" />
          <span className="meta">{t("{daily} daily · {weekly} weekly · {monthly} monthly", data.keep)}</span>
        </div>
        <div className="card backups-card">
          {data.backups.length === 0 ? (
            <p className="soft small">{t("No backups yet.")}</p>
          ) : (
            <table className="table small">
              <thead>
                <tr>
                  <th>{t("When")}</th>
                  <th className="hide-narrow">{t("Contents")}</th>
                  <th className="end num">{t("Size")}</th>
                  <th>{t("Sent to")}</th>
                  <th>{t("Restore check")}</th>
                </tr>
              </thead>
              <tbody>
                {data.backups.map((b) => (
                  <tr key={b.id} data-backup={b.id} data-state={b.state}>
                    <td>{formatStamp(b.started_at)}</td>
                    <td className="hide-narrow">{contentsWords(b.contents)}</td>
                    <td className="end num">{bytes(b.size)}</td>
                    <td>
                      {b.state === "running" ? (
                        <span className="meta">{t("Running…")}</span>
                      ) : b.state === "failed" && b.sent_of === 0 ? (
                        <>
                          <span className="bad">{t("Failed")}</span>
                          {b.problem ? <div className="meta" data-said>{b.problem}</div> : null}
                        </>
                      ) : b.sent_to < b.sent_of ? (
                        <>
                          <span className="bad">{t("{n} of {of}", { n: b.sent_to, of: b.sent_of })}</span>
                          {b.not_sent.map((n) => (
                            <div key={n.source} className="meta" data-said>{n.said}</div>
                          ))}
                        </>
                      ) : (
                        t("{n} of {of}", { n: b.sent_to, of: b.sent_of })
                      )}
                    </td>
                    <td><CheckCell check={b.check} /></td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      </section>

      <section className="section">
        <div className="section-head">
          <h2 className="h2">{t("Destinations")}</h2>
        </div>
        {data.destinations.length === 0 ? (
          <p className="soft small">{t("No destinations yet.")}</p>
        ) : (
          <div className="backups-sum">
            {data.destinations.map((d) => (
              <section key={d.source} className="card backups-tile" data-destination={d.source} aria-label={d.label}>
                <div className="head-row">
                  <IconServer size={16} aria-hidden="true" />
                  <h3 className="h3">{d.label}</h3>
                </div>
                <div className="meta">{d.kind === "here" ? t("Run by Sepia") : d.line}{d.pinned ? ` · ${t("pinned")}` : ""}</div>
                <div className="small">
                  {d.last_error ? <span className="bad" data-said>{d.last_error}</span> : d.last_ok_at ? <>{t("Last")} <span className="ok">{formatStamp(d.last_ok_at)}</span></> : <span className="soft">{d.active ? t("Not used yet") : t("Checked, not added")}</span>}
                </div>
                {d.used ? <div className="meta">{t("{size} used", { size: bytes(d.used) })}</div> : null}
                {d.kind === "here" ? <div className="meta">{t("Lost with this server")}</div> : null}
              </section>
            ))}
          </div>
        )}
      </section>

      {sheet === "destination" ? (
        <DestinationSheet
          storage={data.storage_here}
          onClose={() => setSheet(undefined)}
          onAdded={() => {
            read.reload();
            setSheet(data.recipient ? undefined : "key");
          }}
          onSignedOut={onSignedOut}
        />
      ) : null}
      {sheet === "key" ? <KeySheet data={data} onClose={() => setSheet(undefined)} onDestination={() => setSheet("destination")} onDone={() => { setSheet(undefined); read.reload(); }} onSignedOut={onSignedOut} /> : null}
    </div>
  );
}

function CheckCell({ check }: { check: Check }) {
  if (!check) return <span className="meta">—</span>;
  if (check.ok === null) return <span className="meta">{t("Checking…")}</span>;
  if (check.ok) return <span className="ok">{t("Rows match")}</span>;
  return (
    <>
      <span className="bad">{t("Failed")}</span>
      {!check.dismissed ? <> · <Link href="/decisions?kind=backup">{t("In Decisions")}</Link></> : null}
    </>
  );
}

/** A side sheet, as Connect's: its head, a close button, and Escape closes it. */
export function Sheet({ eyebrow, title, onClose, children, label }: { eyebrow: string; title: string; onClose: () => void; children: ReactNode; label: string }) {
  return (
    <Drawer className="backups-sheet" eyebrow={eyebrow} title={title} label={label} dataSheet={label} onClose={onClose}>
      {children}
    </Drawer>
  );
}

/** Each step of a check, ticked, crossed with its fix, or still to come. */
export function Steps({ steps, labels, running }: { steps?: CheckStep[]; labels: string[]; running?: boolean }) {
  if (!steps && !running) return null;
  const done = steps ?? [];
  const failedAt = done.findIndex((s) => !s.ok);
  return (
    <div className="backups-probe" aria-live="polite" data-steps>
      {labels.map((label, i) => {
        const step = done[i];
        if (step && step.ok) {
          return (
            <div key={label} className="check-line ok" data-step-ok>
              <IconCheck size={16} aria-hidden="true" />
              {t(step.label)}
            </div>
          );
        }
        if (step && !step.ok) {
          return (
            <div key={label}>
              <div className="check-line bad" data-step-failed>
                <IconX size={16} aria-hidden="true" />
                {t(step.label)}
              </div>
              {step.fix ? <p className="backups-fix" data-said>{step.fix}</p> : null}
            </div>
          );
        }
        return (
          <div key={label} className="check-line pending">
            <IconCircleDot size={16} aria-hidden="true" />
            {t(label)}
            {running && failedAt < 0 && i === done.length ? "…" : ""}
          </div>
        );
      })}
    </div>
  );
}

const PROBE = ["Reach the address", "Sign in", "Write a test file", "Read it back", "Delete it"];
type Where = "here" | "cloud" | "nas";
const PROVIDERS: { value: string; label: string; address: string }[] = [
  { value: "aws", label: "Amazon S3", address: "https://s3.eu-central-1.amazonaws.com" },
  { value: "r2", label: "Cloudflare R2", address: "https://<account>.r2.cloudflarestorage.com" },
  { value: "b2", label: "Backblaze B2", address: "https://s3.eu-central-003.backblazeb2.com" },
  { value: "other", label: "Another S3-compatible bucket", address: "https://" },
];

function DestinationSheet({ storage, onClose, onAdded, onSignedOut }: { storage?: Overview["storage_here"]; onClose: () => void; onAdded: () => void; onSignedOut: () => void }) {
  const [where, setWhere] = useState<Where>("nas");
  const [how, setHow] = useState<"sftp" | "storagebox" | "webdav">("sftp");
  const [provider, setProvider] = useState("aws");
  const [login, setLogin] = useState<Record<string, string>>({});
  const [label, setLabel] = useState("");
  const [steps, setSteps] = useState<CheckStep[]>();
  const [source, setSource] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const set = (name: string) => (value: string) => {
    setLogin((l) => ({ ...l, [name]: value }));
    setSteps(undefined);
    setSource(undefined);
  };
  const field = (name: string, text: string, opts: { secret?: boolean; placeholder?: string; optional?: boolean } = {}) => (
    <Field key={name} label={t(text)}>
      <TextInput value={login[name] ?? ""} onChange={(e) => set(name)(e.target.value)} type={opts.secret ? "password" : "text"} placeholder={opts.placeholder} spellCheck={false} autoComplete="off" data-field={name} />
    </Field>
  );
  const kind = where === "cloud" ? "s3" : how;
  const run = async (call: () => Promise<{ ok?: boolean; steps?: CheckStep[]; source?: string; message?: string; fix?: string }>, after?: (r: { source?: string }) => void) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const result = await call();
      if (result.steps) setSteps(result.steps);
      if (result.ok) {
        setSource(result.source);
        // What was typed isn't kept on the page once it's sealed.
        setLogin({});
        after?.(result);
      } else if (!result.steps) setProblem([result.message, result.fix].filter(Boolean).join(" "));
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const check = () => {
    const sent: Record<string, unknown> = { ...login };
    if (sent.port) sent.port = Number(sent.port);
    run(() => backupsApi.destinations({ do: "check", kind, label: label || undefined, login: sent }));
  };
  const add = () => run(() => backupsApi.destinations({ do: "add", source }), onAdded);
  const here = () => run(() => backupsApi.destinations({ do: "here" }), onAdded);
  const storageOn = storage?.state === "running";

  return (
    <Sheet eyebrow={t("Backups")} title={t("Add destination")} onClose={onClose} label={t("Add destination")}>
      <div className="backups-kinds">
        <Segmented
          aria-label={t("Where")}
          value={where}
          onChange={(w) => {
            setWhere(w as Where);
            setSteps(undefined);
            setSource(undefined);
            setLogin({});
          }}
          options={[
            { value: "here", label: t("This server") },
            { value: "cloud", label: t("Cloud bucket") },
            { value: "nas", label: t("NAS or server") },
          ]}
        />
      </div>
      {where === "here" ? (
        <div className="backups-form">
          {storageOn ? (
            <p className="meta">{t("Lost with this server")}</p>
          ) : (
            <div className="signal info">
              {t("Storage on this server is off.")}
              <span className="grow" />
              <Link href="/build/systems/storage">{t("Turn on")}</Link>
            </div>
          )}
        </div>
      ) : where === "cloud" ? (
        <div className="backups-form">
          <Field label={t("Provider")}>
            <Select value={provider} onChange={(v) => setProvider(v)} options={PROVIDERS.map((p) => ({ value: p.value, label: t(p.label) }))} />
          </Field>
          {field("address", "Address", { placeholder: PROVIDERS.find((p) => p.value === provider)?.address })}
          {field("bucket", "Bucket")}
          {field("region", "Region", { placeholder: "eu-central-1" })}
          {field("prefix", "Folder", { placeholder: "sepia" })}
          {field("key", "Access key ID")}
          {field("secret", "Secret key", { secret: true })}
          <Field label={t("Name")}><TextInput value={label} onChange={(e) => setLabel(e.target.value)} placeholder={t("Such as Offsite bucket")} autoComplete="off" /></Field>
          <p className="meta">{t("Sealed on Check. Never shown again.")}</p>
        </div>
      ) : (
        <div className="backups-form">
          <Field label={t("How")}>
            <Select
              value={how}
              onChange={(v) => setHow(v as typeof how)}
              options={[
                { value: "sftp", label: "SFTP" },
                { value: "storagebox", label: t("Hetzner Storage Box") },
                { value: "webdav", label: "WebDAV" },
              ]}
            />
          </Field>
          {how === "webdav" ? (
            field("address", "Address", { placeholder: "https://nas.example.com/remote.php/dav/files/sepia" })
          ) : (
            <>
              <div className="backups-two">
                {field("host", "Address", { placeholder: how === "storagebox" ? "u123456.your-storagebox.de" : "100.101.7.12" })}
                {field("port", "Port", { placeholder: how === "storagebox" ? "23" : "22" })}
              </div>
              <p className="backups-pin">
                <IconLock size={14} aria-hidden="true" /> {t("A private address is pinned.")}
              </p>
              {field("prefix", "Folder", { placeholder: "/volume1/sepia-backups" })}
              {field("host_key", "Host key", { placeholder: "SHA256:…" })}
            </>
          )}
          {field("user", "User")}
          {field("password", "Password", { secret: true })}
          <Field label={t("Name")}><TextInput value={label} onChange={(e) => setLabel(e.target.value)} placeholder={t("Such as Synology NAS, office")} autoComplete="off" /></Field>
          <p className="meta">{t("Sealed on Check. Never shown again.")}</p>
        </div>
      )}
      {where !== "here" ? <Steps steps={steps} labels={PROBE} running={busy} /> : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="backups-foot">
        <Button onClick={onClose}>{t("Cancel")}</Button>
        <span className="grow" />
        {where === "here" ? (
          <Button variant="primary" onClick={here} disabled={!storageOn || busy} data-add>{t("Add")}</Button>
        ) : (
          <>
            <Button onClick={check} disabled={busy} data-check>{t("Check")}</Button>
            <Button variant="primary" onClick={add} disabled={!source || busy} data-add>{t("Add")}</Button>
          </>
        )}
      </div>
    </Sheet>
  );
}

// --- The recovery key ----------------------------------------------------------------------------------------------

const BECH32 = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";

function polymod(values: number[]): number {
  const G = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
  let chk = 1;
  for (const v of values) {
    const top = chk >>> 25;
    chk = ((chk & 0x1ffffff) << 5) ^ v;
    for (let i = 0; i < 5; i++) if ((top >>> i) & 1) chk ^= G[i];
  }
  return chk >>> 0;
}

/** Bytes in bech32, as age writes its keys: `age1…` for a public key, `age-secret-key-1…` for a private one. */
export function bech32(hrp: string, bytes: Uint8Array): string {
  const words: number[] = [];
  let acc = 0;
  let bits = 0;
  for (const b of bytes) {
    acc = (acc << 8) | b;
    bits += 8;
    while (bits >= 5) {
      bits -= 5;
      words.push((acc >>> bits) & 31);
    }
    acc &= (1 << bits) - 1;
  }
  if (bits > 0) words.push((acc << (5 - bits)) & 31);
  const expanded = [...[...hrp].map((c) => c.charCodeAt(0) >> 5), 0, ...[...hrp].map((c) => c.charCodeAt(0) & 31)];
  const mod = polymod([...expanded, ...words, 0, 0, 0, 0, 0, 0]) ^ 1;
  const checksum = [0, 1, 2, 3, 4, 5].map((i) => (mod >>> (5 * (5 - i))) & 31);
  return `${hrp}1${[...words, ...checksum].map((w) => BECH32[w]).join("")}`;
}

function fromBase64url(text: string): Uint8Array {
  const plain = atob(text.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(text.length / 4) * 4, "="));
  return Uint8Array.from(plain, (c) => c.charCodeAt(0));
}

/** A new age X25519 key pair, made in this browser: the recipient Sepia is given, and the key file's text. */
export async function makeRecoveryKey(): Promise<{ recipient: string; file: string }> {
  const pair = (await crypto.subtle.generateKey({ name: "X25519" }, true, ["deriveBits"])) as CryptoKeyPair;
  const jwk = await crypto.subtle.exportKey("jwk", pair.privateKey);
  const recipient = bech32("age", fromBase64url(jwk.x!));
  const identity = bech32("age-secret-key-", fromBase64url(jwk.d!)).toUpperCase();
  const file = `# Sepia's recovery key: the only key that opens its backups. Keep it off Sepia's server.\n# created: ${new Date().toISOString()}\n# public key: ${recipient}\n${identity}\n`;
  return { recipient, file };
}

function KeySheet({ data, onClose, onDestination, onDone, onSignedOut }: { data: Overview; onClose: () => void; onDestination: () => void; onDone: () => void; onSignedOut: () => void }) {
  const destination = data.destinations.find((d) => d.active);
  const [made, setMade] = useState<{ recipient: string; name: string }>();
  const file = useRef<string | undefined>(undefined);
  const [downloaded, setDownloaded] = useState(false);
  const [stored, setStored] = useState(false);
  const [keyDone, setKeyDone] = useState(Boolean(data.recipient));
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const toast = useToast();
  const name = `sepia-recovery-key-${new Date().toISOString().slice(0, 10)}.txt`;

  const download = async () => {
    setProblem(undefined);
    try {
      const key = made ? { recipient: made.recipient, file: file.current! } : await makeRecoveryKey();
      file.current = key.file;
      setMade({ recipient: key.recipient, name });
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([key.file], { type: "text/plain" }));
      link.download = name;
      link.click();
      URL.revokeObjectURL(link.href);
      setDownloaded(true);
    } catch {
      setProblem(t("This browser can't make the key. Use a current Chrome, Edge, Firefox or Safari."));
    }
  };
  const call = async (step: () => Promise<{ ok?: boolean; message?: string; fix?: string }>, after: () => void) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const result = await step();
      if (result.ok !== false) after();
      else setProblem([result.message, result.fix].filter(Boolean).join(" "));
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const keep = () =>
    call(
      () => backupsApi.setKey(made!.recipient),
      () => {
        // The private half leaves the page once Sepia has the public half.
        file.current = undefined;
        setKeyDone(true);
      },
    );
  const start = () => call(() => backupsApi.settings({ start: true }), () => { toast({ text: t("Backups started.") }); onDone(); });
  const hour = String(data.hour).padStart(2, "0");

  return (
    <Sheet eyebrow={t("Backups")} title={t("Set up backups")} onClose={onClose} label={t("Set up backups")}>
      <ol className="setup-steps">
        <li className={`stp ${destination ? "done" : "now"}`}>
          <span className="stp-n">{destination ? <IconCheck size={14} aria-hidden="true" /> : "1"}</span>
          <div className="stp-body">
            <h3 className="stp-title">{t("Where")}</h3>
            {destination ? (
              <p className="meta">{destination.label} · {t("checked")}</p>
            ) : (
              <div className="backups-foot"><span className="grow" /><Button variant="primary" onClick={onDestination}>{t("Add destination")}</Button></div>
            )}
          </div>
        </li>
        <li className={`stp ${keyDone ? "done" : destination ? "now" : "later"}`}>
          <span className="stp-n">{keyDone ? <IconCheck size={14} aria-hidden="true" /> : "2"}</span>
          <div className="stp-body">
            <h3 className="stp-title">{t("Recovery key")}</h3>
            {keyDone ? (
              <p className="meta">{t("Stored off this server")}</p>
            ) : destination ? (
              <>
                <p className="small soft">{t("The only key that opens your backups. Sepia doesn't keep it.")}</p>
                <div className="backups-keyfile">
                  <IconLock size={16} aria-hidden="true" />
                  <span className="mono grow">{name}</span>
                  {downloaded ? <span className="meta">{t("Downloaded")}</span> : <Button icon={<IconDownload size={16} aria-hidden="true" />} onClick={download} data-download-key>{t("Download")}</Button>}
                </div>
                <div className="backups-gap" data-key-stored><Checkbox label={t("Stored off this server")} checked={stored} onChange={setStored} disabled={!downloaded} /></div>
                <div className="backups-foot"><span className="grow" /><Button variant="primary" onClick={keep} disabled={!downloaded || !stored || busy} data-key-continue>{t("Continue")}</Button></div>
              </>
            ) : null}
          </div>
        </li>
        <li className={`stp ${keyDone && destination ? "now" : "later"}`}>
          <span className="stp-n">3</span>
          <div className="stp-body">
            <h3 className="stp-title">{t("When")}</h3>
            {keyDone && destination ? (
              <>
                <p className="small soft">{t("Nightly at {hour}:00 · restore check on Sundays", { hour })}</p>
                <div className="backups-foot"><span className="grow" /><Button variant="primary" onClick={start} disabled={busy} data-start-backups>{t("Start backups")}</Button></div>
              </>
            ) : null}
          </div>
        </li>
      </ol>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
    </Sheet>
  );
}

// --- In Decisions ---------------------------------------------------------------------------------------------------

type CheckView = {
  id: number;
  ok: boolean | null;
  finished_at?: string | null;
  tables?: number | null;
  matched?: number | null;
  mismatched: { table: string; backed_up: number; restored: number | null }[];
  steps: CheckStep[];
  problem?: string | null;
  backup: string;
  size?: number | null;
  sent_to: number;
  sent_of: number;
  dismissed: boolean;
  newer_ok?: string | null;
};

/** How far a table came back from what the backup counted, in words. */
function shortWords(m: CheckView["mismatched"][number]): string {
  if (m.restored === null) return t("{table} didn't come back", { table: m.table });
  const by = m.backed_up - m.restored;
  return by > 0 ? t("{table} is {n} rows short", { table: m.table, n: by }) : t("{table} has {n} rows more", { table: m.table, n: -by });
}

/** A backup's restore check that failed, or a backup that reached nowhere, as Decisions shows it, for whoever may
 * manage sources: counts and steps only, never a row's values. */
export function BackupDecision({ choice, eyebrow, onChanged, onSignedOut }: { choice: { key: string; title?: unknown; since: string; opens: { backup_check?: number; backup_run?: number }; problem?: string | null }; eyebrow: ReactNode; onChanged: () => void; onSignedOut: () => void }) {
  const id = choice.opens.backup_check;
  const read = useLoad<CheckView | undefined>(() => (id !== undefined ? backupsApi.check(id) : Promise.resolve(undefined)), [id], onSignedOut);
  const [log, setLog] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const act = async (step: () => Promise<unknown>, said: string) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await step();
      toast({ text: t(said) });
      onChanged();
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const check = read.data;
  return (
    <div className="detail-inner" data-backup-decision={id ?? choice.opens.backup_run}>
      <div className="eyebrow">{eyebrow}</div>
      <h1 className="h1">{typeof choice.title === "string" ? t(choice.title) : t("Restore check failed")}</h1>
      {id === undefined ? (
        <>
          {choice.problem ? <p className="small mt-2" data-said>{choice.problem}</p> : null}
          <div className="backups-foot">
            <span className="grow" />
            <Button variant="primary" onClick={() => act(() => backupsApi.run("backup"), "Backing up now.")} disabled={busy}>{t("Back up now")}</Button>
          </div>
        </>
      ) : !check ? (
        <p className="soft small">{read.problem ?? t("Loading…")}</p>
      ) : (
        <>
          <p className="small mt-2">
            {check.tables ? t("Backup of {when}: {matched} of {tables} tables match.", { when: formatStamp(check.backup.replace(/^(\d{4})(\d\d)(\d\d)T(\d\d)(\d\d)(\d\d)Z$/, "$1-$2-$3T$4:$5:$6Z")), matched: check.matched ?? 0, tables: check.tables }) : null}{" "}
            {check.mismatched.map((m) => shortWords(m)).join(" · ")}
            {check.problem && !check.mismatched.length ? <span data-said>{check.problem}</span> : null}
          </p>
          <dl className="pairs backups-gap">
            {check.mismatched.length ? (
              <>
                <dt>{t("Likely why")}</dt>
                <dd>{t("Written while the backup ran")}</dd>
              </>
            ) : null}
            <dt>{t("Newer backups")}</dt>
            <dd>{check.newer_ok ? <span className="ok">{t("A newer one matches")}</span> : t("None checked since")}</dd>
            <dt>{t("Backup")}</dt>
            <dd>{bytes(check.size)} · {t("{n} of {of}", { n: check.sent_to, of: check.sent_of })}</dd>
          </dl>
          {log ? <Steps steps={check.steps} labels={check.steps.map((s) => s.label)} /> : null}
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
          <div className="backups-foot">
            <Button onClick={() => setLog((l) => !l)} data-open-log>{log ? t("Hide log") : t("Open log")}</Button>
            <span className="grow" />
            <Button onClick={() => act(() => backupsApi.dismiss(check.id), "Dismissed.")} disabled={busy} data-dismiss>{t("Dismiss")}</Button>
            <Button variant="primary" onClick={() => act(() => backupsApi.run("check"), "Checking a restore now.")} disabled={busy} data-check-again>{t("Check again")}</Button>
          </div>
        </>
      )}
    </div>
  );
}
