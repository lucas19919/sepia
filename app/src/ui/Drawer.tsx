// The side sheet a page draws itself, such as erasing a person's data: its title, what's in it, and Close.

import type { HTMLAttributes, ReactNode } from "react";
import { IconX } from "@tabler/icons-react";
import { t } from "../i18n";
import { Button } from "./Button";
import { useSheetKeys } from "./sheetkeys";

export function Drawer({ onClose, title, eyebrow, label, className, children, ...rest }: Omit<HTMLAttributes<HTMLElement>, "title"> & { onClose: () => void; title: ReactNode; eyebrow?: ReactNode; label: string; children: ReactNode }) {
  const panel = useSheetKeys(onClose);
  return (
    <aside ref={panel} className={`sheet ${className ?? ""}`} aria-label={label} {...rest}>
      <div className="sheet-head">
        <div className="grow">
          {eyebrow ? <div className="eyebrow"><span className="type">{eyebrow}</span></div> : null}
          <h2 className="h2">{title}</h2>
        </div>
        <Button variant="ghost" icon={<IconX size={16} aria-hidden="true" />} label={t("Close")} onClick={onClose} />
      </div>
      <div className="sheet-body">{children}</div>
    </aside>
  );
}
