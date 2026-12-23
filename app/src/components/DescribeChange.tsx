// Prompting a change in words: a dialog over the page it's opened from, Ontology or a type's page, rather than a
// page of its own. It starts the change from the live
// model, shows the stages the engine reports while the change is drafted, and opens the change once it's drafted.

import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { flushSync } from "react-dom";
import { IconSparkles } from "@tabler/icons-react";
import { manager, SignedOut, tool, type Me } from "../api";
import { describe } from "../load";
import { navigate, replace } from "../router";
import { typeLabel } from "../format";
import { Button, Chip, Dialog, TextArea } from "../ui";
import { t } from "../i18n";
import type { Change } from "../pages/ChangeShared";

/** How far the draft has got, as the change's runs say: started, its sources inspected, then drafted by the model set
 * for modelling. `between` is after the inspection, before the draft's run starts. */
type Stage = "start" | "profile" | "between" | "draft";

/** How often the change is read while it's drafted, and how many reads with nothing running mean no draft follows,
 * because no model is set for modelling. The draft starts within a second or two of the inspection when one is. */
const EVERY_MS = 1500;
const IDLE_READS = 4;

const IS_MAC = typeof navigator !== "undefined" && /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent);

/** The button that opens the dialog, and the dialog. `startOpen` is for `/build/grow`, the page it used to be, which
 * now opens Ontology's Changes with the dialog open, once they've been read so someone who may not change the model
 * never sees it, and goes back to them when it's closed. */
export function DescribeChange({ me, type, startOpen, onStarted }: { me: Me; type?: string; startOpen?: boolean; onStarted?: () => void }) {
  const [open, setOpen] = useState(Boolean(startOpen));
  useEffect(() => {
    if (startOpen) setOpen(true);
  }, [startOpen]);
  const close = (next: boolean) => {
    setOpen(next);
    if (!next && startOpen) replace("/build/model?view=changes");
  };
  return (
    <>
      <Button variant="primary" onClick={() => setOpen(true)} data-describe-change="">
        <IconSparkles size={16} aria-hidden="true" />
        {t("Prompt a change")}
      </Button>
      {open ? <DescribeDialog me={me} type={type} onClose={() => close(false)} onStarted={onStarted} /> : null}
    </>
  );
}

/** The dialog alone, for a change prompted from somewhere else with its words written already, such as disconnecting a
 * source from its sheet on Sources. */
