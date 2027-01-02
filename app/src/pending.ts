// The firm's identity provider sends the browser back to Sepia's front, so the page that asked for the sign-in is kept in
// this tab until then. Only connecting an AI starts from outside Sepia, so it's the only page kept.

export const CONNECT_AI = "/connect-ai";
const KEY = "sepia:pending";

export function keepPending() {
  if (window.location.pathname === CONNECT_AI) window.sessionStorage.setItem(KEY, window.location.pathname + window.location.search);
}

export function takePending(): string | undefined {
  const kept = window.sessionStorage.getItem(KEY);
  window.sessionStorage.removeItem(KEY);
  return kept?.startsWith(`${CONNECT_AI}?`) ? kept : undefined;
}
