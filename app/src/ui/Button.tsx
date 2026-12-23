// A button, the system's `.btn`. Primary is for the one thing a screen is for, secondary for the rest, ghost for quiet
// ones in rows and toolbars, danger for what can't be taken back. Every button is one height, so `size` is only kept
// for the screens that still pass it.

import type { ButtonHTMLAttributes, ReactNode, Ref } from "react";

export type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "m" | "s";
  icon?: ReactNode;
  /** Shown on its own when the button is only an icon; it becomes the button's name. */
  label?: string;
  ref?: Ref<HTMLButtonElement>;
};

export function Button({ variant = "secondary", size: _size, icon, label, className, children, type = "button", ...rest }: ButtonProps) {
  const only = icon && !children;
  return (
    <button
      type={type}
      className={["btn", variant === "secondary" ? "" : variant, only ? "square" : "", className ?? ""].filter(Boolean).join(" ")}
      aria-label={only ? label : undefined}
      title={only ? label : rest.title}
      {...rest}
    >
      {icon}
      {children}
    </button>
  );
}
