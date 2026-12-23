// A calendar tab: an app's `calendar` entry places a type's records on days by one of its dates, as a month and a
// week. A month's day shows three records
// and then "+N", which opens its week, and the week shows each one's columns under its title. Records the entry marks
// late stand out in amber, and those it says are no longer open are struck through. A record opens in the side sheet
// beside it, outlined while it's open, and an empty part of a day opens the entry's first action that makes a record,
// with that day filled in. Week is the days' records in columns with no hours, unless the entry turns on `hours` for a
// timestamp. The records are read through `query` for the days shown, at the reader's clearance,
// so one they may not read is on no day. Nothing here knows what a record is.

import { useState, type ReactNode } from "react";
import { IconChevronLeft, IconChevronRight } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import type { AppEntry } from "../apps";
import { useLoad } from "../load";
import { openSheet, useSheet } from "../router";
import { formatWhen, label, typeLabel } from "../format";
import { stateQuery, type ListState } from "../listquery";
import { language, t } from "../i18n";
import { Button, Dialog, Segmented } from "../ui";
import { FilterBar } from "../components/Filters";
import { ActionForm, outcomeText } from "../components/Actions";
import { isoDay } from "../components/QuickEdit";
import { Value } from "../components/Value";
import type { Listed } from "./RecordList";

type Mode = "month" | "week";
/** The most records a calendar reads for the days it shows. */
const MOST = 500;

const addDays = (d: Date, n: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n);
const monday = (d: Date) => addDays(d, -((d.getDay() + 6) % 7));
const sameDay = (a: Date, b: Date) => isoDay(a) === isoDay(b);

/** The days a mode shows around a day: a month's six weeks from its first Monday, or a week from its Monday. */
function daysOf(mode: Mode, at: Date): Date[] {
  const first = mode === "month" ? monday(new Date(at.getFullYear(), at.getMonth(), 1)) : monday(at);
  const count = mode === "month" ? 42 : 7;
  return Array.from({ length: count }, (_, i) => addDays(first, i));
}

/** The day a record's date places it on: a date as it is, a moment on the reader's own calendar. */
function dayOf(value: unknown): string | undefined {
  if (typeof value !== "string" || value.length < 10) return undefined;
  if (/^\d{4}-\d{2}-\d{2}$/.test(value)) return value;
  const at = new Date(value.replace(" ", "T").replace(/\+00$/, "Z"));
  return Number.isNaN(at.getTime()) ? value.slice(0, 10) : isoDay(at);
}

