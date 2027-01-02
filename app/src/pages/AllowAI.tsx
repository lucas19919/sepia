// Where a person's own AI, such as Claude or Cursor, sends them to sign in to Sepia: who's asking, as whom it would act
// and where it takes them back to, with a yes or a no. Either one goes back to the AI.

import { useState } from "react";
import { aiSignIn, type Me } from "../api";
import { useLoad, useTry } from "../load";
import { replace, useSearch } from "../router";
import { clearanceName } from "../format";
import { t } from "../i18n";
import { Front, FrontForm } from "../components/Front";
import { Button, Problem } from "../ui";

export function AllowAI({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const asked = Object.fromEntries(useSearch());
  const read = useLoad(() => aiSignIn.read(asked), [JSON.stringify(asked)], onSignedOut);
  const { attempt, busy, problem } = useTry();
  const [said, setSaid] = useState<boolean>();
  const say = (allow: boolean) =>
    attempt(async () => {
      const { to } = await aiSignIn.answer(asked, allow);
      // An app on this computer opens beside the browser, so this page stays and says it's done.
      setSaid(allow);
      window.location.assign(to);
    });
  if (said !== undefined) return <Front centered mark={said ? "done" : undefined} title={said ? t("Connected. You can close this tab.") : t("Not connected. You can close this tab.")}>{null}</Front>;
  if (read.problem) {
    return (
      <Front centered title={t("This sign-in can't be used")}>
        <FrontForm label={t("This sign-in can't be used")} onSubmit={(e) => { e.preventDefault(); replace("/"); }} button={<Button variant="primary" type="submit">{t("Open Sepia")}</Button>}>
          <Problem>{read.problem}</Problem>
        </FrontForm>
      </Front>
    );
  }
  if (!read.data) return <div className="front" aria-busy="true" />;
  const { name, back_to, on_this_computer } = read.data;
  return (
    <Front centered title={t("Connect {name}", { name })}>
      <FrontForm
        label={t("Connect {name}", { name })}
        onSubmit={(e) => { e.preventDefault(); void say(true); }}
        button={
          <>
            <Button data-half="" disabled={busy} onClick={() => void say(false)}>{t("Don't allow")}</Button>
            <Button data-half="" variant="primary" type="submit" disabled={busy}>{t("Allow")}</Button>
          </>
        }
      >
        <dl className="pairs" data-allow-ai="">
          <dt>{t("Acts as")}</dt>
          <dd>{me.name ?? me.id}</dd>
          <dt>{t("Can see")}</dt>
          <dd>{clearanceName(me.level ?? "", me.compartments)}</dd>
          <dt>{t("Goes back to")}</dt>
          <dd data-back-to="">{on_this_computer ? t("{name} on this computer", { name: back_to === "localhost" || back_to === "127.0.0.1" || back_to === "[::1]" ? t("An app") : back_to }) : back_to}</dd>
        </dl>
        <p className="meta">{t("Only allow this if you just started it.")}</p>
        <Problem>{problem}</Problem>
      </FrontForm>
    </Front>
  );
}
