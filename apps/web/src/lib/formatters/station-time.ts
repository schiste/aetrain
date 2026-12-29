import { cachedFormatter } from "./cached-formatter.ts";

// Formatting is deterministic for the lifetime of a page or worker.
// Only retain the 32 most recently used time zones.
const clock = cachedFormatter(32, timeZone => new Intl.DateTimeFormat("sv-SE", {
  timeZone,
  dateStyle: "short",
  timeStyle: "short",
  hourCycle: "h23"
}));

export function local(ms: number, timeZone: string) {
  return clock(timeZone).format(ms);
}

// Validate each distinct zone once per payload. Invalid zones throw in Intl.
export function validZones(zones: Set<string>) {
  try {
    for (const timeZone of zones) new Intl.DateTimeFormat("en", { timeZone });
    return true;
  } catch {
    return false;
  }
}
