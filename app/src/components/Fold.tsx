// A heading that opens and closes what stands under it, with how many that is: Explore's types without a record.

import { IconChevronDown } from "@tabler/icons-react";
import { formatNumber } from "../format";

export type Fold = { open: boolean; count: number; onToggle: () => void };

export function FoldButton({ name, fold }: { name: string; fold: Fold }) {
  return (
    <button type="button" className="fold" aria-expanded={fold.open} onClick={fold.onToggle}>
      {name}<small>{formatNumber(fold.count)}</small><IconChevronDown size={14} aria-hidden="true" />
    </button>
  );
}
