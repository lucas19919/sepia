// How tall the rows of every table are, chosen in Settings or from a list, and kept on this device.

import { t } from "../i18n";
import { setDensity, useDensity } from "../lists";
import { Segmented } from "../ui";

export const densities = () => [
  { value: "compact" as const, label: t("Compact") },
  { value: "normal" as const, label: t("Normal") },
  { value: "spacious" as const, label: t("Spacious") },
];

export function DensitySetting() {
  return <Segmented aria-label={t("Table density")} value={useDensity()} options={densities()} onChange={setDensity} />;
}
