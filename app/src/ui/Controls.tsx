// Small controls: a checkbox with its label, a switch, a segmented choice, and a chip.

import { t } from "../i18n";
import * as RadixCheckbox from "@radix-ui/react-checkbox";
import * as RadixSwitch from "@radix-ui/react-switch";
import * as ToggleGroup from "@radix-ui/react-toggle-group";
import { IconCheck, IconMinus, IconX } from "@tabler/icons-react";
import { useId, type ReactNode } from "react";

export function Checkbox({ checked, onChange, label, hint, disabled, "aria-label": ariaLabel }: {
  checked: boolean | "mixed";
  onChange: (checked: boolean) => void;
  label?: ReactNode;
  hint?: ReactNode;
  disabled?: boolean;
  "aria-label"?: string;
}) {
  const id = useId();
  const box = (
    <RadixCheckbox.Root
      id={id}
      className="ui-checkbox"
      checked={checked === "mixed" ? "indeterminate" : checked}
      onCheckedChange={(c) => onChange(c === true)}
      disabled={disabled}
      aria-label={label ? undefined : ariaLabel}
    >
      <RadixCheckbox.Indicator>{checked === "mixed" ? <IconMinus size={12} stroke={3} /> : <IconCheck size={12} stroke={3} />}</RadixCheckbox.Indicator>
    </RadixCheckbox.Root>
  );
  if (!label) return box;
  return (
    <div className="ui-check-line">
      {box}
      <label htmlFor={id}>
        {label}
        {hint ? <span className="ui-hint block">{hint}</span> : null}
      </label>
    </div>
  );
}

export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange: (checked: boolean) => void; label: ReactNode; disabled?: boolean }) {
  const id = useId();
  return (
    <div className="ui-check-line">
      <RadixSwitch.Root id={id} className="ui-switch" checked={checked} onCheckedChange={onChange} disabled={disabled}>
        <RadixSwitch.Thumb className="ui-switch-thumb" />
      </RadixSwitch.Root>
      <label htmlFor={id}>{label}</label>
    </div>
  );
}

export function Segmented<T extends string>({ value, onChange, options, "aria-label": ariaLabel, size = "m", views }: {
  value: T;
  onChange: (value: T) => void;
  options: { value: T; label: ReactNode }[];
  "aria-label": string;
  size?: "m" | "s";
  /** The views of a page, under its title, rather than a choice in a form. */
  views?: boolean;
}) {
  return (
    <ToggleGroup.Root
      type="single"
      className={`ui-segmented${size === "s" ? " small" : ""}${views ? " views" : ""}`}
      value={value}
      onValueChange={(v) => {
        if (v) onChange(v as T);
      }}
      aria-label={ariaLabel}
    >
      {options.map((o) => (
        <ToggleGroup.Item key={o.value} value={o.value} className="ui-segment">
          {o.label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}

/** A value shown as a pill: a filter, a team member. It opens on click, and × removes it. */
export function Chip({ children, onClick, onRemove, removeLabel, active, ref }: {
  children: ReactNode;
  onClick?: () => void;
  onRemove?: () => void;
  removeLabel?: string;
  active?: boolean;
  ref?: React.Ref<HTMLSpanElement>;
}) {
  return (
    <span ref={ref} className={`ui-chip${active ? " active" : ""}`}>
      {onClick ? (
        <button type="button" className="ui-chip-main" onClick={onClick}>
          {children}
        </button>
      ) : (
        <span className="ui-chip-main">{children}</span>
      )}
      {onRemove ? (
        <button type="button" className="ui-chip-remove" onClick={onRemove} aria-label={removeLabel ?? t("Remove")} title={removeLabel ?? t("Remove")}>
          <IconX size={12} />
        </button>
      ) : null}
    </span>
  );
}
