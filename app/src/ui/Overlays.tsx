// Things that open over the page: a menu of actions, a popover with a small form, a dialog, a tooltip.

import { dialogOpens } from "../beside";
import { t } from "../i18n";
import * as RadixDialog from "@radix-ui/react-dialog";
import * as RadixMenu from "@radix-ui/react-dropdown-menu";
import * as RadixPopover from "@radix-ui/react-popover";
import { IconX } from "@tabler/icons-react";
import { useState, type ReactNode } from "react";
import { usePhone } from "../phone";
import { Beside } from "./Beside";

export type MenuItem = { label: ReactNode; icon?: ReactNode; onSelect: () => void; danger?: boolean; disabled?: boolean; hint?: ReactNode } | "divider";

export function Menu({ trigger, items, align = "end", side = "bottom", label }: { trigger: ReactNode; items: MenuItem[]; align?: "start" | "end"; side?: "top" | "right" | "bottom" | "left"; label?: string }) {
  const [open, setOpen] = useState(false);
  // On a phone the list comes up under the finger, so it opens once the finger is off the button, not as it lands.
  const phone = usePhone();
  return (
    <RadixMenu.Root modal={false} open={open} onOpenChange={setOpen}>
      <RadixMenu.Trigger asChild onPointerDown={(event) => phone && event.preventDefault()} onClick={() => phone && setOpen((on) => !on)}>{trigger}</RadixMenu.Trigger>
      <RadixMenu.Portal>
        <RadixMenu.Content className="ui-popover ui-menu" side={side} align={align} sideOffset={4} collisionPadding={8} aria-label={label}>
          {items.map((item, i) =>
            item === "divider" ? (
              <RadixMenu.Separator key={i} className="ui-divider" />
            ) : (
              <RadixMenu.Item key={i} className={`ui-option${item.danger ? " danger" : ""}`} onSelect={item.onSelect} disabled={item.disabled}>
                {item.icon ? <span className="ui-option-icon">{item.icon}</span> : null}
                <span className="ui-option-text">
                  {item.label}
                  {item.hint ? <span className="ui-option-hint block">{item.hint}</span> : null}
                </span>
              </RadixMenu.Item>
            ),
          )}
        </RadixMenu.Content>
      </RadixMenu.Portal>
    </RadixMenu.Root>
  );
}

export function Popover({ trigger, children, open, onOpenChange, align = "start", width, list, fromMenu }: {
  trigger: ReactNode;
  children: ReactNode;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  align?: "start" | "center" | "end";
  width?: number;
  /** A field over a list, edge to edge, instead of a form with room around it. */
  list?: boolean;
  /** Opened from a menu, whose button is `trigger`. The menu gives that button the focus back as it closes, which isn't
   * leaving the popover. */
  fromMenu?: boolean;
}) {
  return (
    <RadixPopover.Root open={open} onOpenChange={onOpenChange}>
      {fromMenu ? <RadixPopover.Anchor asChild>{trigger}</RadixPopover.Anchor> : <RadixPopover.Trigger asChild>{trigger}</RadixPopover.Trigger>}
      <RadixPopover.Portal>
        <RadixPopover.Content className={`ui-popover ${list ? "ui-combobox" : "ui-panel"}${fromMenu ? " from-menu" : ""}`} align={align} sideOffset={6} collisionPadding={8} style={width ? { width } : undefined} onFocusOutside={fromMenu ? (event) => event.preventDefault() : undefined}>
          {children}
        </RadixPopover.Content>
      </RadixPopover.Portal>
    </RadixPopover.Root>
  );
}

/** What opens takes the keys itself, rather than its Close, unless something in it asked for them. */
function settle(event: Event) {
  event.preventDefault();
  (event.currentTarget as HTMLElement).focus();
}

export function Dialog({ open, onOpenChange, mark, title, description, children, footer, wide, dataSheet, className }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** What it's about, before its title: an app's or a system's own mark. */
  mark?: ReactNode;
  title: ReactNode;
  description?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  dataSheet?: string;
  className?: string;
}) {
  return (
    <RadixDialog.Root open={open} onOpenChange={onOpenChange}>
      <RadixDialog.Portal>
        <RadixDialog.Overlay className="ui-overlay" />
        <RadixDialog.Content className={`ui-dialog${wide ? " wide" : ""}${className ? ` ${className}` : ""}`} data-sheet={dataSheet} onOpenAutoFocus={settle} {...(description ? {} : { "aria-describedby": undefined })}>
          <Beside opens={() => dialogOpens(wide ? "wide" : "narrow")} />
          <div className="sheet-head">
            {mark}
            <div className="grow min-w-0">
              <RadixDialog.Title>{title}</RadixDialog.Title>
              {description ? <RadixDialog.Description className="meta">{description}</RadixDialog.Description> : null}
            </div>
            <RadixDialog.Close className="btn ghost square" aria-label={t("Close")}>
              <IconX size={16} />
            </RadixDialog.Close>
          </div>
          <div className="ui-dialog-body">{children}</div>
          {footer ? <div className="ui-dialog-foot">{footer}</div> : null}
        </RadixDialog.Content>
      </RadixDialog.Portal>
    </RadixDialog.Root>
  );
}
