// A labelled field. The label is always visible; the control inside takes the field's id from here, so a screen
// reader names it by its label.

import { IconSearch, IconX } from "@tabler/icons-react";
import { createContext, useContext, useId, type InputHTMLAttributes, type ReactNode, type Ref, type TextareaHTMLAttributes } from "react";
import { t } from "../i18n";

const FieldId = createContext<{ id: string; described?: string; invalid: boolean } | null>(null);

/** The id and description the control inside a field should carry. */
export function useField(id?: string) {
  const field = useContext(FieldId);
  return { id: id ?? field?.id, "aria-describedby": field?.described, "aria-invalid": field?.invalid || undefined };
}

export function Field({ label, hint, error, children, className }: {
  label: ReactNode;
  hint?: ReactNode;
  error?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  const id = useId();
  const note = hint || error ? `${id}-note` : undefined;
  return (
    <FieldId.Provider value={{ id, described: note, invalid: Boolean(error) }}>
      <div className={["ui-field", className ?? ""].filter(Boolean).join(" ")}>
        <label className="ui-label" htmlFor={id}>{label}</label>
        {children}
        {error ? <div id={note} className="ui-error">{error}</div> : hint ? <div id={note} className="ui-hint">{hint}</div> : null}
      </div>
    </FieldId.Provider>
  );
}

export function TextInput({ className, id, ref, ...rest }: InputHTMLAttributes<HTMLInputElement> & { ref?: Ref<HTMLInputElement> }) {
  const field = useField(id);
  return <input ref={ref} className={["ui-input", className ?? ""].filter(Boolean).join(" ")} {...field} {...rest} />;
}

export function TextArea({ className, id, ref, ...rest }: TextareaHTMLAttributes<HTMLTextAreaElement> & { ref?: Ref<HTMLTextAreaElement> }) {
  const field = useField(id);
  return <textarea ref={ref} className={["ui-input", "ui-textarea", className ?? ""].filter(Boolean).join(" ")} {...field} {...rest} />;
}

/** Where words are typed to find something, the same on every page, with a cross to clear them. */
export function SearchField({ value, onChange, placeholder, label = placeholder, className, lead, children, ...rest }: Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "placeholder"> & {
  value: string;
  onChange: (text: string) => void;
  placeholder: string;
  /** What a screen reader calls it, when the placeholder is only "Search". */
  label?: string;
  /** What stands before the words, such as chips for what already narrows a list. */
  lead?: ReactNode;
  /** What stands at its end, before the cross. */
  children?: ReactNode;
  ref?: Ref<HTMLInputElement>;
}) {
  // What else is in the field has names of its own, which a label around it would take over.
  const Box = lead || children ? "div" : "label";
  return (
    <Box className={["ui-search", className ?? ""].filter(Boolean).join(" ")}>
      <IconSearch size={16} aria-hidden="true" />
      {lead}
      <input value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} aria-label={label} autoComplete="off" {...rest} />
      {children}
      {value ? <button type="button" aria-label={t("Clear the search")} onClick={() => onChange("")}><IconX size={14} /></button> : null}
    </Box>
  );
}
