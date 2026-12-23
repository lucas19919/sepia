// A labelled field. The label is always visible; the control inside takes the field's id from here, so a screen
// reader names it by its label.

import { createContext, useContext, useId, type InputHTMLAttributes, type ReactNode, type Ref, type TextareaHTMLAttributes } from "react";

const FieldId = createContext<{ id: string; described?: string; invalid: boolean } | null>(null);

/** The id and description the control inside a field should carry. */
export function useField(id?: string) {
  const field = useContext(FieldId);
  return { id: id ?? field?.id, "aria-describedby": field?.described, "aria-invalid": field?.invalid || undefined };
}

export function Field({ label, hint, error, children, className, inline }: {
  label: ReactNode;
  hint?: ReactNode;
  error?: ReactNode;
  children: ReactNode;
  className?: string;
  /** Label beside the control, for a short control such as a switch. */
  inline?: boolean;
}) {
  const id = useId();
  const note = hint || error ? `${id}-note` : undefined;
  return (
    <FieldId.Provider value={{ id, described: note, invalid: Boolean(error) }}>
      <div className={["ui-field", inline ? "inline" : "", className ?? ""].filter(Boolean).join(" ")}>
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
