// Build's Systems: the mail server Sepia runs for the firm. Until it's set up, five steps: the domain, the DNS
// records checked live, how mail goes out, the mailboxes, and a test. Afterwards, the server as a source with its
// health: its checks, a fix for a record that changed, and every mailbox. Turning it on, choosing how mail goes out
// and changing who reads a mailbox are a person's own here; an AI over MCP may read where it stands and check DNS.
// Built.

import { useEffect, useState, type ReactNode } from "react";
import { IconCheck, IconCopy, IconRefresh, IconServer } from "@tabler/icons-react";
import { mailServer, type MailDns, type MailRecord, type MailStatus, type MailTest } from "../api";
import { levelName } from "../format";
import { describe, useLoad } from "../load";
import { k, t } from "../i18n";
import { Link } from "../router";
import { Button, Checkbox, Field, PageHead, Section, Select, TextInput, useToast } from "../ui";
import { sizeOf } from "../components/YourMail";

const STATE_WORD: Record<MailRecord["state"], string> = { found: k("Found"), notyet: k("Not yet"), wrong: k("Wrong"), unknown: k("Checking") };
// How each state is marked: the system's dot and word, in the colour its meaning has.
const STATE_KIND: Record<MailRecord["state"], string> = { found: "kind ok", notyet: "kind decide", wrong: "kind alert", unknown: "kind" };

function CopyButton({ value, what }: { value: string; what: string }) {
  const toast = useToast();
  return (
    <Button
      variant="ghost"
      className="mail-copy"
      icon={<IconCopy size={14} aria-hidden="true" />}
      label={t("Copy {what}", { what })}
      onClick={() => void navigator.clipboard?.writeText(value).then(() => toast({ text: t("Copied.") }), () => undefined)}
    />
  );
}

function Records({ records }: { records: MailRecord[] }) {
  return (
    <div className="boxed rows">
      {records.map((r) => (
        <div key={`${r.type} ${r.name}`} className="mail-rec" data-record={r.type} data-state={r.state}>
          <span className="mail-rec-type">{r.type}</span>
          <span className="mail-rec-main">
            <span className="mail-mono">{r.name}</span>
            <span className="mail-mono soft">{r.value}</span>
            {r.why ? <span className="meta">{r.why}</span> : null}
            {r.fix && r.state !== "found" ? <span className="mail-rec-fix">{r.fix}</span> : null}
          </span>
          <span className="mail-rec-end">
            <span className={STATE_KIND[r.state]}>{t(STATE_WORD[r.state])}</span>
            <CopyButton value={r.value} what={t("the value")} />
          </span>
        </div>
      ))}
    </div>
  );
}

type StepProps = { status: MailStatus; next: () => void; reload: () => void };

function DomainStep({ status, next, reload }: StepProps) {
  const [domain, setDomain] = useState(status.domain ?? "");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const turnOn = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      if (!status.on) await mailServer.turnOn(domain.trim());
      reload();
      next();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <Field label={t("Domain")}>
        <TextInput value={domain} onChange={(e) => setDomain(e.target.value)} placeholder="firm.example" disabled={status.on} data-mail-domain="" />
      </Field>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <Button variant="primary" className="wide" disabled={busy || !domain.trim()} onClick={() => void turnOn()}>{t("Next")}</Button>
    </>
  );
}

function DnsStep({ next, dns, recheck, checking }: StepProps & { dns?: MailDns; recheck: () => void; checking: boolean }) {
  const all = !!dns && dns.found === dns.of;
  return (
    <>
      <p className="setup-line">{t("Set these at your DNS host.")}</p>
      {dns ? <Records records={dns.records} /> : <p className="meta">{t("Checking…")}</p>}
      <div className="btn-row">
        <Button icon={<IconRefresh size={14} aria-hidden="true" />} disabled={checking} onClick={recheck}>{t("Check again")}</Button>
        <span className="grow" />
        {dns ? <span className="meta" data-dns-found="">{t("{found} of {of} found", { found: dns.found, of: dns.of })}</span> : null}
      </div>
      <Button variant="primary" className="wide" disabled={!all} onClick={next}>{t("Next")}</Button>
      {all ? null : <p className="setup-line"><button type="button" className="link" onClick={next}>{t("Check later")}</button></p>}
    </>
  );
}

