// The side sheet a page draws itself, such as erasing a person's data: its title, what's in it, and Close.

import type { HTMLAttributes, ReactNode } from "react";
import { SheetHead } from "./SheetHead";
import { useSheetKeys } from "./sheetkeys";

export function Drawer({ onClose, title, what, label, className, children, ...rest }: Omit<HTMLAttributes<HTMLElement>, "title"> & { onClose: () => void; title: ReactNode; what?: ReactNode; label: string; children: ReactNode }) {
  const panel = useSheetKeys(onClose);
  return (
    <aside ref={panel} className={`sheet ${className ?? ""}`} aria-label={label} {...rest}>
      <SheetHead title={title} sub={what} onClose={onClose} />
      <div>{children}</div>
    </aside>
  );
}
