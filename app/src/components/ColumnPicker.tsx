// Which columns a list shows and how tall its rows are: the record's own values, values along its links, and how many of
// what it links to. It opens under the list's Columns, and the table behind it changes as columns are picked.

import { useState } from "react";
import { IconSearch } from "@tabler/icons-react";
import type { Me, TypeInfo } from "../api";
import { columnLabel, columnChoices, OWN_GROUPS, SIGNALS } from "../listquery";
import { k, t } from "../i18n";
import { usePhone } from "../phone";
import { Checkbox, LinkButton } from "../ui";
import { DensitySetting } from "./DensitySetting";

export function ColumnPicker({ me, type, columns, onChange, onReset }: {
  me: Me;
  type: TypeInfo;
  columns: string[];
  onChange: (columns: string[]) => void;
  /** Goes back to the type's first columns, when it shows others. */
  onReset?: () => void;
}) {
  const phone = usePhone();
  // What the list shows comes first and keeps its place while it's picked from. The records it belongs to come next.
  const [first] = useState(columns);
  const links = type.builtin ? [] : type.members.filter((m) => m.kind === "link" && m.cardinality === "one" && m.to).map((m) => ({ path: m.name, label: columnLabel(m.name), group: k("Links") }));
  const signals = !type.builtin && type.rules?.length ? [{ path: SIGNALS, label: t("Signals"), group: k("Links") }] : [];
  const choices = [...links, ...signals, ...columnChoices(me, type).filter((c) => c.path !== type.title)];
  const shown = first.map((path) => ({ path, label: choices.find((c) => c.path === path)?.label ?? columnLabel(path), group: k("Shown") }));
  const [typed, setTyped] = useState("");
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
  const said = (group: string) => (OWN_GROUPS.has(group) || group === "Shown" ? t(group) : group);
  const found = [...shown, ...choices.filter((c) => !first.includes(c.path))].filter((c) => words.every((w) => `${c.label} ${said(c.group)}`.toLowerCase().includes(w)));
  const groups = [...new Set(found.map((c) => c.group))];
  const flip = (path: string) => onChange(columns.includes(path) ? columns.filter((p) => p !== path) : [...columns, path]);

  return (
    <div className="column-picker">
      {phone ? null : <div className="column-density"><DensitySetting /></div>}
      <label className="ui-combobox-search">
        <IconSearch size={14} aria-hidden="true" />
        <input value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={t("Find a column")} aria-label={t("Find a column")} />
      </label>
      <div className="column-groups">
        {groups.length === 0 ? <div className="ui-empty-line">{t("No column matches.")}</div> : null}
        {groups.map((g) => (
          <fieldset key={g} className="column-group">
            {/* A group named after a link, and each column's name, are the model's words. */}
            <legend data-said={said(g) === g ? true : undefined}>{said(g)}</legend>
            {found.filter((c) => c.group === g).map((c) => (
              <Checkbox key={c.path} checked={columns.includes(c.path)} disabled={columns.length === 1 && columns[0] === c.path} onChange={() => flip(c.path)} label={<span data-said>{c.label}</span>} />
            ))}
          </fieldset>
        ))}
      </div>
      {onReset ? <div className="panel-actions"><LinkButton onClick={onReset}>{t("Reset columns")}</LinkButton></div> : null}
    </div>
  );
}
