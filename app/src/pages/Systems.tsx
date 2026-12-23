// Build -> Systems: the standard systems Sepia runs beside itself for a firm that has none, as tiles. Mail &
// Calendar (Stalwart) opens its own page, with the setup and the server's health; Cloud storage (Garage) and Backups
// (Restic and age) open a sheet. Each tile says how the system is, what it gives and the one thing to do. The kinds
// come from the provisioners' list (crates/engine/src/managed), so a kind Sepia learns to run shows here on its own;
// the ones still to come are marked so. Only for whoever may manage sources: everyone else is refused every read here.

import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { IconBrain, IconCloud, IconCpu, IconDatabase, IconHistory, IconMail, IconServer, IconX } from "@tabler/icons-react";
import { backupsApi, mailServer, managed, SignedOut, type CheckStep, type Me } from "../api";
import { describe, useLoad } from "../load";
import { Link, navigate } from "../router";
import { formatStamp } from "../format";
import { useApps } from "../apps";
import { BuildShell, isRestricted, Restricted } from "../components/BuildTabs";
import { FilingSection } from "../components/Filing";
import { DockedSheet, DockFull } from "../components/Dock";
import { Button, Field, TextInput, useToast } from "../ui";
import { k, t } from "../i18n";
import { bytes, Steps } from "./Backups";

const HOME = "/build/systems";

type Resource = { name: string; state: string; capability: string; settings: { gigabytes?: number }; details: Record<string, unknown>; healthy?: boolean; now?: { used?: number; space?: number }; problem?: { message?: string; fix?: string } };
type Service = { kind: string; name: string; meets: string[]; reachable: boolean; resources: Resource[] };
type Managed = { services: Service[] };
type MailState = { on: boolean; reachable?: boolean; problem?: { message: string } | null; domain?: string };
type BackupsState = {
  recipient?: string | null;
  started: boolean;
  backups: { state: "running" | "done" | "failed"; started_at: string; size?: number | null }[];
  last_check?: { ok: boolean | null; at: string } | null;
  destinations: { source: string; label: string; last_error?: string | null }[];
};

/** How a system is: running, needing a look, turned off with what it holds kept, not there yet, or still to come. */
type State = "running" | "attention" | "off" | "none" | "soon";
const STATE_WORD: Record<State, string> = { running: k("Running"), attention: k("Needs attention"), off: k("Off"), none: k("Not installed"), soon: k("Coming soon") };
// Each state as the system's dot and word: running is well, attention needs a person, and what's still to come has no dot.
const STATE_KIND: Record<State, string> = { running: "kind ok", attention: "kind decide", off: "kind", none: "kind", soon: "kind bare" };

/** What each kind Sepia runs is called on its tile, what it gives, and where its tile leads. */
const KNOWN: Record<string, { id: string; name: string; gives: string; icon: ReactNode }> = {
  stalwart: { id: "mail", name: k("Mail & Calendar"), gives: k("Mailboxes and calendars"), icon: <IconMail size={18} aria-hidden="true" /> },
  garage: { id: "storage", name: k("Cloud storage"), gives: k("Files for Drive and Backups"), icon: <IconCloud size={18} aria-hidden="true" /> },
};

/** Systems Sepia will run later, until a provisioner for them is there. */
const LATER = [
  { id: "compute", name: k("Compute server"), gives: k("Scripts and jobs"), icon: <IconCpu size={18} aria-hidden="true" /> },
  { id: "ai", name: k("Local AI server"), gives: k("Models on your own hardware"), icon: <IconBrain size={18} aria-hidden="true" /> },
];

function mailState(mail?: MailState): State | undefined {
  if (!mail) return undefined;
  if (!mail.on) return "none";
  return mail.reachable && !mail.problem ? "running" : "attention";
}

/** Storage's state, from the `files` resource Sepia makes in Garage. */
function storageState(service?: Service): State | undefined {
  if (!service) return undefined;
  const files = service.resources.find((r) => r.name === "files");
  if (!files) return "none";
  if (files.state === "suspended") return "off";
  return files.healthy === false || files.problem ? "attention" : "running";
}

/** Backups' state: set up once it has a recovery key and has started, and needing a look when the last backup or its
 * check failed, or a destination stopped answering. */