function SendingStep({ status, next, reload, dns }: StepProps & { dns?: MailDns }) {
  const blocked = dns?.port25 === "blocked";
  const suggested = dns?.suggest ?? "relay";
  const [way, setWay] = useState<"direct" | "relay">(status.sending === "relay" || blocked || suggested === "relay" ? "relay" : "direct");
  const [relay, setRelay] = useState(status.relay?.id ?? status.relays[0]?.id ?? "postmark");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const sealed = status.relay?.id === relay && status.relay.key === "sealed";
  const save = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await mailServer.sending(way === "relay" ? relay : null, way === "relay" && key ? key : undefined);
      setKey("");
      reload();
      next();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const chosen = status.relays.find((r) => r.id === relay);
  return (
    <>
      {blocked ? <div className="signal info">{t("Port 25 is blocked here. Use a relay.")}</div> : dns ? <p className="setup-line">{dns.port25 === "open" ? t("Port 25 is open.") : null}{dns.reverse_dns ? null : ` ${t("No reverse DNS yet.")}`}</p> : null}
      <div className="boxed rows">
        <label className={`choice${blocked ? " off" : ""}`}>
          <input type="radio" name="mail-send" value="direct" checked={way === "direct"} disabled={blocked} onChange={() => setWay("direct")} />
          <span className="grow"><span>{t("Direct")}</span>{blocked ? <span className="meta">{t("Port 25 blocked")}</span> : null}</span>
        </label>
        <label className="choice">
          <input type="radio" name="mail-send" value="relay" checked={way === "relay"} onChange={() => setWay("relay")} />
          <span className="grow">
            <span>{t("Relay")}</span>
            {way === "relay" ? (
              <span className="stack-3">
                <Field label={t("Relay")}>
                  <Select value={relay} onChange={setRelay} options={status.relays.map((r) => ({ value: r.id, label: r.name }))} aria-label={t("Relay")} />
                </Field>
                <Field label={t("Key")}>
                  <TextInput type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} placeholder={sealed ? t("Sealed") : chosen?.key === "USER:PASSWORD" ? "USER:PASSWORD" : t("Sealed once")} data-relay-key="" />
                </Field>
              </span>
            ) : null}
          </span>
        </label>
      </div>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <Button variant="primary" className="wide" disabled={busy || (way === "relay" && !key && !sealed)} onClick={() => void save()}>
        {way === "relay" && key ? t("Check and seal") : t("Next")}
      </Button>
    </>
  );
}

