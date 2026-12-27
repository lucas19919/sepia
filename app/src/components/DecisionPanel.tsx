// One decision, docked beside the table it's in. It isn't a dialog: the table and the keys that decide stay in use, and
// it steps aside while a record's sheet is open.

import { useEffect, type ReactNode } from "react";
import { IconX } from "@tabler/icons-react";
import type { Me } from "../api";
import { ago, label } from "../format";
import { t } from "../i18n";
import { useSheet } from "../router";
import { BackupDecision } from "../pages/Backups";
import { Button } from "../ui";
import { KIND_TONE, KIND_WORDS, dueWords, type Choice } from "./ChoiceRow";
import { DataProblem, type DataChoice } from "./DataProblem";
import { DecisionView } from "./DecisionView";
import { DockFull, DockedSheet } from "./Dock";
import { DuplicateView } from "./DuplicateView";
import { ErasureView } from "./Erasure";
import { FactView, NewValuesView } from "./FactView";
import { MatchView } from "./MatchView";
import { PdfCard } from "./PdfDrop";
import { Value } from "./Value";
import { WorkBody, workTitle } from "./Work";
import { usePerson } from "../people";

/** The panel itself, with whatever is open in it. */
export function SidePanel({ name, onClose, children }: { name: string; onClose: () => void; children: ReactNode }) {
  const sheet = useSheet();
  useEffect(() => {
    if (sheet) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector("[role=menu], .ui-dialog, .ui-overlay")) return;
      // Escape in a box leaves what's typed in it.
      if (event.target instanceof Element && event.target.matches("input, textarea, select, [contenteditable]")) return;
      onClose();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [sheet, onClose]);
  return (
    <DockedSheet className="sheet d-panel" aria-label={name} hidden={sheet !== undefined}>
      <div className="d-panel-tools">
        <DockFull />
        <Button variant="ghost" icon={<IconX className="icon" aria-hidden="true" />} label={t("Close")} onClick={onClose} />
      </div>
      {children}
    </DockedSheet>
  );
}

/** What a decision is, who it's from and since when, in the line under its name. */
function From({ choice }: { choice: Choice }) {
  const person = usePerson(choice.from?.kind === "person" ? choice.from.name : undefined);
  const tone = KIND_TONE[choice.kind];
  const due = dueWords(choice);
  const name = choice.from?.kind === "person" ? person : choice.from?.name;
  return (
    <>
      <span className={`dot${tone ? ` ${tone}` : ""}`} aria-hidden="true" />
      {choice.action ? label(choice.action) : t(KIND_WORDS[choice.kind])}
      {" · "}
      {name ? `${name}, ` : ""}
      {ago(choice.since)}
      {due ? <span className={choice.late ? "late" : undefined}> · {due}</span> : null}
    </>
  );
}

export type Opened = {
  me: Me;
  choice: Choice;
  /** Called once it's decided, so the next one opens. */
  onDecided: () => void;
  /** Called when something about it changed without deciding it. */
  onChanged: () => void;
  onSignedOut: () => void;
};

/** The view of the decision's own kind. */
function Body({ me, choice, onDecided, onChanged, onSignedOut }: Opened) {
  const { opens } = choice;
  const eyebrow = <From choice={choice} />;
  const props = { me, eyebrow, onDecided, onSignedOut };
  if (opens.run !== undefined) return <DecisionView id={opens.run} {...props} />;
  if (opens.duplicate !== undefined) return <DuplicateView id={opens.duplicate} {...props} />;
  if (opens.match !== undefined) return <MatchView id={opens.match} {...props} />;
  if (opens.fact !== undefined) return <FactView id={opens.fact} {...props} />;
  if (opens.document !== undefined && opens.about) return <NewValuesView document={opens.document} object={opens.about} {...props} />;
  if (opens.erasure !== undefined) return <ErasureView id={opens.erasure} {...props} />;
  if (opens.files !== undefined) return <PdfCard card={opens.files} me={me} onDecided={onDecided} onChanged={onChanged} onSignedOut={onSignedOut} />;
  if (choice.kind === "backup") return <BackupDecision choice={choice} eyebrow={eyebrow} onChanged={onChanged} onSignedOut={onSignedOut} />;
  if (choice.kind === "data") return <DataProblem choice={choice as unknown as DataChoice} eyebrow={eyebrow} onChanged={onChanged} />;
  if (opens.work !== undefined) return <WorkInPanel id={opens.work} me={me.id} eyebrow={eyebrow} onClosed={onDecided} onChanged={onChanged} />;
  return (
    <div className="detail-inner">
      <h1 className="h1"><Value value={choice.record ?? choice.title} /></h1>
      <div className="eyebrow">{eyebrow}</div>
    </div>
  );
}

/** A piece of work, under its title. */
export function WorkInPanel({ id, me, eyebrow, onClosed, onChanged }: { id: number; me: string; eyebrow?: ReactNode; onClosed: () => void; onChanged: () => void }) {
  return (
    <div className="detail-inner">
      <WorkBody
        key={id}
        id={id}
        me={me}
        onClosed={onClosed}
        onChanged={onChanged}
        head={(item) => (
          <>
            <h1 className="h1" data-said={item.rule ? undefined : true}>{workTitle(item)}</h1>
            {eyebrow ? <div className="eyebrow">{eyebrow}</div> : null}
          </>
        )}
      />
    </div>
  );
}

export function DecisionPanel({ onClose, ...opened }: Opened & { onClose: () => void }) {
  return (
    <SidePanel name={t("The decision")} onClose={onClose}>
      <Body key={opened.choice.key} {...opened} />
    </SidePanel>
  );
}
