// Copying a value to the clipboard: a small button beside it, a button with words, or the value in a field with Copy.

import type { ReactNode } from "react";
import { IconCopy } from "@tabler/icons-react";
import { t } from "../i18n";
import { Button, Field, TextInput, useToast } from "../ui";

/** With words in it, a button of its own. Without, an icon that `label` names. */
export function CopyButton({ value, label, className, children }: { value: string; label?: string; className?: string; children?: ReactNode }) {
  const toast = useToast();
  return (
    <Button
      variant={children ? undefined : "ghost"}
      className={className}
      icon={<IconCopy size={14} aria-hidden="true" />}
      label={label}
      onClick={() => void navigator.clipboard?.writeText(value).then(() => toast({ text: t("Copied.") }), () => undefined)}
    >
      {children}
    </Button>
  );
}

export function CopyField({ value, label }: { value: string; label: string }) {
  return (
    <Field label={label}>
      <div className="setup-copy">
        <TextInput className="grow mono" readOnly value={value} aria-label={label} onFocus={(e) => e.target.select()} />
        <CopyButton value={value}>{t("Copy")}</CopyButton>
      </div>
    </Field>
  );
}
