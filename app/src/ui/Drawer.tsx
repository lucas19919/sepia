// The side sheet a page draws itself, such as erasing a person's data: its title, what's in it, and Close.

import type { HTMLAttributes, ReactNode } from "react";
import { IconX } from "@tabler/icons-react";
import { t } from "../i18n";
import { Button } from "./Button";
import { useSheetKeys } from "./sheetkeys";

export function Drawer({ onClose, title, what, label, className, children, ...rest }: Omit<HTMLAttributes<HTMLElement>, "title"> & { onClose: () => void; title: ReactNode; what?: ReactNode; label: string; children: ReactNode }) {
  const panel = useSheetKeys(onClose);
  return (
    <aside ref={panel} className={`sheet ${className ?? ""}`} aria-label={label} {...rest}>
      <div className="sheet-head">
        <h2>{title}</h2>
        <Button variant="ghost" icon={<IconX size={16} aria-hidden="true" />} label={t("Close")} onClick={onClose} />
      </div>
      {what ? <p className="sheet-what">{what}</p> : null}
      <div className="sheet-body">{children}</div>
    </aside>
  );
}
