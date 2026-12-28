// A system's or a provider's own logo, by its file's name in `src/logos`. They're small, so they come with the app's code
// rather than each as a request of its own, and a screen of them is there at once.

const FILES = import.meta.glob<string>("../logos/*.svg", { eager: true, query: "?inline", import: "default" });

export function Logo({ name }: { name: string }) {
  const src = FILES[`../logos/${name}.svg`];
  return src ? <img className="logo" data-logo={name} src={src} alt="" /> : null;
}
