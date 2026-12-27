// The frame on a phone. On top, one bar: the way back from a page inside a space, the space's name, which opens its
// sections, then search and Ask. Along the bottom, the first four spaces in the person's order, and More, a sheet with
// the installed apps, Settings and the account.

import { useEffect, type ReactNode } from "react";
import { IconBook, IconChevronDown, IconChevronLeft, IconDots, IconLogout, IconSearch, IconSettings, IconSparkles, type Icon } from "@tabler/icons-react";
import type { Me } from "../api";
import { closeCopilot, openPalette, toggleCopilot, usePanel } from "../copilot";
import { t } from "../i18n";
import { personInitials } from "../people";
import { closePhoneSheet, openPhoneSheet, usePhoneColumn, usePhoneFrame } from "../phone";
import { Link, navigate, usePath, useSearch } from "../router";
import { tabBack, useTabs } from "../tabs";
import { BottomSheet } from "../ui";

/** The page a page is inside of, for the way back when the tab came straight to it: a type's list from one of its
 * records, a space from anything deeper in it. A space's own sections are a tap on its name away, so they have none. */
function parentOf(path: string): string | undefined {
  const parts = path.split("/").filter(Boolean);
  const [space, section] = parts;
  if (parts.length < 2) return undefined;
  if (space === "explore") return `/${parts.slice(0, parts.length > 3 ? 3 : parts.length === 3 ? 2 : 1).join("/")}`;
  if (space === "decisions") return section === "work" || section === "decided" ? undefined : "/decisions";
  if (space === "build" && parts.length > 2) return `/build/${section}`;
  return undefined;
}

export function PhoneTop({ title, home, mark, working, search }: { title: string; home: boolean; mark: ReactNode; working: ReactNode; search: ReactNode }) {
  const path = usePath();
  const { column, open } = usePhoneFrame();
  const { tabs, active } = useTabs();
  const panel = usePanel();
  const parent = parentOf(path);
  const back = () => {
    // Back to where the person was, or, straight from a link, to the page this one is inside of.
    if (tabs.find((tab) => tab.id === active)?.back.length) tabBack();
    else if (parent) navigate(parent);
  };
  return (
    <header className="phone-top">
      {parent ? (
        <button type="button" className="phone-btn" aria-label={t("Back")} onClick={back}>
          <IconChevronLeft className="icon" aria-hidden="true" />
        </button>
      ) : null}
      {home ? <span className="phone-mark">{mark}</span> : null}
      {column ? (
        <button type="button" className="phone-title" aria-haspopup="dialog" aria-expanded={open === "sections"} onClick={() => openPhoneSheet("sections")}>
          <span className="truncate">{title}</span>
          <IconChevronDown className="icon" aria-hidden="true" />
        </button>
      ) : (
        <span className="phone-title"><span className="truncate">{title}</span></span>
      )}
      <span className="phone-end">
        {working}
        {search}
        <button type="button" className={`phone-btn${panel.open ? " on" : ""}`} aria-label={t("Ask")} aria-pressed={panel.open} onClick={toggleCopilot}>
          <IconSparkles className="icon" aria-hidden="true" />
        </button>
      </span>
    </header>
  );
}

type PhoneItem = { id: string; label: string; href: string; Glyph: Icon; on: boolean; waiting?: number };

/** Going somewhere from the frame shows it, so nothing stays open over it. */
function leave() {
  closePhoneSheet();
  closeCopilot();
}

/** How many of the person's spaces and apps the bar itself holds. */
const ON_THE_BAR = 4;

export function PhoneTabs({ me, items, atSettings, onSignOut }: { me: Me; items: PhoneItem[]; atSettings: boolean; onSignOut: () => void }) {
  const { open } = usePhoneFrame();
  const path = usePath();
  const search = useSearch().toString();
  // Whatever a sheet led to, it's in the way once the page is there.
  useEffect(() => {
    closePhoneSheet();
  }, [path, search]);
  const bar = items.slice(0, ON_THE_BAR);
  const rest = items.slice(ON_THE_BAR);
  const tab = ({ id, label, href, Glyph, on, waiting }: PhoneItem) => (
    <Link key={id} href={href} className="phone-tab" data-rail={id} onClick={leave} aria-label={waiting ? t("{space}, {n} waiting", { space: label, n: waiting }) : label} aria-current={on ? "page" : undefined}>
      <span className="phone-tab-icon">
        <Glyph className="icon" aria-hidden="true" />
        {waiting ? <span className="phone-tab-count num" aria-hidden="true">{waiting > 99 ? "99+" : waiting}</span> : null}
      </span>
      <span className="phone-tab-name">{label}</span>
    </Link>
  );
  return (
    <nav className="phone-tabs" aria-label={t("Spaces")}>
      {bar.map(tab)}
      <button type="button" className="phone-tab" aria-haspopup="dialog" aria-expanded={open === "more"} aria-current={atSettings || rest.some((i) => i.on) ? "page" : undefined} onClick={() => (open === "more" ? closePhoneSheet() : openPhoneSheet("more"))}>
        <span className="phone-tab-icon"><IconDots className="icon" aria-hidden="true" /></span>
        <span className="phone-tab-name">{t("More")}</span>
      </button>
      <BottomSheet open={open === "more"} onOpenChange={(on) => !on && closePhoneSheet()} label={t("More")}>
        <button type="button" className="phone-find" onClick={() => { closePhoneSheet(); openPalette(); }}>
          <IconSearch className="icon" aria-hidden="true" />
          {t("Search")}
        </button>
        {rest.length ? (
          <div className="phone-tiles">
            {rest.map(({ id, label, href, Glyph, on }) => (
              <Link key={id} href={href} className="phone-tile" aria-current={on ? "page" : undefined} onClick={leave}>
                <Glyph className="icon" aria-hidden="true" />
                <span className="truncate">{label}</span>
              </Link>
            ))}
          </div>
        ) : null}
        <div className="phone-nav">
          {me.may_manage ? (
            <Link href="/settings?tab=firm" className="subnav-item" onClick={leave}>
              <IconSettings size={20} aria-hidden="true" />
              <span className="subnav-label">{t("Settings")}</span>
            </Link>
          ) : null}
          <Link href="/guide" className="subnav-item" onClick={leave}>
            <IconBook size={20} aria-hidden="true" />
            <span className="subnav-label">{t("Guide")}</span>
          </Link>
          <Link href="/settings" className="subnav-item" onClick={leave}>
            <span className="phone-avatar" aria-hidden="true">{personInitials(me.name ?? me.id)}</span>
            <span className="subnav-label">{me.name ?? t("Your account")}</span>
          </Link>
          <button type="button" className="subnav-item" onClick={() => { closePhoneSheet(); onSignOut(); }}>
            <IconLogout size={20} aria-hidden="true" />
            <span className="subnav-label">{t("Sign out")}</span>
          </button>
        </div>
      </BottomSheet>
    </nav>
  );
}

/** A space's sections on a phone: its column's rows, in the sheet the top bar's title opens. */
export function PhoneSections({ title, children }: { title: string; children: ReactNode }) {
  usePhoneColumn(title);
  const { open } = usePhoneFrame();
  return (
    <BottomSheet open={open === "sections"} onOpenChange={(on) => !on && closePhoneSheet()} label={title}>
      <nav className="phone-nav" aria-label={title} onClick={(event) => event.target instanceof Element && event.target.closest("a") && leave()}>
        {children}
      </nav>
    </BottomSheet>
  );
}
