export type Fare = [route: string, origin: string, destination: string, price: string, currency: string];

// Missing means no rule matched. A conflict stays ambiguous even if a later
// row repeats the first price.
type Price = string | null;
function merge(previous: Price | undefined, next: Price): Price {
  return previous === undefined || previous === next ? next : null;
}

function child<T>(parent: Map<string, Map<string, T>>, key: string) {
  let table = parent.get(key);
  if (!table) parent.set(key, table = new Map<string, T>());
  return table;
}

export function indexFares(fares: readonly Fare[]) {
  const routes = new Map<string, Map<string, Map<string, Price>>>();
  for (const [route, origin, destination, amount, currency] of fares) {
    const prices = child(child(routes, route), origin);
    prices.set(destination, merge(prices.get(destination), amount + " " + currency));
  }

  return (route: string, origin: string, destination: string) => {
    const wildcard = routes.get("")?.get(origin)?.get(destination);
    const exact = routes.get(route)?.get(origin)?.get(destination);
    return (exact === undefined ? wildcard : merge(wildcard, exact)) ?? undefined;
  };
}
