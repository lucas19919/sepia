// How tall the rows of every table are, chosen in Me or from a list, and kept on this device.

import { t } from "../i18n";
import { setDensity, useDensity } from "../lists";
import { Segmented } from "../ui";

export function DensitySetting() {
  return (
    <Segmented
      aria-label={t("Table density")}
      value={useDensity()}
      options={[
        { value: "compact", label: t("Compact") },
        { value: "normal", label: t("Normal") },
        { value: "spacious", label: t("Spacious") },
      ]}
      onChange={setDensity}
    />
  );
}
