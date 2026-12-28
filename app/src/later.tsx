// A page's code, loaded when it's first opened, or ahead of that once the first page shows. React's own `lazy` draws a
// placeholder even for code that's here already, so a page whose code is here is drawn as it is.

import { lazy, useState, type ComponentType } from "react";

const PAGES: (() => Promise<unknown>)[] = [];

export function later<P extends object>(load: () => Promise<ComponentType<P>>): ComponentType<P> {
  let here: ComponentType<P> | undefined;
  const get = async () => (here ??= await load());
  const Later = lazy(async () => ({ default: await get() })) as unknown as ComponentType<P>;
  PAGES.push(get);
  return function Page(props: P) {
    // Chosen once, so a page that's open stays as it is when its code arrives.
    const [Shown] = useState(() => here ?? Later);
    return <Shown {...props} />;
  };
}

/** Loads the code of every page, one after another. One that can't be had is asked for again when it's opened. */
export async function loadPages() {
  for (const get of PAGES) await get().catch(() => undefined);
}
