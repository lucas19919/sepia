// What a module keeps outside React, such as the open tabs, and who's told when it changes.

export function watchers() {
  const listeners = new Set<() => void>();
  return {
    tell: () => listeners.forEach((listener) => listener()),
    subscribe(listener: () => void): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    any: () => listeners.size > 0,
  };
}
