const clocks = new Map<string, Intl.DateTimeFormat>();
export function local(ms: number, timeZone: string) {
  let clock = clocks.get(timeZone);
  if (!clock) {
    clock = new Intl.DateTimeFormat("sv-SE", {
      timeZone,
      dateStyle: "short",
      timeStyle: "short",
      hourCycle: "h23"
    });
    clocks.set(timeZone, clock);
  }
  return clock.format(ms);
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
