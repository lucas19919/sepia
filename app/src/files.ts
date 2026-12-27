// A file the person picked or dropped, as Sepia's calls take it.

import { t } from "./i18n";

export function asBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const raw = typeof reader.result === "string" ? reader.result : "";
      resolve(raw.slice(raw.indexOf(",") + 1));
    };
    reader.onerror = () => reject(new Error(t("That file couldn't be read.")));
    reader.readAsDataURL(file);
  });
}
