import { parseJson } from "../lib/parse-json.ts";
import type { Quote } from "./budget.ts";
import type { RideOption } from "./timetable.ts";
import { record, validOptions } from "./timetable-contracts.ts";

export interface Saved {
  saved: string[];
  rides: Record<string, RideOption>;
  quotes: Record<string, Quote>;
  pass: string;
  currency: string;
}

function currency(value: unknown): value is string {
  return typeof value === "string" && /^[A-Z]{3}$/.test(value);
}

function amount(value: unknown): value is string {
  if (typeof value !== "string") return false;
  if (value === "") return true;
  const price = Number(value);
  return /^(?:\d+|\d*\.\d+)(?:e[+-]?\d+)?$/i.test(value) &&
    price >= 0 && price <= 99999999 && Number(price.toFixed(2)) === price;
}

function isSaved(value: unknown): value is Saved {
  return record(value) && Array.isArray(value.saved) && value.saved.every((id) => typeof id === "string") &&
    record(value.rides) && validOptions(Object.values(value.rides)) &&
    record(value.quotes) && Object.values(value.quotes).every((quote) =>
      record(quote) && amount(quote.ticket) && amount(quote.extra) && currency(quote.currency)
    ) && currency(value.currency) && amount(value.pass);
}

export function parseSaved(text: string): Saved | undefined {
  try {
    const value = parseJson(text);
    return isSaved(value) ? value : undefined;
  } catch (error) {
    if (error instanceof SyntaxError) return undefined;
    throw error;
  }
}