function backupsState(b?: BackupsState): State | undefined {
  if (!b) return undefined;
  if (!b.recipient || !b.started) return "none";
  const last = b.backups.find((x) => x.state !== "running");
  const wrong = last?.state === "failed" || b.last_check?.ok === false || b.destinations.some((d) => d.last_error);
  return wrong ? "attention" : "running";
}

/** A service the provisioners list that this screen doesn't know yet: running when every resource in it answers. */
function serviceState(service: Service): State {
  const live = service.resources.filter((r) => r.state === "running");
  if (!live.length) return service.resources.length ? "off" : "none";
  return live.every((r) => r.healthy !== false) ? "running" : "attention";
}

type Refused = { restricted: true };

/** A read that says so when this person may not see Sepia's systems, rather than failing. */
function guarded<T>(read: () => Promise<unknown>): () => Promise<T | Refused> {
  return () =>
    (read() as Promise<T>).catch((error) => {
      if (isRestricted(error)) return { restricted: true as const };
      throw error;
    });
}

const allowed = <T,>(data: T | Refused | undefined): T | undefined => (data && typeof data === "object" && "restricted" in data ? undefined : (data as T | undefined));

export function SystemsPage({ me, onSignedOut, sheet }: { me: Me; onSignedOut: () => void; sheet?: string }) {
  void me;
  // Three reads, each refused to whoever may not manage sources. The services' own can take a while, as it asks each
  // service whether it answers, so the tiles show at once and storage says it's checking until it's back.
  const read = useLoad<Managed | Refused>(guarded<Managed>(managed.read), [], onSignedOut);
  const mail = useLoad<MailState | Refused>(guarded<MailState>(mailServer.status), [], onSignedOut);
  const backups = useLoad<BackupsState | Refused>(guarded<BackupsState>(backupsApi.read), [], onSignedOut);
  const services = allowed(read.data);
  const mailData = allowed(mail.data);
  const backupsData = allowed(backups.data);
  if ([read.data, mail.data, backups.data].some((d) => d && "restricted" in d)) return <Restricted needs="data" />;
  const open = Boolean(services || mailData || backupsData);

  const service = (kind: string) => services?.services.find((s) => s.kind === kind);
  const others = (services?.services ?? []).filter((s) => !KNOWN[s.kind]);
  const reload = () => {
    read.reload();
    mail.reload();
    backups.reload();
  };
  const tile = (kind: string, state: State | undefined) => <SystemTile key={kind} id={KNOWN[kind].id} icon={KNOWN[kind].icon} name={t(KNOWN[kind].name)} gives={t(KNOWN[kind].gives)} state={state} />;

  return (
    <BuildShell at="systems" loaded={open || Boolean(read.problem || mail.problem || backups.problem)}>
      {read.problem ? <p className="problem mb-4" role="alert">{read.problem}</p> : null}
      {open ? (
        <div className="sys-tiles" aria-label={t("Systems")}>
          {tile("stalwart", mail.problem ? "attention" : mailState(mailData))}
          {tile("garage", read.problem ? "attention" : storageState(service("garage")))}
          <SystemTile id="backups" icon={<IconHistory size={18} aria-hidden="true" />} name={t("Backups")} gives={t("Nightly, encrypted and checked")} state={backups.problem ? "attention" : backupsState(backupsData)} />
          {others.map((s) => (
            <SystemTile key={s.kind} id={s.kind} icon={<IconServer size={18} aria-hidden="true" />} name={s.name} gives={s.meets.join(", ")} state={serviceState(s)} />
          ))}
          {LATER.filter((later) => !services?.services.some((s) => s.kind === later.id)).map((later) => (
            <SystemTile key={later.id} id={later.id} icon={later.icon} name={t(later.name)} gives={t(later.gives)} state="soon" />
          ))}
        </div>
      ) : null}
      {/* Where files put on a record, and documents Sepia makes, are filed in the connected file store. */}
      <FilingSection onSignedOut={onSignedOut} />
      {open && sheet === "storage" ? <StorageSheet loaded={Boolean(services)} problem={read.problem} service={service("garage")} onChanged={reload} onSignedOut={onSignedOut} /> : null}
      {open && sheet === "backups" ? <BackupsSheet data={backupsData} problem={backups.problem} /> : null}
    </BuildShell>
  );
}

