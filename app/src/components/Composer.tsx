// Where a question to the copilot is typed: one rounded box that grows with it, with what it's about, the model that
// answers and the button that sends it along its foot. Enter sends, and Shift+Enter starts a new line.

import { useEffect, useState, type KeyboardEvent, type ReactNode, type Ref } from "react";
import { IconArrowUp, IconCheck, IconChevronDown, IconPlugConnected, IconX } from "@tabler/icons-react";
import { copilot, type Me } from "../api";
import { navigate } from "../router";
import { t } from "../i18n";
import { Menu } from "../ui";
import { shortModel } from "../format";
import { pathFor } from "../spaces";
import { Logo, hasLogo } from "./Logo";

type Offered = { name: string; model: string; provider: string };
type Models = { models: Offered[]; own: string | null };

const PICKED = "sepia.copilot.model";

type ModelChoice = { models?: Models; name?: string; pick: (name: string) => void };

/** The models that can be asked, and the one picked, which this browser remembers. `held` is an open conversation's. */
export function useModelChoice(open: boolean, held?: string): ModelChoice {
  const [models, setModels] = useState<Models>();
  const [picked, setPicked] = useState(() => localStorage.getItem(PICKED) ?? undefined);
  useEffect(() => {
    if (open) copilot.models().then(setModels, () => setModels(undefined));
  }, [open]);
  const there = (name?: string | null) => (name && models?.models.some((m) => m.name === name) ? name : undefined);
  return {
    models,
    name: there(held) ?? there(picked) ?? there(models?.own),
    pick: (name) => {
      localStorage.setItem(PICKED, name);
      setPicked(name);
    },
  };
}

function ModelButton({ me, choice }: { me: Me; choice: ModelChoice }) {
  if (!choice.models) return null;
  const { models } = choice.models;
  if (models.length === 0) {
    return me.may_manage ? (
      <button type="button" className="composer-chip" onClick={() => navigate(pathFor("ai"))}>
        <IconPlugConnected size={14} aria-hidden="true" />
        {t("Connect a model")}
      </button>
    ) : null;
  }
  const mark = (m: Offered) => (hasLogo(m.provider) ? <Logo name={m.provider} /> : <span className="glyph"><IconPlugConnected size={16} aria-hidden="true" /></span>);
  const now = models.find((m) => m.name === choice.name);
  return (
    <Menu
      label={t("Model")}
      side="top"
      align="start"
      trigger={
        <button type="button" className="composer-chip" aria-label={t("Model: {name}", { name: now ? shortModel(now.model) : t("None") })} data-model={now?.name}>
          {now ? mark(now) : null}
          <span className="truncate">{now ? shortModel(now.model) : t("Pick a model")}</span>
          <IconChevronDown size={14} aria-hidden="true" />
        </button>
      }
      items={models.map((m) => ({
        icon: mark(m),
        label: (
          <span className="composer-model">
            <span className="truncate">{shortModel(m.model)}</span>
            {m.name === now?.name ? <IconCheck size={16} aria-hidden="true" /> : null}
          </span>
        ),
        onSelect: () => choice.pick(m.name),
      }))}
    />
  );
}

export function Composer({ me, value, onChange, onSend, busy, placeholder, about, onDropAbout, choice, ref }: {
  me: Me;
  value: string;
  onChange: (value: string) => void;
  onSend: () => void;
  busy: boolean;
  placeholder: string;
  /** What the question is about, taken away with its cross. */
  about?: ReactNode;
  onDropAbout: () => void;
  choice: ModelChoice;
  ref?: Ref<HTMLTextAreaElement>;
}) {
  const ready = Boolean(value.trim()) && !busy;
  const key = (event: KeyboardEvent) => {
    // Enter while a word is still being composed, as in Japanese, ends the word.
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
    event.preventDefault();
    if (ready) onSend();
  };
  return (
    <form
      className="composer"
      onSubmit={(event) => {
        event.preventDefault();
        if (ready) onSend();
      }}
    >
      {about ? (
        <div className="composer-about" role="group" aria-label={t("What the question is about")}>
          <span className="truncate">{about}</span>
          <button type="button" aria-label={t("Remove context")} title={t("Remove context")} onClick={onDropAbout}>
            <IconX size={12} aria-hidden="true" />
          </button>
        </div>
      ) : null}
      {/* The box is as tall as its words, which the wrapper holds a copy of. */}
      <div className="composer-text" data-text={value}>
        <textarea ref={ref} rows={1} value={value} onChange={(e) => onChange(e.target.value)} onKeyDown={key} placeholder={placeholder} aria-label={t("Your question")} />
      </div>
      <div className="composer-foot">
        <ModelButton me={me} choice={choice} />
        <button type="submit" className="composer-send" disabled={!ready} aria-label={t("Ask")} title={t("Ask")}>
          <IconArrowUp size={18} aria-hidden="true" />
        </button>
      </div>
    </form>
  );
}
