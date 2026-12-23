// Which columns a list shows: the record's own values, values along its links, and how many of what it links to. It
// opens as a popover under the list's Columns, so the table stays where it is.

import { useState } from "react";
import { IconSearch } from "@tabler/icons-react";
import type { Me, TypeInfo } from "../api";
import { columnChoices, OWN_GROUPS } from "../listquery";
import { t } from "../i18n";
import { Button } from "../ui";

export function ColumnPicker({ me, type, columns, onApply, onCancel }: {
  me: Me;
  type: TypeInfo;
  columns: string[];
  onApply: (columns: string[]) => void;
  onCancel: () => void;
}) {
  const choices = columnChoices(me, type).filter((c) => c.path !== type.title);
  const [typed, setTyped] = useState("");
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
  const found = choices.filter((c) => words.every((w) => `${c.label} ${OWN_GROUPS.has(c.group) ? t(c.group) : c.group}`.toLowerCase().includes(w)));
  const groups = [...new Set(found.map((c) => c.group))];
  const [picked, setPicked] = useState<string[]>(columns);
  const flip = (path: string) => setPicked((all) => (all.includes(path) ? all.filter((p) => p !== path) : [...all, path]));

  return (
    <div className="column-picker">
      <label className="ui-combobox-search">
        <IconSearch size={14} aria-hidden="true" />
        <input autoFocus value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={t("Find a column")} aria-label={t("Find a column")} />
      </label>
      <div className="column-groups">
        {groups.length === 0 ? <div className="ui-empty-line">{t("No column matches.")}</div> : null}
        {groups.map((g) => (
          <fieldset key={g} className="column-group">
            {/* A group named after a link, and each column's name, are the model's words. */}
            <legend data-said={OWN_GROUPS.has(g) ? undefined : true}>{OWN_GROUPS.has(g) ? t(g) : g}</legend>
            {found.filter((c) => c.group === g).map((c) => (
              <label key={c.path} className="check-line">
                <input type="checkbox" checked={picked.includes(c.path)} onChange={() => flip(c.path)} /> <span data-said>{c.label}</span>
              </label>
            ))}
          </fieldset>
        ))}
      </div>
      <div className="panel-actions">
        <button className="link-button" onClick={() => setPicked(type.key_properties)}>{t("Reset columns")}</button>
        <span className="grow" />
        <Button onClick={onCancel}>{t("Cancel")}</Button>
        <Button variant="primary" onClick={() => onApply(picked)}>{t("Apply")}</Button>
      </div>
    </div>
  );
}
