// Where signing in with Google, Microsoft or Salesforce lands when it was started in the first setup, in the tab that was
// opened for it. It tells setup, still open beside it, what came of it, and closes itself. A browser that won't let it
// close shows that it's done. What it says is the source's name, or what went wrong in Sepia's words, never a login.

import { useEffect } from "react";
import { useSearch } from "../router";
import { t } from "../i18n";
import { Frame, Line } from "./SetupFrame";

/** The channel the tabs of one browser tell each other on that a sign-in is finished. */
export const SIGNED_IN = "sepia-signed-in";
export type SignedInSaid = { source?: string; problem?: string };

export function SignedIn() {
  const search = useSearch();
  const source = search.get("signed_in") ?? search.get("source") ?? undefined;
  const problem = search.get("sign_in_problem") ?? undefined;
  useEffect(() => {
    const channel = new BroadcastChannel(SIGNED_IN);
    channel.postMessage({ source, problem } satisfies SignedInSaid);
    channel.close();
    if (!problem) window.close();
  }, [source, problem]);
  return (
    <Frame step="signed-in">
      <Line bad={Boolean(problem)} data="signed-in">{problem ?? t("Signed in. You can close this tab.")}</Line>
    </Frame>
  );
}
