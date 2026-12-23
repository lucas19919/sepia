// Picking one of many by typing: fields of a type, people, types. The list filters as the person types, arrows move,
// Enter picks, Escape closes.

import { t } from "../i18n";
import * as Popover from "@radix-ui/react-popover";
import { IconCheck, IconChevronDown, IconSearch } from "@tabler/icons-react";
import { useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { useField } from "./Field";
import type { Option, OptionGroup } from "./Select";

function textOf(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join(" ");
  return "";
}

export function Combobox({ value, onChange, options, groups, placeholder, searchPlaceholder, id, trigger, open: openProp, onOpenChange, onSearch, empty, "aria-label": ariaLabel }: {
  value?: string;
  onChange: (value: string) => void;
  options?: Option[];
  groups?: OptionGroup[];
  placeholder?: string;
  searchPlaceholder?: string;
  id?: string;
  /** Opens the list instead of the usual select-like trigger, such as an "Add a filter" button. */
  trigger?: ReactNode;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Told what's typed, for options read as they're searched for, when there are too many to give at once. */
  onSearch?: (typed: string) => void;
  empty?: string;
  "aria-label"?: string;
}) {
  const field = useField(id);
  const listId = useId();
  const [ownOpen, setOwnOpen] = useState(false);
  const open = openProp ?? ownOpen;
  const setOpen = (next: boolean) => {
    setOwnOpen(next);
    onOpenChange?.(next);
    if (!next) search("");
  };
  const [typed, setTyped] = useState("");
  const search = (words: string) => {
    setTyped(words);
    onSearch?.(words);
  };
  const [active, setActive] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const all = groups ?? [{ label: "", options: options ?? [] }];
  const shown = useMemo(() => {
    const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
    return all
      .map((g) => ({ ...g, options: g.options.filter((o) => !o.disabled && words.every((w) => `${textOf(o.label)} ${textOf(o.hint)} ${o.value} ${g.label}`.toLowerCase().includes(w))) }))
      .filter((g) => g.options.length);
  }, [all, typed]);
  const flat = shown.flatMap((g) => g.options);
  const chosen = all.flatMap((g) => g.options).find((o) => o.value === value);

  const pick = (o: Option) => {
    onChange(o.value);
    setOpen(false);
  };
  const key = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = Math.max(0, Math.min(flat.length - 1, active + (event.key === "ArrowDown" ? 1 : -1)));
      setActive(next);
      list.current?.querySelector(`[data-index="${next}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "Enter" && flat[active]) {
      event.preventDefault();
      pick(flat[active]);
    }
  };

  let index = -1;
  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        {trigger ?? (
          <button type="button" className="ui-select" {...field} aria-label={ariaLabel} aria-haspopup="listbox">
            <span className={chosen ? "" : "ui-placeholder"}>{chosen ? chosen.label : (placeholder ?? t("Choose"))}</span>
            <IconChevronDown size={14} className="ui-select-icon" />
          </button>
        )}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="ui-popover ui-combobox" align="start" sideOffset={4} collisionPadding={8} onOpenAutoFocus={(e) => e.preventDefault()}>
          <label className="ui-combobox-search">
            <IconSearch size={14} aria-hidden="true" />
            <input
              autoFocus
              value={typed}
              onChange={(e) => {
                search(e.target.value);
                setActive(0);
              }}
              onKeyDown={key}
              placeholder={searchPlaceholder ?? t("Search")}
              role="combobox"
              aria-expanded="true"
              aria-controls={listId}
              aria-activedescendant={flat[active] ? `${listId}-${active}` : undefined}
              aria-label={searchPlaceholder ?? t("Search")}
            />
          </label>
          <div className="ui-combobox-list" role="listbox" id={listId} ref={list}>
            {flat.length === 0 ? <div className="ui-empty-line">{empty ?? t("Nothing matches.")}</div> : null}
            {shown.map((g, gi) => (
              <div key={g.label + gi} role="group" aria-label={g.label || undefined}>
                {g.label ? <div className="ui-group-label">{g.label}</div> : null}
                {g.options.map((o) => {
                  index++;
                  const i = index;
                  return (
                    <div
                      key={o.value}
                      id={`${listId}-${i}`}
                      data-index={i}
                      role="option"
                      aria-selected={o.value === value}
                      className={`ui-option${i === active ? " active" : ""}`}
                      onMouseEnter={() => setActive(i)}
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => pick(o)}
                    >
                      <span>{o.label}</span>
                      {o.hint ? <span className="ui-option-hint">{o.hint}</span> : null}
                      {o.value === value ? <IconCheck size={14} className="ui-option-check" /> : null}
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
