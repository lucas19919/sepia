/** Keeps what's open in the middle of a row that's wider than its place, such as the tabs on a phone, now and whenever
 * its place changes size. Gives back what stops it. */
export function keepInView(row: HTMLElement | null | undefined, open: string): (() => void) | undefined {
  if (!row) return undefined;
  const slide = () => {
    const item = row.querySelector(open);
    if (!item || row.scrollWidth <= row.clientWidth) return;
    const from = row.getBoundingClientRect();
    const to = item.getBoundingClientRect();
    row.scrollLeft += to.left + to.width / 2 - (from.left + from.width / 2);
  };
  slide();
  const watch = new ResizeObserver(slide);
  watch.observe(row);
  return () => watch.disconnect();
}
