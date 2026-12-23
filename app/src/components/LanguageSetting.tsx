// The language Sepia's own screens are in, chosen in Me and kept with the person, so it follows them to any device. It
// shows at once, and is kept with `set_language`. The model's own text stays as the firm wrote it.

import { useState } from "react";
import { tool } from "../api";
import { describe } from "../load";
import { LANGUAGES, language, setLanguage, t, useLanguage, type Language } from "../i18n";
import { Section, Segmented, useToast } from "../ui";

export function LanguageSetting() {
  const shown = useLanguage();
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const choose = async (next: Language) => {
    if (busy || next === language()) return;
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("set_language", { language: next });
      setLanguage(next);
      toast({ text: t("Language saved.") });
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Section>
      {problem ? <p className="problem mb-3" role="alert">{problem}</p> : null}
      <div className="card rows">
        <div className="row">
          <div className="grow">
            <div className="row-title">{t("Language")}</div>
          </div>
          <div className="settings-row-actions">
            <Segmented aria-label={t("Language")} size="s" value={shown} onChange={(next) => void choose(next)} options={LANGUAGES} />
          </div>
        </div>
      </div>
    </Section>
  );
}
