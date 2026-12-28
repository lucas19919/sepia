// A page's code, loaded when it's first opened, or ahead of that once the first page shows. React's own `lazy` draws a
// placeholder even for code that's here already, so a page whose code is here is drawn as it is.

import { lazy, useState, type ComponentType } from "react";

/** A page with its code's load, which does nothing once it's here. */
type Later<P> = ComponentType<P> & { load: () => Promise<unknown> };

const PAGES: (() => Promise<unknown>)[] = [];

export function later<P extends object>(load: () => Promise<ComponentType<P>>): Later<P> {
  let here: ComponentType<P> | undefined;
  const get = async () => (here ??= await load());
  const Slow = lazy(async () => ({ default: await get() })) as unknown as ComponentType<P>;
  PAGES.push(get);
  function Page(props: P) {
    // Chosen once, so a page that's open stays as it is when its code arrives.
    const [Shown] = useState(() => here ?? Slow);
    return <Shown {...props} />;
  }
  return Object.assign(Page, { load: get });
}

/** Loads the code of every page, one after another. One that can't be had is asked for again when it's opened. */
export async function loadPages() {
  for (const get of PAGES) await get().catch(() => undefined);
}
