// The head of everything that opens beside a page: a sheet, a dialog, the copilot. What it is, its name, what can be
// done with it, and Close, on the same line as the page's own title.

import type { ReactNode } from "react";
import { IconX } from "@tabler/icons-react";
import { t } from "../i18n";
import { Button } from "./Button";

export function SheetHead({ mark, title, sub, children, onClose }: { mark?: ReactNode; title: ReactNode; sub?: ReactNode; children?: ReactNode; onClose: () => void }) {
  return (
    <div className="sheet-head">
      {mark}
      <div className="grow min-w-0">
        <h2>{title}</h2>
        {sub ? <p className="meta">{sub}</p> : null}
      </div>
      {children}
      <Button variant="ghost" icon={<IconX size={16} aria-hidden="true" />} label={t("Close")} onClick={onClose} />
    </div>
  );
}
