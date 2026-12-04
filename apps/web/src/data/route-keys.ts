// Route keys identify an undirected city pair by canonical city ids.
// City ids only contain [a-z0-9-], so "|" is an unambiguous separator (the old
// "<name>-<name>" form needed a longest-prefix parser because names contain
// hyphens).

export const ROUTE_KEY_SEPARATOR = "|";

/** Directed key, preserving the order given. */
export function makeRouteKey(fromId: string, toId: string): string {
  return `${fromId}${ROUTE_KEY_SEPARATOR}${toId}`;
}

/** Order-independent key for an undirected pair. */
export function makeUndirectedRouteKey(aId: string, bId: string): string {
  return aId <= bId ? makeRouteKey(aId, bId) : makeRouteKey(bId, aId);
}

/** Returns `[fromId, toId]`, or null if the key is not `<id>|<id>`. */
export function parseRouteKey(routeKey: string): [string, string] | null {
  const separatorIndex = routeKey.indexOf(ROUTE_KEY_SEPARATOR);
  if (separatorIndex <= 0 || separatorIndex === routeKey.length - 1) {
    return null;
  }
  const to = routeKey.slice(separatorIndex + 1);
  if (to.includes(ROUTE_KEY_SEPARATOR)) {
    return null;
  }
  return [routeKey.slice(0, separatorIndex), to];
}