function SystemTile({ id, icon, name, gives, state }: { id: string; icon: ReactNode; name: string; gives: string; state?: State }) {
  const opens = state !== "soon" && (id === "mail" || id === "storage" || id === "backups");
  const action = state === "none" ? t("Install") : state === "off" ? t("Turn on") : t("Manage");
  const body = (
    <>
      <span className="glyph">{icon}</span>
      <span className="x-tile-text">
        <span className="bento-name">{name}</span>
        <span className="small muted">{gives}</span>
      </span>
      <span className="sys-foot">
        {state ? <span className={`${STATE_KIND[state]} sys-state`} data-state={state}>{t(STATE_WORD[state])}</span> : <span className="kind sys-state">{t("Checking…")}</span>}
        {opens && state ? <span className="sys-action">{action}</span> : null}
      </span>
    </>
  );
  if (!opens) {
    return (
      <div className="bento-tile x-tile sys-tile quiet" data-system={id} data-state={state}>
        {body}
      </div>
    );
  }
  return (
    <button type="button" className="bento-tile x-tile sys-tile" data-system={id} data-state={state} aria-label={`${name}: ${action}`} onClick={() => navigate(`${HOME}/${id}`)}>
      {body}
    </button>
  );
}

/** A tile's sheet: its title, what it is, and close. Escape closes it. */
function Sheet({ title, what, icon, children, foot }: { title: string; what?: ReactNode; icon: ReactNode; children: ReactNode; foot?: ReactNode }) {
  const panel = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    panel.current?.querySelector<HTMLElement>("input, button.primary")?.focus({ preventScroll: true });
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !document.querySelector("[role=menu], .ui-dialog")) navigate(HOME);
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, []);
  return (
    <DockedSheet ref={panel} className="sheet connect-sheet x-sheet sys-sheet" aria-label={title} data-system-sheet>
      <div className="sheet-head">
        <span className="glyph">{icon}</span>
        <h2>{title}</h2>
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Close")} onClick={() => navigate(HOME)} />
      </div>
      {what ? <p className="sheet-what">{what}</p> : null}
      <div className="x-body stack-4">{children}</div>
      {foot ? <div className="x-foot">{foot}</div> : null}
    </DockedSheet>
  );
}

/** Cloud storage Sepia runs on this server (Garage): turned on with the space it may use, then Drive and Backups can use
 * it. Turned off, its files are kept. */
function StorageSheet({ loaded, problem: unread, service, onChanged, onSignedOut }: { loaded: boolean; problem?: string; service?: Service; onChanged: () => void; onSignedOut: () => void }) {
  const [gb, setGb] = useState("100");
  const [busy, setBusy] = useState(false);
  const [steps, setSteps] = useState<CheckStep[]>();
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const files = service?.resources.find((r) => r.name === "files");
  const act = async (step: () => Promise<{ ok?: boolean; message?: string; fix?: string }>, done: string) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const result = await step();
      if (result.ok) toast({ text: t(done) });
      else setProblem([result.message, result.fix].filter(Boolean).join(" "));
      onChanged();
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const turnOn = async () => {
    setSteps([]);
    await act(() => managed.turnOn("garage", { name: "files", capability: "blob_store", settings: { gigabytes: Number(gb) } }), "Running.");
    const probed = (await managed.probe("garage", "files").catch(() => undefined)) as { steps?: CheckStep[] } | undefined;
    setSteps(probed?.steps);
  };
  const running = files?.state === "running";
  const icon = <IconCloud size={16} aria-hidden="true" />;

  if (!loaded) {
    return (
      <Sheet title={t("Cloud storage")} icon={icon}>
        {unread ? <p className="problem" role="alert">{unread}</p> : <p className="soft small">{t("Checking…")}</p>}
      </Sheet>
    );
  }
  if (running) {
    return (
      <Sheet
        title={t("Cloud storage")}
        icon={icon}
        foot={
          <>
            <Button onClick={() => act(() => managed.change("garage", { name: "files", do: "suspend" }), "Off. Its files are kept.")} disabled={busy} data-storage-off>{t("Turn off")}</Button>
            <span className="grow" />
            <Button onClick={() => navigate(HOME)}>{t("Done")}</Button>
          </>
        }
      >
        <div className={`signal${files?.healthy === false ? "" : " info"}`} data-storage-running>{files?.healthy === false ? t("Not answering") : t("Running")}</div>
        <dl className="pairs">
          <dt>{t("Used")}</dt>
          <dd>{t("{used} of {space}", { used: bytes(files?.now?.used ?? 0), space: bytes(files?.now?.space ?? (files?.settings.gigabytes ?? 100) * 1e9) })}</dd>
          <dt>{t("Gives")}</dt>
          <dd>{t("File storage")}</dd>
        </dl>
        <div className="btn-row">
          <Link className="btn" href="/apps?install=drive">{t("Use for Drive")}</Link>
          <Link className="btn" href="/apps/backups">{t("Add to Backups")}</Link>
        </div>
        {problem ? <p className="problem" role="alert" data-said>{problem}</p> : null}
      </Sheet>
    );
  }
  return (
    <Sheet
      title={t("Cloud storage")}
      icon={icon}
      foot={
        <>
          <Button onClick={() => navigate(HOME)}>{t("Cancel")}</Button>
          <span className="grow" />
          <Button variant="primary" icon={<IconDatabase size={16} aria-hidden="true" />} onClick={turnOn} disabled={busy || !(Number(gb) > 0)} data-storage-on>{t("Turn on")}</Button>
        </>
      }
    >
      <Field label={t("Use up to, in GB")}><TextInput value={gb} onChange={(e) => setGb(e.target.value)} inputMode="numeric" data-field="gigabytes" /></Field>
      {files?.state === "suspended" ? <p className="meta">{t("Off. Its files are kept.")}</p> : null}
      <Steps steps={steps} labels={["Starting", "Sealing Sepia's account", "Checking"]} running={busy} />
      {problem ? <p className="problem" role="alert" data-said>{problem}</p> : null}
    </Sheet>
  );
}

