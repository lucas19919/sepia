// Setup's apps and systems: the apps to start with, from the store, and the systems Sepia runs itself, as Build's
// Systems offers them. Nothing goes live here: Building installs and turns on what was picked, through Build's calls.

import { useEffect, useRef, useState } from "react";
import { IconCloud, IconHistory, IconMail } from "@tabler/icons-react";
import { manager } from "../api";
import { useLoad } from "../load";
import { appIcon } from "../apps";
import { t } from "../i18n";
import { Button, Field, TextInput } from "../ui";
import { sourceKindLabel } from "./Apps";
import { type Plan, type StoreApp, appName, Foot, Head, Problem, Tile } from "./SetupFrame";
import { Loading } from "../components/Loading";

export type Service = { kind: string; reachable: boolean };

/** Apps in the order they install: an app after the ones it needs. */
function inOrder(apps: StoreApp[]): StoreApp[] {
  const ordered: StoreApp[] = [];
  const visit = (a: StoreApp, seen: Set<string>) => {
    if (ordered.includes(a) || seen.has(a.app)) return;
    seen.add(a.app);
    for (const need of a.needs ?? []) {
      const needed = apps.find((x) => x.app === need);
      if (needed) visit(needed, seen);
    }
    ordered.push(a);
  };
  for (const a of apps) visit(a, new Set());
  return ordered;
}

/** Any apps, and any of Backups, the mail server and storage Sepia runs. An app needs the apps it names, so
 * ticking one ticks those too, and one that reads a system waits until that system is connected. */
export function AppsStep({ services, plan, onPlan, onBack, onFinish, onSignedOut }: { services?: Service[]; plan: Plan; onPlan: (plan: Plan) => void; onBack: () => void; onFinish: () => void; onSignedOut: () => void }) {
  const store = useLoad<{ apps: StoreApp[]; problem?: string }>(() => manager.apps() as Promise<{ apps: StoreApp[]; problem?: string }>, [], onSignedOut);
  const all = (store.data?.apps ?? []).filter((a) => !a.problem && !a.problems?.length);
  const offered = all.filter((a) => a.app !== "backups");
  const backups = all.find((a) => a.app === "backups" && !a.installed);
  const service = (kind: string) => services?.find((s) => s.kind === kind);
  const [apps, setApps] = useState<Set<string>>(() => new Set(plan.apps.map((a) => a.app)));
  const [backup, setBackup] = useState(plan.backups);
  const [mail, setMail] = useState(plan.mail !== undefined);
  const [domain, setDomain] = useState(plan.mail ?? "");
  const [storage, setStorage] = useState(plan.storage);
  // The app that reads a system just signed in to, such as Stripe's, starts ticked once the store is read.
  const seeded = useRef(false);
  useEffect(() => {
    if (seeded.current || !store.data) return;
    seeded.current = true;
    const reading = all.filter((a) => !a.installed && plan.connected.some((c) => c.app === a.app));
    if (reading.length) setApps((now) => new Set([...now, ...reading.flatMap((a) => [a.app, ...(a.needs ?? [])])]));
    // Once, when the store is first read.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [store.data]);

  // Ticking an app ticks the apps it needs; unticking one unticks the apps that need it.
  const flip = (id: string) =>
    setApps((now) => {
      const next = new Set(now);
      if (next.has(id)) {
        const drop = (x: string) => {
          next.delete(x);
          for (const a of offered) if (next.has(a.app) && a.needs?.includes(x)) drop(a.app);
        };
        drop(id);
      } else {
        const add = (x: string) => {
          next.add(x);
          for (const need of offered.find((a) => a.app === x)?.needs ?? []) if (!next.has(need) && offered.some((a) => a.app === need && !a.installed)) add(need);
        };
        add(id);
      }
      return next;
    });

  const blocked = (a: StoreApp) => !a.installed && Boolean(a.needs_source) && !a.source_ready;
  const line = (a: StoreApp) => {
    if (a.installed) return t("Installed");
    if (blocked(a)) return t("Needs {what}", { what: sourceKindLabel(a.needs_source!) });
    return a.summary ?? undefined;
  };
  const chosen = offered.filter((a) => apps.has(a.app) && !a.installed && !blocked(a));
  const missing = mail && !/^[a-z0-9-]+(\.[a-z0-9-]+)+$/i.test(domain.trim());
  const finish = () => {
    onPlan({ ...plan, apps: inOrder(chosen), backups: Boolean(backups) && backup, mail: mail ? domain.trim().toLowerCase() : undefined, storage });
    onFinish();
  };
  const skip = () => {
    onPlan({ ...plan, apps: [], backups: false, mail: undefined, storage: false });
    onFinish();
  };
  const run = (kind: string) => service(kind) !== undefined;
  const runsHere = (kind: string) => service(kind)?.reachable ?? false;

  return (
    <>
      <Head title={t("Apps and systems")} />
      {store.problem || store.data?.problem ? <Problem text={store.problem ?? store.data?.problem} /> : null}
      <div className="stack-2">
        <p className="meta">{t("Apps")}</p>
        {!store.data && !store.problem ? <Loading as="tiles" n={6} /> : null}
        <div className="wizard-tiles" role="group" aria-label={t("Apps")}>
          {offered.map((a, i) => {
            const Icon = appIcon(a.icon);
            return (
              <Tile
                key={a.app}
                index={i}
                data={`app:${a.app}`}
                on={Boolean(a.installed) || apps.has(a.app)}
                disabled={Boolean(a.installed) || blocked(a)}
                name={appName(a)}
                line={line(a)}
                title={a.summary ?? undefined}
                icon={<Icon size={20} aria-hidden="true" />}
                onClick={() => flip(a.app)}
              />
            );
          })}
        </div>
      </div>
      {backups || run("stalwart") || run("garage") ? (
        <div className="stack-2">
          <p className="meta">{t("Systems Sepia sets up for you")}</p>
          <div className="wizard-tiles" role="group" aria-label={t("Systems Sepia sets up for you")}>
            {backups ? <Tile data="system:backups" on={backup} name={t("Backups")} line={t("Nightly, encrypted and checked")} icon={<IconHistory size={20} aria-hidden="true" />} onClick={() => setBackup(!backup)} /> : null}
            {run("stalwart") ? (
              <Tile data="system:mail" on={mail} disabled={!runsHere("stalwart")} name={t("Mail & Calendar")} line={runsHere("stalwart") ? t("Mailboxes and calendars") : t("Not on this server")} icon={<IconMail size={20} aria-hidden="true" />} onClick={() => setMail(!mail)} />
            ) : null}
            {run("garage") ? (
              <Tile data="system:storage" on={storage} disabled={!runsHere("garage")} name={t("Cloud storage")} line={runsHere("garage") ? t("Files for Drive and Backups") : t("Not on this server")} icon={<IconCloud size={20} aria-hidden="true" />} onClick={() => setStorage(!storage)} />
            ) : null}
          </div>
        </div>
      ) : null}
      {mail ? (
        <div className="card wizard-panel">
          <Field label={t("Your domain")} hint={t("Mail is sent and received at it, such as firm.example.")}>
            <TextInput autoFocus spellCheck={false} value={domain} onChange={(e) => setDomain(e.target.value)} />
          </Field>
        </div>
      ) : null}
      <Foot onBack={onBack} onSkip={skip}>
        <Button variant="primary" disabled={missing} onClick={chosen.length || backup || mail || storage ? finish : skip} data-go="">{t("Continue")}</Button>
      </Foot>
    </>
  );
}
