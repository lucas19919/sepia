// Short notes after something happened, with an Undo when it can be taken back.

import * as Radix from "@radix-ui/react-toast";
import { createContext, useCallback, useContext, useState, type ReactNode } from "react";

type Note = { id: number; text: ReactNode; action?: { label: string; onClick: () => void } };

const Toasts = createContext<(note: Omit<Note, "id">) => void>(() => {});

export function useToast() {
  return useContext(Toasts);
}

export function ToastProvider({ children }: { children: ReactNode }) {
  const [notes, setNotes] = useState<Note[]>([]);
  const show = useCallback((note: Omit<Note, "id">) => setNotes((all) => [...all.slice(-2), { ...note, id: Date.now() + Math.random() }]), []);
  const drop = (id: number) => setNotes((all) => all.filter((n) => n.id !== id));
  return (
    <Toasts.Provider value={show}>
      <Radix.Provider duration={6000} swipeDirection="right">
        {children}
        {notes.map((n) => (
          <Radix.Root key={n.id} className="ui-toast" onOpenChange={(open) => (open ? null : drop(n.id))}>
            <Radix.Description className="ui-toast-text">{n.text}</Radix.Description>
            {n.action ? (
              <Radix.Action className="btn ghost" altText={n.action.label} onClick={n.action.onClick}>
                {n.action.label}
              </Radix.Action>
            ) : null}
          </Radix.Root>
        ))}
        <Radix.Viewport className="ui-toasts" />
      </Radix.Provider>
    </Toasts.Provider>
  );
}
