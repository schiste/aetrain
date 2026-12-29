const countryDisplayNames: Intl.DisplayNames | null =
  typeof Intl !== "undefined" && typeof Intl.DisplayNames === "function"
    ? new Intl.DisplayNames(["en"], { type: "region" })
    : null;

export function regionName(code: string): string | undefined {
  return countryDisplayNames?.of(code);
}

export function formatCount(count: number, locale?: string): string {
  return count.toLocaleString(locale);
}

export function monthYear(date: Date): string {
  return new Intl.DateTimeFormat("en", { month: "short", year: "numeric", timeZone: "UTC" }).format(date);
}
