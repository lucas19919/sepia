// The language Sepia's own screens are in, chosen in Me and kept with the person, so it follows them to any device. It
// shows at once, and is kept with `set_language`. The model's own text stays as the firm wrote it.

import { tool } from "../api";
import { useTry } from "../load";
import { LANGUAGES, language, setLanguage, t, useLanguage, type Language } from "../i18n";
import { useToast } from "../ui";
import { ChoiceRows } from "./SideSheet";

export function LanguageSetting() {
  const shown = useLanguage();
  const toast = useToast();
  const { busy, problem, attempt } = useTry();
  const choose = async (next: Language) => {
    if (busy || next === language()) return;
    await attempt(async () => {
      await tool("set_language", { language: next });
      setLanguage(next);
      toast({ text: t("Language saved.") });
    });
  };
  return (
    <>
      <ChoiceRows label={t("Language")} value={shown} disabled={busy} choices={LANGUAGES.map((l) => ({ value: l.value, name: String(l.label) }))} onChange={(next) => void choose(next)} />
      {problem ? <p className="problem mt-4" role="alert">{problem}</p> : null}
    </>
  );
}
