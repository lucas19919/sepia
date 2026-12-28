import { StrictMode } from "react";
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
import { EmbedView } from "./pages/Exports";
import { RequestView, SignView } from "./pages/Public";
import { InviteView } from "./pages/Invite";
import { watchScrolling } from "./scrolling";
import { slideMoves } from "./slide";
import { startTheme } from "./theme";

startTheme();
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

// A board embedded in another page is the one screen shown there, and nothing else of Sepia ever opens in its place,
// however its address changes later.
const embed = window.location.pathname.match(/^\/embed\/([^/]+)\/?$/);
// A link for people outside opens its one page the same way: a signing page, or a request form.
const signing = window.location.pathname.match(/^\/sign\/([^/]+)\/?$/);
const request = window.location.pathname.match(/^\/in\/([^/]+)\/?$/);
// An invite's link opens the page where the person invited chooses their password.
const invited = window.location.pathname.match(/^\/invite\/([^/]+)\/?$/);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ToastProvider>
      {embed ? (
        <EmbedView secret={decodeURIComponent(embed[1])} />
      ) : signing ? (
        <SignView secret={decodeURIComponent(signing[1])} />
      ) : request ? (
        <RequestView address={decodeURIComponent(request[1])} />
      ) : invited ? (
        <InviteView secret={decodeURIComponent(invited[1])} />
      ) : (
        <App />
      )}
    </ToastProvider>
  </StrictMode>,
);
