import { useLayoutEffect, useRef } from "react";
import { sheetOpens } from "../beside";
import { slideIn } from "../slide";

/** In whatever opens beside the page: slides it in and out, and counts it while it's open, so the page makes room. */
export function Beside({ opens = sheetOpens }: { opens?: () => () => void }) {
  const mark = useRef<HTMLSpanElement>(null);
  // How it opens is settled once, as it opens.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useLayoutEffect(() => slideIn(mark.current!.closest<HTMLElement>(".docked, .ui-dialog")!, opens), []);
  return <span ref={mark} hidden />;
}
