/**
 * Watches `window.devicePixelRatio` for changes (window dragged between
 * monitors, browser zoom, OS scale change). There is no DPR change event, so
 * the standard idiom is a `matchMedia("(resolution: <dpr>dppx)")` query that
 * fires `change` once the ratio leaves that value; the query must then be
 * re-armed against the new ratio. Returns a disposer.
 */
export interface MediaQueryListLike {
  addEventListener?(type: "change", listener: () => void): void;
  removeEventListener?(type: "change", listener: () => void): void;
  addListener?(listener: () => void): void;
  removeListener?(listener: () => void): void;
}

export interface DprWatchDeps {
  getDpr?: () => number;
  matchMedia?: ((query: string) => MediaQueryListLike) | null;
}

export function dprMediaQuery(dpr: number): string {
  return `(resolution: ${dpr}dppx)`;
}

export function watchDevicePixelRatio(
  onChange: (dpr: number) => void,
  deps: DprWatchDeps = {}
): () => void {
  const getDpr = deps.getDpr ?? (() => globalThis.devicePixelRatio || 1);
  const matchMedia =
    deps.matchMedia !== undefined
      ? deps.matchMedia
      : typeof globalThis.matchMedia === "function"
        ? globalThis.matchMedia.bind(globalThis)
        : null;
  if (!matchMedia) {
    return () => undefined;
  }

  let disposed = false;
  let current: MediaQueryListLike | null = null;

  const detach = (): void => {
    if (!current) return;
    if (current.removeEventListener) current.removeEventListener("change", handle);
    else current.removeListener?.(handle);
    current = null;
  };

  const arm = (): void => {
    const query = matchMedia(dprMediaQuery(getDpr()));
    current = query;
    if (query.addEventListener) query.addEventListener("change", handle);
    else query.addListener?.(handle);
  };

  function handle(): void {
    if (disposed) return;
    // The old query no longer matches; re-arm against the new ratio first so a
    // second change while the consumer runs is not missed.
    detach();
    arm();
    onChange(getDpr());
  }

  arm();
  return () => {
    disposed = true;
    detach();
  };
}
