import { parseJson } from "../lib/parse-json.ts";
import { isAmount, type Quote } from "./budget.ts";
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

function isSaved(value: unknown): value is Saved {
  return record(value) && (value.schemaVersion === undefined || value.schemaVersion === 1) &&
    Array.isArray(value.saved) && value.saved.every((id) => typeof id === "string") &&
    record(value.rides) && validOptions(Object.values(value.rides)) &&
    record(value.quotes) && Object.values(value.quotes).every((quote) =>
      record(quote) && isAmount(quote.ticket) && isAmount(quote.extra) && currency(quote.currency)
    ) && currency(value.currency) && isAmount(value.pass);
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
