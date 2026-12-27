// What a phone opens over the page: a sheet from the bottom edge, over a dimmed page. A tap outside, Escape, or a pull
// down on its handle closes it.

import * as RadixDialog from "@radix-ui/react-dialog";
import { useRef, type PointerEvent, type ReactNode } from "react";

/** How far the handle is pulled before letting go closes the sheet. */
const FAR_ENOUGH = 72;

export function BottomSheet({ open, onOpenChange, label, children }: { open: boolean; onOpenChange: (open: boolean) => void; label: string; children: ReactNode }) {
  const sheet = useRef<HTMLDivElement>(null);
  const pull = (event: PointerEvent<HTMLDivElement>) => {
    const handle = event.currentTarget;
    const from = event.clientY;
    let by = 0;
    handle.setPointerCapture(event.pointerId);
    const move = (e: globalThis.PointerEvent) => {
      by = Math.max(0, e.clientY - from);
      if (sheet.current) sheet.current.style.translate = `0 ${by}px`;
    };
    const end = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
      if (by > FAR_ENOUGH) onOpenChange(false);
      else if (sheet.current) sheet.current.style.translate = "";
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
  };
  return (
    <RadixDialog.Root open={open} onOpenChange={onOpenChange}>
      <RadixDialog.Portal>
        <RadixDialog.Overlay className="ui-overlay" />
        <RadixDialog.Content
          ref={sheet}
          className="ui-bottom"
          aria-describedby={undefined}
          // The sheet itself takes the focus, so opening one doesn't bring up the keyboard.
          onOpenAutoFocus={(event) => {
            event.preventDefault();
            sheet.current?.focus({ preventScroll: true });
          }}
          // The bar under the sheet still works, and its buttons close or change the sheet themselves.
          onInteractOutside={(event) => {
            if (event.target instanceof Element && event.target.closest(".phone-tabs")) event.preventDefault();
          }}
        >
          <RadixDialog.Title className="sr-only">{label}</RadixDialog.Title>
          <div className="ui-bottom-handle" aria-hidden="true" onPointerDown={pull} />
          <div className="ui-bottom-body">{children}</div>
        </RadixDialog.Content>
      </RadixDialog.Portal>
    </RadixDialog.Root>
  );
}
