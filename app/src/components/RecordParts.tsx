// What the side sheet and the dossier both show of a record: that its source no longer has it or its latest update
// failed, and how much of it is withheld from the reader.

import type { ReactNode } from "react";
import { IconLock } from "@tabler/icons-react";
import { t } from "../i18n";

/** The record's state, when it's not simply current: gone from its source, or its latest update refused. */
export function RecordNotices({ state, className }: { state: { source_missing: boolean; quarantined: boolean }; className: string }) {
  return (
    <>
      {state.source_missing ? <div className={`signal ${className}`}>{t("Removed from source. Showing last known values.")}</div> : null}
      {state.quarantined ? <div className={`signal ${className}`}>{t("Latest update failed validation. Showing last valid values.")}</div> : null}
    </>
  );
}

/** A line saying what's withheld, behind a lock. */
export function Withheld({ className, children }: { className: string; children: ReactNode }) {
  return (
    <p className={`meta ${className}`}>
      <IconLock size={13} aria-hidden="true" />
      {children}
    </p>
  );
}