/** Backups' health: the last backup, the last restore checked and each destination, with the way to its destinations and
 * its recovery key in the Backups app, or to installing that app. */
function BackupsSheet({ data, problem }: { data?: BackupsState; problem?: string }) {
  const apps = useApps();
  const installed = apps?.some((a) => a.app === "backups");
  const state = problem ? "attention" : backupsState(data);
  const last = data?.backups.find((b) => b.state !== "running");
  const icon = <IconHistory size={16} aria-hidden="true" />;
  const open = (sheet?: string) => (installed ? `/apps/backups${sheet ? `?sheet=${sheet}` : ""}` : "/build/apps/backups");
  return (
    <Sheet
      title={t("Backups")}
      icon={icon}
      foot={
        <>
          <span className="grow" />
          {installed ? <Link className="btn primary" href={open()}>{t("Open {name}", { name: t("Backups") })}</Link> : <Link className="btn primary" href={open()} data-install-backups>{t("Install {name}", { name: t("Backups") })}</Link>}
        </>
      }
    >
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {!data && !problem ? <p className="soft small">{t("Loading…")}</p> : null}
      {data && state ? <div className={`signal${state === "attention" ? "" : " info"}`} data-backups-state={state}>{t(STATE_WORD[state])}</div> : null}
      {data ? (
        <dl className="pairs" data-backups-health>
          <dt>{t("Last backup")}</dt>
          <dd>{last ? (last.state === "failed" ? <span className="bad">{t("Failed")}</span> : `${formatStamp(last.started_at)} · ${bytes(last.size)}`) : t("None yet")}</dd>
          <dt>{t("Last restore check")}</dt>
          <dd>{data.last_check ? <span className={data.last_check.ok ? "ok" : "bad"}>{formatStamp(data.last_check.at)}</span> : t("None yet")}</dd>
          <dt>{t("Destinations")}</dt>
          <dd>
            {data.destinations.length ? (
              data.destinations.map((d) => (
                <div key={d.source} data-destination={d.source}>
                  {d.label}
                  {d.last_error ? <span className="bad"> · {t("Not answering")}</span> : null}
                </div>
              ))
            ) : (
              t("None yet")
            )}
          </dd>
          <dt>{t("Recovery key")}</dt>
          <dd>{data.recipient ? t("Stored off this server") : t("Not set up")}</dd>
        </dl>
      ) : null}
      {data && installed ? (
        <div className="btn-row">
          <Link className="btn" href={open("destination")} data-backups-destinations>{t("Add destination")}</Link>
          {!data.recipient ? <Link className="btn" href={open("key")} data-backups-key>{t("Set up backups")}</Link> : null}
        </div>
      ) : null}
    </Sheet>
  );
}
