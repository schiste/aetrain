/**
 * Tracks every event listener the map surface attaches so `dispose()` can
 * remove them all with the exact (type, listener, capture) triple that was
 * used to add them. Targets are structural so tests can pass a fake object.
 */
export interface ListenerTarget {
  addEventListener(
    type: string,
    listener: EventListener,
    options?: boolean | AddEventListenerOptions
  ): void;
  removeEventListener(
    type: string,
    listener: EventListener,
    options?: boolean | EventListenerOptions
  ): void;
}

interface Entry {
  target: ListenerTarget;
  type: string;
  listener: EventListener;
  options: boolean | AddEventListenerOptions | undefined;
}

export interface ListenerRegistry {
  /** Attach a listener and remember it for `dispose()`. */
  add<E extends Event>(
    target: ListenerTarget,
    type: string,
    listener: (event: E) => void,
    options?: boolean | AddEventListenerOptions
  ): void;
  /** Number of listeners currently attached through this registry. */
  readonly size: number;
  /** Remove every tracked listener. Idempotent. */
  dispose(): void;
}

export function createListenerRegistry(): ListenerRegistry {
  const entries: Entry[] = [];
  return {
    add(target, type, listener, options) {
      const wrapped = listener as unknown as EventListener;
      target.addEventListener(type, wrapped, options);
      entries.push({ target, type, listener: wrapped, options });
    },
    get size() {
      return entries.length;
    },
    dispose() {
      for (const entry of entries.splice(0, entries.length)) {
        entry.target.removeEventListener(entry.type, entry.listener, entry.options);
      }
    }
  };
}