function MailboxesStep({ status, next, reload }: StepProps) {
  const people = (status.mailboxes ?? []).filter((m) => m.kind === "personal");
  const shared = (status.mailboxes ?? []).filter((m) => m.kind === "shared");
  const [adding, setAdding] = useState(false);
  const [address, setAddress] = useState("");
  const [level, setLevel] = useState(status.levels[1] ?? status.levels[0] ?? "");
  const [roles, setRoles] = useState<string[]>([]);
  const [problem, setProblem] = useState<string>();
  const save = async (to: string, at: string, readers: string[]) => {
    setProblem(undefined);
    try {
      await mailServer.shared(to, at, readers);
      setAdding(false);
      setAddress("");
      setRoles([]);
      reload();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const roleName = (id: string) => status.roles.find((r) => r.id === id)?.name ?? id;
  const pickRoles = (chosen: string[], change: (next: string[]) => void) => (
    <span className="mail-picks">
      {status.roles.map((r) => (
        <Checkbox key={r.id} checked={chosen.includes(r.id)} label={r.name} onChange={(on) => change(on ? [...chosen, r.id] : chosen.filter((x) => x !== r.id))} />
      ))}
    </span>
  );
  return (
    <>
      <p className="caption mt-2">{t("Everyone in Access")}</p>
      <div className="boxed rows">
        {people.map((m) => (
          <div key={m.address} className="mail-who" data-mailbox={m.address}>
            <span><span>{m.address}</span><span className="meta">{m.owner}{m.state === "active" ? "" : ` · ${m.state === "suspended" ? t("Suspended") : t("Waiting")}`}</span></span>
          </div>
        ))}
        {people.length === 0 ? <p className="mail-who meta">{t("No one yet.")}</p> : null}
      </div>
      <p className="caption mt-2">{t("Shared")}</p>
      <div className="boxed rows">
        {shared.map((m) => (
          <div key={m.address} className="mail-who top" data-mailbox={m.address}>
            <span>
              <span>{m.address}</span>
              <span className="meta">{m.readers.length ? m.readers.map(roleName).join(", ") : t("Everyone cleared for it")}</span>
            </span>
            <Select size="s" value={m.level} onChange={(at) => void save(m.address, at, m.readers)} options={status.levels.map((l) => ({ value: l, label: levelName(l) }))} aria-label={t("{address}: level", { address: m.address })} />
          </div>
        ))}
        {shared.length === 0 ? <p className="mail-who meta">{t("None yet.")}</p> : null}
      </div>
      {adding ? (
        <div className="stack-3">
          <Field label={t("Address")}>
            <TextInput value={address} onChange={(e) => setAddress(e.target.value)} placeholder={`info@${status.domain ?? "firm.example"}`} autoFocus />
          </Field>
          <Field label={t("Level")}>
            <Select value={level} onChange={setLevel} options={status.levels.map((l) => ({ value: l, label: levelName(l) }))} aria-label={t("Level")} />
          </Field>
          <p className="setup-line">{t("Who reads it")}</p>
          {pickRoles(roles, setRoles)}
          <div className="btn-row">
            <Button variant="primary" disabled={!address.trim()} onClick={() => void save(address.trim(), level, roles)}>{t("Add")}</Button>
            <Button onClick={() => setAdding(false)}>{t("Cancel")}</Button>
          </div>
        </div>
      ) : (
        <p className="setup-line"><button type="button" className="link" onClick={() => setAdding(true)}>{t("Add shared mailbox")}</button></p>
      )}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <Button variant="primary" className="wide" onClick={next}>{t("Next")}</Button>
    </>
  );
}

const TEST_WORD: Record<MailTest["steps"][number]["step"], string> = { answers: k("The server answers"), dns: k("Every record found"), sending: k("Mail can go out"), mailboxes: k("Every mailbox ready") };

function TestStep({ test, run, busy }: { test?: MailTest; run: () => void; busy: boolean }) {
  return (
    <>
      <ul className="mail-ticks">
        {(test?.steps ?? (Object.keys(TEST_WORD) as MailTest["steps"][number]["step"][]).map((step) => ({ step, ok: false }))).map((s) => (
          <li key={s.step} className={s.ok ? "ok" : ""} data-test-step={s.step}>
            {s.ok ? <IconCheck size={14} aria-hidden="true" /> : <span className="mail-tick-dot" />}
            {t(TEST_WORD[s.step])}
          </li>
        ))}
      </ul>
      <Button variant={test ? undefined : "primary"} className="wide" disabled={busy} onClick={run}>{test ? t("Test again") : t("Test it now")}</Button>
    </>
  );
}

const STEPS = [k("Your domain"), k("DNS records"), k("How mail goes out"), k("Mailboxes"), k("Test")];

function Setup({ status, reload, done }: { status: MailStatus; reload: () => void; done: () => void }) {
  const [step, setStep] = useState(status.on ? 1 : 0);
  const [dns, setDns] = useState<MailDns>();
  const [checking, setChecking] = useState(false);
  const [test, setTest] = useState<MailTest>();
  const [testing, setTesting] = useState(false);
  const [problem, setProblem] = useState<string>();
  const recheck = () => {
    setChecking(true);
    mailServer.dns().then(setDns, (e) => setProblem(describe(e))).finally(() => setChecking(false));
  };
  useEffect(() => {
    if (status.on && step >= 1 && !dns) recheck();
  }, [status.on, step]);
  const run = () => {
    setTesting(true);
    mailServer.test().then(setTest, (e) => setProblem(describe(e))).finally(() => setTesting(false));
  };
  const next = () => setStep((s) => Math.min(STEPS.length - 1, s + 1));
  const result = (i: number): ReactNode => {
    if (i === 0) return status.domain;
    if (i === 1) return dns ? t("{found} of {of} found", { found: dns.found, of: dns.of }) : null;
    if (i === 2) return status.sending === "relay" ? t("{relay} · key sealed", { relay: status.relay?.name ?? "" }) : t("Direct");
    if (i === 3) {
      const all = status.mailboxes ?? [];
      return t("{personal} personal, {shared} shared", { personal: all.filter((m) => m.kind === "personal").length, shared: all.filter((m) => m.kind === "shared").length });
    }
    return null;
  };
  const props = { status, next, reload };
  const body = (i: number) =>
    i === 0 ? <DomainStep {...props} /> : i === 1 ? <DnsStep {...props} dns={dns} recheck={recheck} checking={checking} /> : i === 2 ? <SendingStep {...props} dns={dns} /> : i === 3 ? <MailboxesStep {...props} /> : <TestStep test={test} run={run} busy={testing} />;
  return (
    <section className="card mail-setup" aria-label={t("Sepia hosts your mail")} data-loaded="">
      <div className="ui-actions">
        <span className="glyph brand"><IconServer size={18} aria-hidden="true" /></span>
        <h2 className="h2">{t("Sepia hosts your mail")}</h2>
      </div>
      <div className="stack-5">
        {STEPS.map((title, i) => {
          const at = i < step ? "done" : i === step ? "now" : "later";
          return (
            <div key={title} className={`stp ${at}`} data-step={i + 1} data-at={at}>
              <span className="stp-n">{at === "done" ? <IconCheck size={14} aria-hidden="true" /> : i + 1}</span>
              <div className="stp-body">
                <p className="stp-title">{t(title)}</p>
                {at === "done" ? (
                  <p className="stp-result">{result(i)} · <button type="button" className="link" onClick={() => setStep(i)}>{t("Change")}</button></p>
                ) : at === "now" ? (
                  body(i)
                ) : null}
              </div>
            </div>
          );
        })}
      </div>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="stack-2">
        {test?.ok ? (
          <Link className="btn primary wide" href="/build/apps/email">{t("Install Email")}</Link>
        ) : (
          <Button variant="primary" className="wide" disabled>{t("Install Email")}</Button>
        )}
        <Button className="wide" onClick={done}>{t("Done for now")}</Button>
      </div>
    </section>
  );
}

function Health({ status, reload, openSetup }: { status: MailStatus; reload: () => void; openSetup: () => void }) {
  const [dns, setDns] = useState<MailDns>();
  const [test, setTest] = useState<MailTest>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const check = () => {
    setBusy(true);
    setProblem(undefined);
    Promise.all([mailServer.dns().then(setDns), mailServer.test().then(setTest)])
      .catch((e) => setProblem(describe(e)))
      .finally(() => {
        setBusy(false);
        reload();
      });
  };
  useEffect(check, []);
  const wrong = dns?.records.filter((r) => r.state !== "found") ?? [];
  const healthy = status.reachable && dns ? wrong.length === 0 && dns.blocklisted !== true : undefined;
  const checks: [string, string, boolean | undefined][] = [
    [t("DNS records"), dns ? t("{found} of {of} found", { found: dns.found, of: dns.of }) : t("Checking…"), dns ? wrong.length === 0 : undefined],
    [t("Blocklists"), dns?.blocklisted === true ? t("Listed") : dns?.blocklisted === false ? t("Not listed") : t("Couldn't be checked"), dns?.blocklisted === undefined || dns?.blocklisted === null ? undefined : !dns.blocklisted],
    [t("How mail goes out"), status.sending === "relay" ? t("{relay} answers", { relay: status.relay?.name ?? "" }) : t("Direct"), test ? test.steps.find((s) => s.step === "sending")?.ok : undefined],
    [t("Server"), status.reachable ? t("It answers") : t("Doesn't answer"), status.reachable],
  ];
  const mailboxes = status.mailboxes ?? [];
  return (
    <>
      <PageHead
        eyebrow={<><Link href="/build/systems">{t("Systems")}</Link><span>/</span><span>{t("Mail")}</span></>}
        title={t("Mail on this server")}
        actions={healthy === undefined ? null : <span className={healthy ? "kind ok" : "kind alert"} data-mail-health={healthy ? "ok" : "warn"}>{healthy ? t("Healthy") : t("Needs a fix")}</span>}
        meaning={<span className="meta">{status.domain} · Stalwart</span>}
      />
      <div className="stack-8" data-loaded="">
        {wrong.length ? (
          <section className="card ui-card-pad stack-3" aria-label={t("Needs a fix")}>
            <div className="signal">{t("A record isn't right.")}</div>
            <Records records={wrong} />
            <div className="btn-row">
              <Button icon={<IconRefresh size={14} aria-hidden="true" />} disabled={busy} onClick={check}>{t("Check again")}</Button>
            </div>
          </section>
        ) : null}
        <Section title={t("Checks")}>
          <div className="card rows">
            {checks.map(([name, said, ok]) => (
              <div key={name} className="mail-check-row">
                <span><span>{name}</span><span className="meta">{said}</span></span>
                <span className={ok === undefined ? "kind" : ok ? "kind ok" : "kind alert"}>{ok === undefined ? "—" : ok ? t("OK") : t("Wrong")}</span>
              </div>
            ))}
          </div>
          <div className="btn-row mt-4">
            <Button icon={<IconRefresh size={14} aria-hidden="true" />} disabled={busy} onClick={check}>{t("Check now")}</Button>
            <Link className="btn" href="/build/systems/mail?setup=1" onClick={openSetup}>{t("Setup")}</Link>
          </div>
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
        </Section>
        <Section title={t("Mailboxes")} actions={<span className="count">{mailboxes.length}</span>}>
          <div className="card">
            <table className="table data">
              <thead><tr><th>{t("Address")}</th><th className="hide-narrow">{t("Whose")}</th><th className="num">{t("Size")}</th></tr></thead>
              <tbody>
                {mailboxes.map((m) => (
                  <tr key={m.address} data-mailbox={m.address} data-state={m.state}>
                    <td>{m.address}</td>
                    <td className="hide-narrow soft">{m.kind === "personal" ? `${m.owner ?? ""}${m.state === "suspended" ? ` · ${t("Suspended")}` : ""}` : t("Shared · {level}", { level: m.level })}</td>
                    <td className="num">{sizeOf(m.bytes)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Section>
      </div>
    </>
  );
}

export function MailServerPage({ onSignedOut }: { onSignedOut?: () => void }) {
  const read = useLoad<MailStatus>(() => mailServer.status(), [], onSignedOut);
  // The setup stays open once it's shown, as turning the server on in its first step reloads where it stands, until
  // the person says they're done for now.
  const [inSetup, setInSetup] = useState<boolean>();
  useEffect(() => {
    if (read.data && inSetup === undefined) setInSetup(!read.data.on || new URLSearchParams(window.location.search).has("setup"));
  }, [read.data, inSetup]);
  const done = () => {
    window.history.replaceState(null, "", "/build/systems/mail");
    setInSetup(false);
    read.reload();
  };
  const head = <PageHead eyebrow={<><Link href="/build/systems">{t("Systems")}</Link><span>/</span><span>{t("Mail")}</span></>} title={t("Mail on this server")} />;
  if (read.problem) {
    return (
      <>
        {head}
        <p className="problem" role="alert">{read.problem}</p>
      </>
    );
  }
  if (!read.data || inSetup === undefined) return <p className="meta">{t("Loading…")}</p>;
  if (inSetup || !read.data.on) {
    return (
      <>
        {head}
        <Setup status={read.data} reload={read.reload} done={done} />
      </>
    );
  }
  return <Health status={read.data} reload={read.reload} openSetup={() => setInSetup(true)} />;
}
