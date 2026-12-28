import type { DiagnosticsData } from "../types/diagnostics.ts";

const REDACTED = "[redacted]";

// Match structured fields, keeping aggregate metrics such as trip_length,
// query_length and city_count available to the performance HUD.
const CREDENTIAL_FIELD = /(?:auth|authorization|cookies?|password|api[-_]?key|token|secret|session[-_]?id|e[-_]?mail)$/i;
const PLANNER_FIELD = /^(?:(?:search[-_]?)?query|hash|(?:(?:before|after|resolved)[-_]?)?trip|days(?:[-_]?in[-_]?city)?|map[-_]?view|requested|dropped|redirected|names|ids?|city[-_]?(?:name|id))$/i;
const PRIVATE_TEXT = /https?:\/\/\S+|\b(?:basic|bearer)\s+\S+|(?:authorization|cookie|password|api[-_]?key|token|secret|email)\s*[:=][^\r\n]*/gi;

export function redactText(text: string): string {
  return typeof text === "string" ? text.replace(PRIVATE_TEXT, REDACTED) : REDACTED;
}

// Copy once rather than retaining live state in the event buffer. Depth is
// bounded even for cyclic inputs. Never call a payload's toJSON or toString.
function snapshot(data: DiagnosticsData, depth: number, seen?: WeakSet<object>): DiagnosticsData {
  const clean: DiagnosticsData = {};
  for (const key in data) {
    if (!Object.hasOwn(data, key) || key === "__proto__") continue;
    if (CREDENTIAL_FIELD.test(key) || PLANNER_FIELD.test(key)) {
      clean[key] = REDACTED;
    } else {
      const value = sanitize(data[key], depth + 1, seen);
      if (value !== undefined) clean[key] = value;
    }
  }
  return clean;
}

function sanitize(value: unknown, depth: number, seen?: WeakSet<object>): unknown {
  if (typeof value === "string") return redactText(value);
  if (value === null || typeof value === "boolean") return value;
  if (typeof value === "number") return Number.isFinite(value) ? value : null;
  if (typeof value !== "object") return undefined;
  if (depth >= 8 || seen?.has(value)) return REDACTED;
  // Flat render metrics skip the allocation.
  seen ??= new WeakSet();
  seen.add(value);
  if (Array.isArray(value)) return value.map((item) => sanitize(item, depth + 1, seen));
  return snapshot(value as DiagnosticsData, depth, seen);
}

export function sanitizeData(data?: DiagnosticsData): DiagnosticsData | undefined {
  if (data === undefined) return undefined;
  try {
    return snapshot(data, 0);
  } catch {
    // A throwing getter must not expose the original object or break logging.
    return { value: REDACTED };
  }
}
