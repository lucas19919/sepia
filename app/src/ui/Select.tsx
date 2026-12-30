// Picking one of a few known values. For a long list, or one a person would rather type into, use Combobox.

import { t } from "../i18n";
import * as Radix from "@radix-ui/react-select";
import { IconCheck, IconChevronDown } from "@tabler/icons-react";
import type { ReactNode } from "react";
import { useField } from "./Field";

export type Option = { value: string; label: ReactNode; hint?: ReactNode; disabled?: boolean };

// Radix keeps "" for "nothing chosen", so an option whose value is "" is carried as this instead.
const EMPTY = "\u0000none";
const inward = (v: string) => (v === "" ? EMPTY : v);
const outward = (v: string) => (v === EMPTY ? "" : v);

export function Select({ value, onChange, options, placeholder, disabled, size = "m", className, open, onOpenChange, "aria-label": ariaLabel }: {
  value: string;
  onChange: (value: string) => void;
  options: Option[];
  placeholder?: string;
  disabled?: boolean;
  size?: "m" | "s";
  className?: string;
  /** Held open or shut from outside, such as by the row it's in. */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  "aria-label"?: string;
}) {
  const field = useField();
  const item = (o: Option) => (
    <Radix.Item key={o.value} value={inward(o.value)} disabled={o.disabled} className="ui-option">
      <Radix.ItemText>{o.label}</Radix.ItemText>
      {o.hint ? <span className="ui-option-hint">{o.hint}</span> : null}
      <Radix.ItemIndicator className="ui-option-check"><IconCheck size={14} /></Radix.ItemIndicator>
    </Radix.Item>
  );
  return (
    // Nothing chosen, and no option for nothing, shows the placeholder, which Radix only does for an empty value.
    <Radix.Root value={value === "" && !options.some((o) => o.value === "") ? "" : inward(value)} onValueChange={(v) => onChange(outward(v))} open={open} onOpenChange={onOpenChange} disabled={disabled}>
      <Radix.Trigger className={["ui-select", size === "s" ? "small" : "", className ?? ""].filter(Boolean).join(" ")} {...field} aria-label={ariaLabel}>
        <Radix.Value placeholder={<span className="ui-placeholder">{placeholder ?? t("Choose")}</span>} />
        <Radix.Icon className="ui-select-icon"><IconChevronDown size={14} /></Radix.Icon>
      </Radix.Trigger>
      <Radix.Portal>
        <Radix.Content className="ui-popover ui-listbox" position="popper" sideOffset={4} collisionPadding={8}>
          <Radix.Viewport>
            {options.map(item)}
          </Radix.Viewport>
        </Radix.Content>
      </Radix.Portal>
    </Radix.Root>
  );
}
