// Standardized domainless table component on system tokens.

import type { ReactNode } from "react";

export type Column<T> = {
  key: string;
  header: ReactNode;
  render: (row: T) => ReactNode;
  numeric?: boolean;
  className?: string;
};

export function DataTable<T>({ rows, columns, rowKey, onRowClick, empty, label, className, rowProps }: {
  rows: T[];
  columns: Column<T>[];
  rowKey: (row: T, index: number) => string | number;
  onRowClick?: (row: T) => void;
  empty?: ReactNode;
  label: string;
  className?: string;
  rowProps?: (row: T) => Record<string, string | undefined>;
}) {
  if (rows.length === 0 && empty) return <>{empty}</>;
  return (
    <div className="scroll-x">
      <table className={["table", className ?? ""].filter(Boolean).join(" ")} aria-label={label}>
        <thead>
          <tr>
            {columns.map((c) => (
              <th key={c.key} className={[c.numeric ? "end num" : "", c.className ?? ""].filter(Boolean).join(" ") || undefined}>
                {c.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, i) => (
            <tr
              key={rowKey(row, i)}
              className={onRowClick ? "clickable" : undefined}
              tabIndex={onRowClick ? 0 : undefined}
              onClick={onRowClick ? () => onRowClick(row) : undefined}
              onKeyDown={onRowClick ? (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onRowClick(row); } } : undefined}
              {...rowProps?.(row)}
            >
              {columns.map((c) => (
                <td key={c.key} className={[c.numeric ? "end num" : "", c.className ?? ""].filter(Boolean).join(" ") || undefined}>
                  {c.render(row)}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
