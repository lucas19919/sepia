// Standardized slide-over drawer, replacing ad-hoc <aside className="sheet"> markup.

import { useEffect, useRef, type HTMLAttributes, type ReactNode } from "react";
import { IconX } from "@tabler/icons-react";
import { t } from "../i18n";
import { Button } from "./Button";

export function Drawer({
  open = true,
  onClose,
  title,
  eyebrow,
  label,
  actions,
  footer,
  wide,
  dataSheet,
  className,
  children,
  ...rest
}: Omit<HTMLAttributes<HTMLElement>, "title"> & {
  open?: boolean;
  onClose: () => void;
  title?: ReactNode;
  eyebrow?: ReactNode;
  label?: string;
  actions?: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  dataSheet?: string;
  children: ReactNode;
}) {
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!open) return;
    panel.current?.querySelector<HTMLElement>("input:not([readonly]), button.primary")?.focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !document.querySelector("[role=menu], .ui-dialog")) onClose();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;
  const ariaLabel = label ?? (typeof title === "string" ? title : typeof eyebrow === "string" ? eyebrow : t("Details"));
  return (
    <aside
      ref={panel}
      className={["sheet", wide ? "ui-drawer-wide" : "", className ?? ""].filter(Boolean).join(" ")}
      aria-label={ariaLabel}
      data-sheet={dataSheet}
      {...rest}
    >
      <div className="sheet-head">
        <div className="grow">
          {eyebrow ? <div className="eyebrow"><span className="type">{eyebrow}</span></div> : null}
          {title ? <h2 className="h2">{title}</h2> : null}
        </div>
        {actions}
        <Button variant="ghost" icon={<IconX size={16} aria-hidden="true" />} label={t("Close")} onClick={onClose} />
      </div>
      <div className="sheet-body">{children}</div>
      {footer ? <div className="sheet-foot">{footer}</div> : null}
    </aside>
  );
}
