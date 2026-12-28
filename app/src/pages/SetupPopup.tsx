// The popup in Home's corner for a first admin who left setup before the end: each step, ticked or still to do, and a
// step still to do opens setup right there. Closing it closes it for good.

import { useState } from "react";
import { IconCheck, IconChevronRight, IconX } from "@tabler/icons-react";
import { setup as setupApi, type Me } from "../api";
import { Link } from "../router";
import { t } from "../i18n";
import { Button } from "../ui";
import { STEPS } from "./SetupFrame";

/** Only the first admin gets it, since only they're told of setup at all. */
export function SetupPopup({ me }: { me: Me }) {
  const [gone, setGone] = useState(false);
  const left = me.setup?.left ?? [];
  if (!me.setup?.card || gone || !left.length) return null;
  const dismiss = async () => {
    setGone(true);
    await setupApi.change({ do: "dismiss" }).catch(() => setGone(false));
  };
  return (
    <aside className="setup-popup" aria-label={t("Finish setting up")} data-setup-card="">
      <header>
        <h2>{t("Finish setting up")}</h2>
        <span className="page-count">{`${STEPS.length - left.length}/${STEPS.length}`}</span>
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Dismiss")} onClick={() => void dismiss()} />
      </header>
      <ul>
        {STEPS.map((s) => (
          <li key={s.id}>
            {left.includes(s.id) ? (
              <Link href={`/setup?step=${s.id}`} data-left={s.id}>
                <span className="setup-mark" aria-hidden="true" />
                <span className="grow">{t(s.label)}</span>
                <IconChevronRight size={16} aria-hidden="true" />
              </Link>
            ) : (
              <span className="done"><span className="setup-mark" aria-hidden="true"><IconCheck size={12} /></span>{t(s.label)}</span>
            )}
          </li>
        ))}
      </ul>
    </aside>
  );
}
