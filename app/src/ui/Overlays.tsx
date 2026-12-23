// Things that open over the page: a menu of actions, a popover with a small form, a dialog, a tooltip.

import { t } from "../i18n";
import * as RadixDialog from "@radix-ui/react-dialog";
import * as RadixMenu from "@radix-ui/react-dropdown-menu";
import * as RadixPopover from "@radix-ui/react-popover";
import * as RadixTooltip from "@radix-ui/react-tooltip";
import { IconX } from "@tabler/icons-react";
import type { ReactNode } from "react";

export type MenuItem = { label: ReactNode; icon?: ReactNode; onSelect: () => void; danger?: boolean; disabled?: boolean; hint?: ReactNode } | "divider";

export function Menu({ trigger, items, align = "end", side = "bottom", label }: { trigger: ReactNode; items: MenuItem[]; align?: "start" | "end"; side?: "top" | "right" | "bottom" | "left"; label?: string }) {
  return (
    <RadixMenu.Root modal={false}>
      <RadixMenu.Trigger asChild>{trigger}</RadixMenu.Trigger>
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

export function Popover({ trigger, children, open, onOpenChange, align = "start", width }: {
  trigger: ReactNode;
  children: ReactNode;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  align?: "start" | "center" | "end";
  width?: number;
}) {
  return (
    <RadixPopover.Root open={open} onOpenChange={onOpenChange}>
      <RadixPopover.Trigger asChild>{trigger}</RadixPopover.Trigger>
      <RadixPopover.Portal>
        <RadixPopover.Content className="ui-popover ui-panel" align={align} sideOffset={6} collisionPadding={8} style={width ? { width } : undefined}>
          {children}
        </RadixPopover.Content>
      </RadixPopover.Portal>
    </RadixPopover.Root>
  );
}

export function Dialog({ open, onOpenChange, title, description, children, footer, wide, dataSheet, className }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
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
        <RadixDialog.Content className={`ui-dialog${wide ? " wide" : ""}${className ? ` ${className}` : ""}`} data-sheet={dataSheet} aria-describedby={description ? undefined : undefined}>
          <div className="ui-dialog-head">
            <RadixDialog.Title className="ui-dialog-title">{title}</RadixDialog.Title>
            <RadixDialog.Close className="btn ghost square" aria-label={t("Close")}>
              <IconX size={16} />
            </RadixDialog.Close>
          </div>
          {description ? <RadixDialog.Description className="ui-dialog-description">{description}</RadixDialog.Description> : null}
          <div className="ui-dialog-body">{children}</div>
          {footer ? <div className="ui-dialog-foot">{footer}</div> : null}
        </RadixDialog.Content>
      </RadixDialog.Portal>
    </RadixDialog.Root>
  );
}

export const TooltipProvider = RadixTooltip.Provider;

export function Tooltip({ text, children, side = "top" }: { text: ReactNode; children: ReactNode; side?: "top" | "right" | "bottom" | "left" }) {
  return (
    <RadixTooltip.Root>
      <RadixTooltip.Trigger asChild>{children}</RadixTooltip.Trigger>
      <RadixTooltip.Portal>
        <RadixTooltip.Content className="ui-tooltip" side={side} sideOffset={6}>
          {text}
        </RadixTooltip.Content>
      </RadixTooltip.Portal>
    </RadixTooltip.Root>
  );
}