export function DescribeDialog({ me, type, initial, onClose, onStarted }: { me: Me; type?: string; initial?: string; onClose: () => void; onStarted?: () => void }) {
  const [words, setWords] = useState(initial ?? "");
  const [problem, setProblem] = useState<string>();
  // The change once it's started, and the one that failed, so it can still be opened after it did.
  const [name, setName] = useState<string>();
  const [failed, setFailed] = useState<string>();
  const [stage, setStage] = useState<Stage>();
  const box = useRef<HTMLTextAreaElement>(null);
  const drafting = stage !== undefined;

  // Ideas name a type of the live model where there is one: the one whose page it's opened from, or the first.
  const first = type ?? me.catalog.types.find((ty) => !ty.builtin)?.name;
  const ideas = [first ? t("Add a field to {type}", { type: typeLabel(first) }) : t("Add a field"), t("A new kind of record"), t("Warn me when…"), t("An approval before…")];
  const fill = (idea: string) => {
    const text = idea.endsWith("…") ? `${idea.slice(0, -1)} ` : idea;
    flushSync(() => setWords(text));
    box.current?.focus();
    box.current?.setSelectionRange(text.length, text.length);
  };

  const fail = (message: string) => {
    setStage(undefined);
    setProblem(message);
  };

  const start = async () => {
    const goal = words.trim();
    if (!goal || drafting) return;
    setProblem(undefined);
    setFailed(undefined);
    setName(undefined);
    setStage("start");
    try {
      const started = (await manager.fromLive({ grow: goal })) as { name: string };
      setName(started.name);
      setStage("profile");
      onStarted?.();
    } catch (error) {
      fail(describe(error));
    }
  };

  // While it's drafted the change is read again until it's drafted, fails, or stops with nothing left running.
  useEffect(() => {
    if (!name || !drafting) return;
    let live = true;
    let idle = 0;
    let misses = 0;
    let timer = 0;
    const look = async () => {
      try {
        const c = (await tool("change", { name })) as Change;
        if (!live) return;
        misses = 0;
        if (c.failed) {
          const said = (c.failed.said ?? []).map((s) => (s.fix ? `${s.message} ${s.fix}` : s.message));
          setFailed(name);
          fail([c.failed.step === "profile" ? t("Source inspection failed.") : t("Drafting failed."), ...said].join(" "));
          return;
        }
        if (c.working) {
          idle = 0;
          setStage(c.working.step === "profile" ? "profile" : "draft");
        } else if (c.drafted.at || (idle += 1) >= IDLE_READS) {
          // Drafted, or waiting for someone to draft it on its page, which says how.
          navigate(`/build/changes/${encodeURIComponent(name)}`);
          return;
        } else {
          setStage("between");
        }
      } catch (error) {
        if (!live) return;
        if (error instanceof SignedOut || (misses += 1) >= 3) {
          setFailed(name);
          fail(describe(error));
          return;
        }
      }
      timer = window.setTimeout(look, EVERY_MS);
    };
    timer = window.setTimeout(look, EVERY_MS);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
    // A new change, or drafting again, starts reading anew.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [name, drafting]);

  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void start();
    }
  };

  const open = (change: string) => navigate(`/build/changes/${encodeURIComponent(change)}`);
  const footer = drafting ? (
    <>
      <span className="meta dc-hint">{t("It opens when it's drafted")}</span>
      <Button onClick={onClose}>{t("Close")}</Button>
      <Button variant="primary" disabled>{t("Open the change")}</Button>
    </>
  ) : (
    <>
      <span className="meta dc-hint">{IS_MAC ? t("⌘ Enter to draft") : t("Ctrl Enter to draft")}</span>
      {failed ? <Button onClick={() => open(failed)}>{t("Open the change")}</Button> : null}
      <Button onClick={onClose}>{t("Cancel")}</Button>
      <Button variant="primary" disabled={!words.trim()} onClick={() => void start()} data-draft-it="">{t("Draft it")}</Button>
    </>
  );

  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
      wide
      dataSheet="describe-change"
      title={t("Prompt a change")}
      description={t("Say what Sepia should keep or do. It drafts the change to your model, and nothing goes live until it's reviewed.")}
      footer={footer}
    >
      {drafting ? (
        <div data-drafting="">
          <p className="dc-quote">{words.trim()}</p>
          <Progress stage={stage} />
        </div>
      ) : (
        <>
          <TextArea
            ref={box}
            autoFocus
            rows={5}
            aria-label={t("The change, in words")}
            placeholder={t("For example: keep each client's contract, with its end date, and warn the account's owner 30 days before it ends.")}
            value={words}
            onChange={(e) => setWords(e.target.value)}
            onKeyDown={onKey}
          />
          <div className="dc-ideas" role="group" aria-label={t("Ideas")}>
            {ideas.map((idea) => <Chip key={idea} onClick={() => fill(idea)}>{idea}</Chip>)}
          </div>
          {problem ? <p className="problem mt-3" role="alert">{problem}</p> : null}
        </>
      )}
    </Dialog>
  );
}

/** The stages the engine reports, each done, running or still to come. */
function Progress({ stage }: { stage: Stage }) {
  const at = ["start", "profile", "between", "draft"].indexOf(stage);
  const rows: { done: boolean; now: boolean; text: string }[] = [
    { done: at > 0, now: at === 0, text: at > 0 ? t("Change started") : t("Starting the change…") },
    { done: at > 1, now: at === 1, text: at > 1 ? t("Sources inspected") : at === 1 ? t("Inspecting sources…") : t("Inspecting sources") },
    { done: false, now: at === 3, text: at === 3 ? t("Drafting from live model…") : t("Drafting from live model") },
  ];
  return (
    <ul className="dc-steps" role="status" aria-label={t("Progress")}>
      {rows.map((row, i) => (
        <li key={i} className={row.done || row.now ? undefined : "wait"}>
          {row.now ? <span className="spinner" aria-hidden="true" /> : <span className={row.done ? "dc-dot" : "dc-ring"} aria-hidden="true" />}
          {row.text}
        </li>
      ))}
    </ul>
  );
}
