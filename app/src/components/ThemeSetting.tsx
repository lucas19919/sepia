// Light or dark, chosen in Me and kept on this device, since a phone in bed and a screen in an office differ.

import { t } from "../i18n";
import { setTheme, useTheme } from "../theme";
import { Segmented } from "../ui";

export function ThemeSetting() {
  return (
    <Segmented
      aria-label={t("Appearance")}
      value={useTheme()}
      options={[
        { value: "system", label: t("System") },
        { value: "light", label: t("Light") },
        { value: "dark", label: t("Dark") },
      ]}
      onChange={setTheme}
    />
  );
}
