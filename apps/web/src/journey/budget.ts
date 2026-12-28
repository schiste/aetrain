export interface Quote {
  ticket: string;
  extra: string;
  currency: string;
}

declare const centsUnit: unique symbol;
export type Cents = number & { readonly [centsUnit]: true };

export function cents(value: number): Cents {
  if (!Number.isSafeInteger(value)) throw new RangeError("Expected whole cents");
  return value as Cents;
}

function amount(text: string): Cents {
  const price = Number(text);
  if (price < 0 || !Number.isFinite(price) || Number(price.toFixed(2)) !== price) {
    throw new RangeError("Invalid journey price");
  }
  return cents(Math.round(price * 100));
}

export function compare(quotes: Quote[], pass: string, currency: string) {
  const sums = new Map<string, Cents>();
  let extras = 0, missing = 0, comparable = pass !== "";
  for (const q of quotes) {
    if (q.ticket === "") missing++;
    else sums.set(q.currency, cents((sums.get(q.currency) ?? 0) + amount(q.ticket)));
    if (q.extra === "" || q.currency !== currency) comparable = false;
    if (q.extra !== "") extras += amount(q.extra);
  }
  const passTotal = cents((pass === "" ? 0 : amount(pass)) + extras);
  return {
    sums,
    missing,
    difference: comparable && !missing ? cents((sums.get(currency) ?? 0) - passTotal) : null,
    passTotal
  };
}
