// The one shape every decision has: what it's about and who it's from, what to do about it, then what to know first.
// That's what would change, for one to approve; the two answers side by side, where one is to be settled; and what's
// wrong, for one to act on. A does it, and D doesn't, everywhere.

import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { IconCheck, IconDots } from "@tabler/icons-react";
import { t } from "../i18n";
import { usePageKeys } from "../keys";
import { Button, Field, Menu, TextArea, type MenuItem } from "../ui";
import { Loading } from "./Loading";

/** One thing to do: at once, or when it `asks`, once it's said why. */
export type Move = {
  label: ReactNode;
  run: (why: string) => void;
  /** What it asks first, which is kept with what was decided. */
  asks?: string;
  /** What the button under what it asks says, when that's more than its own name. */
  send?: ReactNode;
  icon?: ReactNode;
  disabled?: boolean;
  /** It can't be undone, so its key only picks the button, and Enter does it. */
  final?: boolean;
  /** A name for tests, as `data-NAME`. */
  mark?: string;
};

type Data = { [data: `data-${string}`]: string | number | undefined };

/** Why, before something is decided. Enter sends it, and Escape goes back. */
export function WhyBox({ asks, send, busy, onSend, onCancel }: { asks: string; send: ReactNode; busy: boolean; onSend: (why: string) => void; onCancel: () => void }) {
  const [why, setWhy] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => box.current?.focus(), []);
  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    if (why.trim() && !busy) onSend(why.trim());
  };
  return (
    <form className="decision-why" onSubmit={submit}>
      <Field label={asks}>
        <TextArea
          ref={box}
          rows={2}
          value={why}
          maxLength={2000}
          onChange={(e) => setWhy(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) submit(e);
            if (e.key === "Escape") onCancel();
          }}
        />
      </Field>
      <div className="btn-row">
        <Button type="submit" variant="primary" disabled={busy || !why.trim()}>{send}</Button>
        <Button onClick={onCancel}>{t("Cancel")}</Button>
      </div>
    </form>
  );
}

/** `yes` and `no` are its two moves, `others` what else can be done and `more` the rarer of it, `said` how it stands when
 * neither is this person's, and `note` what doing it means. */
export function Decision({
  title,
  from,
  yes,
  no,
  others,
  more = [],
  said,
  note,
  busy = false,
  problem,
  children,
  ...data
}: {
  /** Left out where what it's in shows it. */
  title?: ReactNode;
  from?: ReactNode;
  yes?: Move;
  no?: Move;
  others?: ReactNode;
  more?: MenuItem[];
  said?: ReactNode;
  note?: ReactNode;
  busy?: boolean;
  problem?: string;
  children?: ReactNode;
} & Data) {
  const [asking, setAsking] = useState<"yes" | "no">();
  const moves = { yes, no };
  const asked = asking ? moves[asking] : undefined;
  const buttons = useRef<HTMLDivElement>(null);
  const start = (which: "yes" | "no") => {
    const move = moves[which];
    if (!move || move.disabled || busy) return false;
    if (move.asks) setAsking(which);
    else move.run("");
    return true;
  };
  const pick = (which: "yes" | "no") => {
    if (!moves[which]?.final) return start(which);
    buttons.current?.querySelector<HTMLButtonElement>(`[data-move="${which}"]`)?.focus();
    return true;
  };
  usePageKeys((key) => (asked ? false : key === "a" ? pick("yes") : key === "d" ? pick("no") : false));
  const button = (which: "yes" | "no", move: Move) => (
    <Button data-move={which} variant={which === "yes" ? "primary" : "secondary"} disabled={busy || move.disabled || asking === which} icon={move.icon ?? (which === "yes" ? <IconCheck size={16} aria-hidden="true" /> : undefined)} onClick={() => start(which)} data-tip={which === "yes" ? "A" : "D"} data-tip-below {...(move.mark ? { [`data-${move.mark}`]: true } : {})}>
      {move.label}
    </Button>
  );
  return (
    <div className="detail-inner decision-view" {...data}>
      {title ? <h1 className="h1">{title}</h1> : null}
      {from ? <div className="eyebrow">{from}</div> : null}
      {yes || no || others || more.length || said ? (
        <div className="btn-row decision-buttons" ref={buttons}>
          {yes ? button("yes", yes) : null}
          {no ? button("no", no) : null}
          {said ? <span className="meta">{said}</span> : null}
          {others}
          {more.length ? <Menu label={t("More")} items={more} trigger={<Button icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} />} /> : null}
        </div>
      ) : null}
      {asked?.asks ? <WhyBox key={asking} asks={asked.asks} send={asked.send ?? asked.label} busy={busy} onSend={asked.run} onCancel={() => setAsking(undefined)} /> : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {note ? <p className="meta decision-note">{note}</p> : null}
      {children}
    </div>
  );
}

/** A decision still being read, or why it couldn't be. */
export function Unread({ problem }: { problem?: string }) {
  return <div className="detail-inner">{problem ? <p className="problem">{problem}</p> : <Loading as="facts" />}</div>;
}

export type Side = { key: string; head: ReactNode; sub?: ReactNode };
export type Line = { key: string; name: ReactNode; a: ReactNode; b: ReactNode; /** How the two match, when they do. */ match?: ReactNode };

/** Two answers side by side: one value large, or a table of them, those that match marked with how. */
export function Compare({ sides, value, lines }: { sides: [Side, Side]; value?: [ReactNode, ReactNode]; lines?: Line[] }) {
  if (value) {
    return (
      <div className="card compare-two">
        {sides.map((side, i) => (
          <div key={side.key} data-side={side.key}>
            <span className="meta">{side.head}</span>
            <b>{value[i]}</b>
            <span className="meta">{side.sub}</span>
          </div>
        ))}
      </div>
    );
  }
  return (
    <div className="table-wrap compare">
      <table className="table">
        <thead>
          <tr>
            <th />
            {sides.map((side) => (
              <th key={side.key} data-side={side.key}>
                {side.head}
                {side.sub ? <div className="source">{side.sub}</div> : null}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {(lines ?? []).map((line) => (
            <tr key={line.key} data-line={line.key} data-match={line.match ? true : undefined}>
              <td className="soft">
                {line.name}
                {line.match ? <div className="small compare-match">{line.match}</div> : null}
              </td>
              <td>{line.a}</td>
              <td>{line.b}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
