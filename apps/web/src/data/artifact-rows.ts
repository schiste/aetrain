export function isRow(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function e5Coordinates(row: Record<string, unknown>) {
  const { lat_e5, lon_e5 } = row;
  return typeof lat_e5 === "number" && Number.isInteger(lat_e5) && Math.abs(lat_e5) <= 9_000_000 &&
    typeof lon_e5 === "number" && Number.isInteger(lon_e5) && Math.abs(lon_e5) <= 18_000_000;
}

export function unsigned(value: unknown) {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

export function optionalString(value: unknown) {
  return value == null || typeof value === "string";
}

export function stringArray(value: unknown) {
  return Array.isArray(value) && value.every(item => typeof item === "string");
}

export function chunkRows<T>(payload: unknown, key: string, context: string, valid: (row: unknown) => row is T): T[] {
  const rows = isRow(payload) ? payload[key] : payload;
  if (!Array.isArray(rows)) throw new Error(context + " is not an array payload");
  if (!rows.every(valid)) throw new Error("Invalid " + context);
  return rows;
}
