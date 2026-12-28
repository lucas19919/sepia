// A system's or a provider's own logo, by its file's name in `src/logos`. Each is a file the browser keeps, asked for only
// where it's shown.

const FILES = import.meta.glob<string>("../logos/*.svg", { eager: true, query: "?no-inline", import: "default" });

/** Whether there's a logo by this name. */
export const hasLogo = (name: string) => `../logos/${name}.svg` in FILES;

export function Logo({ name }: { name: string }) {
  const src = FILES[`../logos/${name}.svg`];
  return src ? <img className="logo" data-logo={name} src={src} alt="" /> : null;
}
