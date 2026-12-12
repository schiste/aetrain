export interface Quote {
  ticket: string;
  extra: string;
  currency: string;
}
export function compare(quotes: Quote[], pass: string, currency: string) {
  const sums = new Map<string, number>();
  let extras = 0,
    missing = 0,
    comparable = !!pass;
  for (const q of quotes) {
    if (q.ticket === "") missing++;
    else sums.set(q.currency, (sums.get(q.currency) ?? 0) + Math.round(Number(q.ticket) * 100));
    if (q.extra === "" || q.currency !== currency) comparable = false;
    extras += Math.round(Number(q.extra) * 100);
  }
  const passTotal = Math.round(Number(pass) * 100) + extras;
  return {
    sums,
    missing,
    difference: comparable && !missing ? (sums.get(currency) ?? 0) - passTotal : null,
    passTotal
  };
}
