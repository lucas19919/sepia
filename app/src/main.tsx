import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource/figtree/400.css";
import "@fontsource/figtree/500.css";
import "@fontsource/figtree/600.css";
import "./system.css";
import "./app.css";
// The kit's styles come last, as they always have, so they win over the screens' where both set something.
import "./ui/ui.css";
import { ToastProvider, TooltipProvider } from "./ui";
import { App } from "./App";
import { EmbedView } from "./pages/Exports";
import { RequestView, SignView } from "./pages/Public";
import { InviteView } from "./pages/Invite";
import { watchScrolling } from "./scrolling";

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
    <TooltipProvider delayDuration={300}>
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
    </TooltipProvider>
  </StrictMode>,
);
