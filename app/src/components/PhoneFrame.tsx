// The frame on a phone, with the page as a card on it. On top, one dark bar: the way back from a page inside a space, the
// space's name, which slides the card down off its sections, then search, Ask and the account. Along the bottom, the
// first four spaces in the person's order as icons, and More, a sheet with every place as a tile.

import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { IconBook, IconChevronDown, IconChevronLeft, IconLogout, IconMenu2, IconSettings, IconSparkles, IconUser, type Icon } from "@tabler/icons-react";
import type { Me } from "../api";
import { closeCopilot, toggleCopilot, usePanel } from "../copilot";
import { t } from "../i18n";
import { personInitials } from "../people";
import { closePhoneSheet, togglePhoneSheet, usePhoneColumn, usePhoneFrame } from "../phone";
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

export function PhoneTop({ me, title, mark, working, search }: { me: Me; title: string; mark: ReactNode; working: ReactNode; search: ReactNode }) {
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
        <button type="button" className="phone-btn bare" aria-label={t("Back")} onClick={back}>
          <IconChevronLeft className="icon" aria-hidden="true" />
        </button>
      ) : (
        <span className="phone-mark">{mark}</span>
      )}
      {column ? (
        <button type="button" className="phone-title" aria-expanded={open === "sections"} onClick={() => togglePhoneSheet("sections")}>
          <span className="truncate">{title}</span>
          <IconChevronDown className="icon" aria-hidden="true" />
        </button>
      ) : (
        <span className="phone-title"><span className="truncate">{title}</span></span>
      )}
      <span className="phone-end">
        {working}
        {search}
        <button type="button" className="phone-btn" aria-label={t("Ask")} aria-pressed={panel.open} onClick={() => { closePhoneSheet(); toggleCopilot(); }}>
          <IconSparkles className="icon" aria-hidden="true" />
        </button>
        <button type="button" className="phone-btn" aria-label={t("Your account")} aria-expanded={open === "account"} onClick={() => togglePhoneSheet("account")}>
          <span aria-hidden="true">{personInitials(me.name ?? me.id)}</span>
        </button>
      </span>
    </header>
  );
}

/** What's on the frame behind the page's card. Opened, the card slides down by its height, and back at a tap on it, on a
 * place that's there, or on Escape. `tall`, the card goes all the way down and stays there, however much there is. */
export function PhoneDrawer({ id, label, tall, children }: { id: "search" | "sections" | "account"; label: string; tall?: boolean; children: ReactNode }) {
  const { open } = usePhoneFrame();
  const box = useRef<HTMLElement>(null);
  const [app, setApp] = useState<HTMLElement | null>(null);
  const on = open === id;
  useLayoutEffect(() => setApp(document.querySelector<HTMLElement>(".app.phone")), []);
  useLayoutEffect(() => {
    if (!on || !app) return;
    const card = app.querySelector(".main");
    const height = () => app.style.setProperty("--drop", `${box.current?.offsetHeight ?? 0}px`);
    const back = (event: Event) => {
      event.preventDefault();
      event.stopPropagation();
      closePhoneSheet();
    };
    const key = (event: KeyboardEvent) => event.key === "Escape" && closePhoneSheet();
    height();
    const grown = new ResizeObserver(height);
    if (box.current) grown.observe(box.current);
    card?.addEventListener("click", back, true);
    window.addEventListener("keydown", key);
    return () => {
      app.style.removeProperty("--drop");
      grown.disconnect();
      card?.removeEventListener("click", back, true);
      window.removeEventListener("keydown", key);
    };
  }, [on, app]);
  if (!app) return null;
  return createPortal(
    <nav ref={box} className="phone-drawer phone-nav" aria-label={label} data-open={on ? "" : undefined} data-tall={tall ? "" : undefined} onClick={(event) => event.target instanceof Element && event.target.closest("a") && leave()}>
      {children}
    </nav>,
    app,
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
  // The highlight is one pill that goes where the open space's icon is.
  const at = open === "more" ? bar.length : bar.findIndex((i) => i.on);
  const lit = at >= 0 ? at : atSettings || path === "/guide" || rest.some((i) => i.on) ? bar.length : undefined;
  const places = [
    ...items,
    ...(me.may_manage ? [{ id: "settings", label: t("Settings"), href: "/settings?tab=firm", Glyph: IconSettings, on: atSettings }] : []),
    { id: "guide", label: t("Guide"), href: "/guide", Glyph: IconBook, on: path === "/guide" },
  ];
  return (
    <nav className="phone-tabs" aria-label={t("Spaces")}>
      {lit !== undefined ? <span className="phone-lit" style={{ ["--at" as string]: lit, ["--of" as string]: bar.length + 1 }} aria-hidden="true" /> : null}
      {bar.map(({ id, label, href, Glyph, on, waiting }) => (
        <Link key={id} href={href} className="phone-tab" data-rail={id} onClick={leave} aria-label={waiting ? t("{space}, {n} waiting", { space: label, n: waiting }) : label} aria-current={on ? "page" : undefined}>
          <Glyph className="icon" aria-hidden="true" />
          {waiting ? <span className="phone-tab-count num" aria-hidden="true">{waiting > 99 ? "99+" : waiting}</span> : null}
        </Link>
      ))}
      <button type="button" className="phone-tab" aria-label={t("More")} aria-haspopup="dialog" aria-expanded={open === "more"} onClick={() => togglePhoneSheet("more")}>
        <IconMenu2 className="icon" aria-hidden="true" />
      </button>
      <BottomSheet open={open === "more"} onOpenChange={(on) => !on && closePhoneSheet()} label={t("More")}>
        <div className="phone-tiles">
          {places.map(({ id, label, href, Glyph, on }) => (
            <Link key={id} href={href} className="phone-tile" aria-current={on ? "page" : undefined} onClick={leave}>
              <Glyph className="icon" aria-hidden="true" />
              <span className="truncate">{label}</span>
            </Link>
          ))}
        </div>
      </BottomSheet>
      <PhoneDrawer id="account" label={t("Your account")}>
        <Link href="/settings?tab=me" className="subnav-item">
          <IconUser size={20} aria-hidden="true" />
          <span className="subnav-label">{me.name ?? t("Your account")}</span>
        </Link>
        <button type="button" className="subnav-item" onClick={() => { closePhoneSheet(); onSignOut(); }}>
          <IconLogout size={20} aria-hidden="true" />
          <span className="subnav-label">{t("Sign out")}</span>
        </button>
      </PhoneDrawer>
    </nav>
  );
}

/** A space's sections on a phone: its column's rows, which the top bar's title slides the card down off. */
export function PhoneSections({ title, children }: { title: string; children: ReactNode }) {
  usePhoneColumn(title);
  return <PhoneDrawer id="sections" label={title}>{children}</PhoneDrawer>;
}
