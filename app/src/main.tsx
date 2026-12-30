import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource/figtree/400.css";
import "@fontsource/figtree/500.css";
import "@fontsource/figtree/600.css";
import "./system.css";
import "./app.css";
// The kit's styles come last, as they always have, so they win over the screens' where both set something.
import "./ui/ui.css";
import { ToastProvider } from "./ui";
import { App } from "./App";
import { languageReady } from "./i18n";
import { screenAt } from "./screens";
import { watchScrolling } from "./scrolling";
import { slideMoves } from "./slide";
import { startDensity } from "./lists";
import { startTheme } from "./theme";

startTheme();
startDensity();
slideMoves();

// After an update, a page that was open asks for parts of the version before, which are gone. Loading it again brings
// the new ones. It's done once a minute at most, so a server that can't be reached isn't asked over and over.
window.addEventListener("vite:preloadError", (event) => {
  const last = Number(window.sessionStorage.getItem("sepia.reloaded") ?? 0);
  if (Date.now() - last < 60_000) return;
  window.sessionStorage.setItem("sepia.reloaded", String(Date.now()));
  event.preventDefault();
  window.location.reload();
});

// Nothing draws a scrollbar, so every box that scrolls fades at the edges it has more past (scrolling.ts).
watchScrolling();

/** What an address shows. A board embedded in another page is the one screen shown there, and nothing else of Sepia ever
 * opens in its place, however its address changes later. A link for people outside opens its one page the same way: a
 * signing page, a request form, or where someone invited chooses their password. */
async function shown(): Promise<ReactNode> {
  const [, page, secret] = window.location.pathname.match(/^\/(embed|sign|in|invite)\/([^/]+)\/?$/) ?? [];
  if (page === "embed") return import("./pages/Exports").then(({ EmbedView }) => <EmbedView secret={decodeURIComponent(secret)} />);
  if (page === "sign") return import("./pages/Public").then(({ SignView }) => <SignView secret={decodeURIComponent(secret)} />);
  if (page === "in") return import("./pages/Public").then(({ RequestView }) => <RequestView address={decodeURIComponent(secret)} />);
  if (page === "invite") return import("./pages/Invite").then(({ InviteView }) => <InviteView secret={decodeURIComponent(secret)} />);
  // The page a link opens starts loading with the app, rather than once it's drawn.
  void screenAt(window.location.pathname)?.load().catch(() => undefined);
  return <App />;
}

void Promise.all([shown(), languageReady()]).then(([page]) =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <ToastProvider>{page}</ToastProvider>
    </StrictMode>,
  ),
);
