// Packs: groups of the store's apps that a kind of firm starts with, offered in Build's Apps beside the apps
// themselves. A pack is only a suggestion of which apps go together. Installing it installs each of its apps the way
// installing that app alone does, one reviewed change each, in the order their needs allow. For now they're kept here,
// next to the screen; they belong in the store, beside the apps they name.

import { k } from "./i18n";
import type { StoreApp } from "./apps";

export type Pack = { id: string; name: string; summary: string; icon: string; apps: string[] };

export const PACKS: Pack[] = [
  { id: "web_agency", name: k("Web agency"), summary: k("Win clients, build and run their sites, and bill for the work."), icon: "world", apps: ["crm", "projects", "web_delivery", "billing", "email"] },
  { id: "construction", name: k("Construction"), summary: k("Customers and their jobs, with the documents for each, quoted and invoiced."), icon: "briefcase", apps: ["crm", "projects", "drive", "billing"] },
  { id: "consulting", name: k("Consulting"), summary: k("Clients, engagements and the hours billed for them."), icon: "address_book", apps: ["crm", "projects", "billing", "email"] },
  { id: "subscriptions", name: k("Subscription business"), summary: k("Customers on plans, billed every period, and the mail around them."), icon: "report_money", apps: ["crm", "subscriptions", "billing", "email"] },
  { id: "office", name: k("Small office"), summary: k("The basics: contacts, the mailbox and shared files."), icon: "folder", apps: ["crm", "email", "drive"] },
];

/** A pack's apps as the store has them, in an order their needs allow: each comes after every app it needs. Any the
 * store doesn't have are left out. */
export function packApps(pack: Pack, store: StoreApp[]): StoreApp[] {
  const found = pack.apps.map((id) => store.find((a) => a.app === id)).filter((a): a is StoreApp => Boolean(a));
  const placed: StoreApp[] = [];
  const place = (app: StoreApp, seen: Set<string>) => {
    if (placed.includes(app) || seen.has(app.app)) return;
    seen.add(app.app);
    for (const need of app.needs ?? []) {
      const first = found.find((a) => a.app === need);
      if (first) place(first, seen);
    }
    placed.push(app);
  };
  for (const app of found) place(app, new Set());
  return placed;
}

/** The first of a pack's apps not installed yet whose needs are all installed: the one to install next. */
export function nextInPack(apps: StoreApp[], store: StoreApp[]): StoreApp | undefined {
  const isIn = (id: string) => store.some((a) => a.app === id && a.installed);
  return apps.find((a) => !a.installed && !a.in_review && (a.needs ?? []).every(isIn));
}