export function CalendarView({ me, type, entry, made, state, setState, onSignedOut }: {
  me: Me;
  type: TypeInfo;
  entry: AppEntry;
  made: number;
  state: ListState;
  setState: (next: ListState) => void;
  onSignedOut: () => void;
}) {
  // A calendar by the hour opens on its week, which is where its hours are.
  const [mode, setMode] = useState<Mode>(entry.hours ? "week" : "month");
  const [at, setAt] = useState(() => new Date());
  const [making, setMaking] = useState<string>();
  const [outcome, setOutcome] = useState<string>();
  const [round, setRound] = useState(0);
  const open = useSheet();
  const date = entry.date!.path;
  const hours = Boolean(entry.hours) && mode === "week";
  const days = daysOf(mode, at);
  const base = stateQuery(me, type, state);
  const shown = `${date} >= date(${JSON.stringify(isoDay(days[0]))}) && ${date} < date(${JSON.stringify(isoDay(addDays(days[days.length - 1], 1)))})`;
  const filter = base.filter ? `(${base.filter}) && ${shown}` : shown;
  const columns = (entry.columns ?? []).filter((c) => c.path !== type.title && c.path !== date);
  const fields = Array.from(new Set([date, entry.late, entry.open, ...columns.map((c) => c.path)].filter((f): f is string => Boolean(f))));
  const listed = useLoad<{ total: number; records: Listed[] }>(
    () => tool("query", { ...base, filter, fields, sort: date, limit: MOST }),
    [type.name, filter, fields.join("|"), made, round],
    onSignedOut,
  );
  const byDay = new Map<string, Listed[]>();
  for (const r of listed.data?.records ?? []) {
    const day = dayOf(r.fields[date]);
    if (day) byDay.set(day, [...(byDay.get(day) ?? []), r]);
  }
  const on = (d: Date) => byDay.get(isoDay(d)) ?? [];
  const today = new Date();
  const make = entry.new_action;
  const makeOn = (day: string) => (make ? () => { setOutcome(undefined); setMaking(day); } : undefined);
  const step = (by: number) => setAt((d) => (mode === "month" ? new Date(d.getFullYear(), d.getMonth() + by, 1) : addDays(d, 7 * by)));
  const dayName = (d: Date) => formatWhen(d, { weekday: "short" });
  const title =
    mode === "month"
      ? formatWhen(at, { month: "long", year: "numeric" })
      : `${formatWhen(days[0], { day: "numeric", month: "short" })} – ${formatWhen(days[days.length - 1], { day: "numeric", month: "short", year: "numeric" })}`;

  const looks = (r: Listed) => `${entry.late && r.fields[entry.late] === true ? " late" : ""}${entry.open && r.fields[entry.open] === false ? " done" : ""}`;
  const sub = (r: Listed) =>
    columns
      .map((c) => [c, r.fields[c.path]] as const)
      .filter(([, v]) => v !== null && v !== undefined && v !== "" && !(typeof v === "object" && "withheld" in (v as object)))
      .map(([c, v]) => (
        <span key={c.path} className="cal-sub-part">
          <Value value={v} values={Array.isArray(c.values) ? c.values : undefined} />
        </span>
      ));
  // A record on a day: its title, and in a week its columns under it.
  const chip = (r: Listed, full = false) => (
    <button
      key={r.object}
      type="button"
      className={`cal-ev${looks(r)}${open === r.object ? " on" : ""}`}
      data-record={r.object}
      onClick={(e) => {
        e.stopPropagation();
        openSheet(r.object);
      }}
    >
      <span className="cal-dot" aria-hidden="true" />
      {full ? (
        <span className="cal-ev-text">
          <span className="cal-ev-title">
            <Value value={r.title} />
          </span>
          {sub(r).length ? <span className="cal-ev-sub">{sub(r)}</span> : null}
        </span>
      ) : (
        <span className="cal-ev-title">
          <Value value={r.title} />
        </span>
      )}
    </button>
  );
  // A day, or an hour of one, whose empty part makes a record on it. `when` is what the record's date is given.
  const day = (d: Date, className: string, head: ReactNode, children: ReactNode, when = isoDay(d)) => (
    <div
      key={when}
      className={`${className}${sameDay(d, today) ? " today" : ""}`}
      data-day={when}
      role={make ? "button" : undefined}
      tabIndex={make ? 0 : undefined}
      aria-label={make ? t("New on {day}", { day: formatWhen(d, { weekday: "long", day: "numeric", month: "long" }) }) : undefined}
      onClick={makeOn(when)}
      onKeyDown={(e) => {
        if (make && e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
          e.preventDefault();
          makeOn(when)?.();
        }
      }}
    >
      {head}
      {children}
    </div>
  );

  let body: ReactNode;
  if (mode === "month") {
    body = (
      <div className="cal-month">
        {days.slice(0, 7).map((d) => (
          <div key={`dow-${isoDay(d)}`} className="cal-dow">
            {dayName(d)}
          </div>
        ))}
        {days.map((d) => {
          const records = on(d);
          return day(
            d,
            `cal-day${d.getMonth() !== at.getMonth() ? " out" : ""}`,
            <span className="cal-n">{d.getDate()}</span>,
            <>
              {records.slice(0, 3).map((r) => chip(r))}
              {records.length > 3 ? (
                <button
                  type="button"
                  className="cal-more"
                  aria-label={t("{n} more", { n: records.length - 3 })}
                  onClick={(e) => {
                    e.stopPropagation();
                    setAt(d);
                    setMode("week");
                  }}
                >
                  {`+${records.length - 3}`}
                </button>
              ) : null}
            </>,
          );
        })}
      </div>
    );
  } else if (mode === "week" && !hours) {
    body = <div className="cal-week">{days.map((d) => day(d, "cal-col", <div className="cal-head meta mb-1">{dayName(d)} {d.getDate()}</div>, on(d).map((r) => chip(r, true))))}</div>;
  } else if (mode === "week") {
    // By the hour, for a moment: each record in the row of its hour, from the first hour anything is in to the last.
    const hourOf = (r: Listed) => new Date(String(r.fields[date]).replace(" ", "T").replace(/\+00$/, "Z")).getHours();
    const placed = (listed.data?.records ?? []).map(hourOf).filter((h) => !Number.isNaN(h));
    const from = Math.min(8, ...placed);
    const to = Math.max(18, ...placed);
    const rows = Array.from({ length: to - from + 1 }, (_, i) => from + i);
    body = (
      <div className="cal-hours">
        <span />
        {days.map((d) => (
          <div key={`h-${isoDay(d)}`} className={`cal-head meta mb-1${sameDay(d, today) ? " today" : ""}`}>
            {dayName(d)} {d.getDate()}
          </div>
        ))}
        {rows.map((h) => (
          <div key={`row-${h}`} className="cal-hour-row">
            <span className="cal-hour">{formatWhen(new Date(2000, 0, 1, h), { hour: "2-digit", minute: "2-digit" })}</span>
            {days.map((d) => day(d, "cal-slot", null, on(d).filter((r) => hourOf(r) === h).map((r) => chip(r)), `${isoDay(d)}T${String(h).padStart(2, "0")}:00`))}
          </div>
        ))}
      </div>
    );
  }

  const named = make ? (make.name === "new" ? t("New {type}", { type: language() === "de" ? typeLabel(type.name) : typeLabel(type.name).toLowerCase() }) : label(make.name)) : "";
  return (
    <section aria-label={t(entry.label)} data-view="calendar" data-mode={mode}>
      <div className="list-filters mb-4">
        <FilterBar me={me} type={type} rows={state.rows ?? []} cel={state.cel ?? ""} onChange={(rows, cel) => setState({ ...state, rows, cel })} />
      </div>
      <div className="cal-bar">
        <Button variant="ghost" icon={<IconChevronLeft size={16} aria-hidden="true" />} label={t("Earlier")} onClick={() => step(-1)} />
        <Button variant="ghost" onClick={() => setAt(new Date())}>
          {t("Today")}
        </Button>
        <Button variant="ghost" icon={<IconChevronRight size={16} aria-hidden="true" />} label={t("Later")} onClick={() => step(1)} />
        <h2 className="h2 cal-title">{title}</h2>
        <span className="grow" />
        {outcome ? (
          <span className="meta" role="status">
            {outcome}
          </span>
        ) : null}
        <Segmented
          aria-label={t("Show as")}
          value={mode}
          onChange={setMode}
          options={[
            { value: "month", label: t("Month") },
            { value: "week", label: t("Week") },
          ]}
        />
      </div>
      {listed.problem ? <p className="problem mb-3">{listed.problem}</p> : null}
      {listed.data && listed.data.total > MOST ? <p className="meta mb-2">{t("Showing the first {n}", { n: MOST })}</p> : null}
      {body}
      {making && make ? (
        <Dialog open onOpenChange={(o) => (o ? null : setMaking(undefined))} title={named}>
          <ActionForm
            type={type.name}
            action={make.name}
            initialParams={make.param ? { [make.param]: making } : {}}
            onCancel={() => setMaking(undefined)}
            onDone={(state) => {
              setMaking(undefined);
              setOutcome(outcomeText(state));
              setRound((n) => n + 1);
            }}
          />
        </Dialog>
      ) : null}
    </section>
  );
}
