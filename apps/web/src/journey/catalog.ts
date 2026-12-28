import { createDiagnostics, summarizeError } from "../app-shell/diagnostics.ts";
import kinds from "./kinds.json" with { type: "json" };
import categories from "./categories.json" with { type: "json" };
import { record } from "./timetable-contracts.ts";
import type { Sight } from "./route.ts";

const diagnostics = createDiagnostics("web/guide");

// The compact snapshot omits repeated URI prefixes, property names and duplicate article titles.
export function decodeGuide(snapshot: unknown, curated: Sight[]): Sight[] {
  if (!record(snapshot)) throw new Error("Missing guide");
  const labels: Record<string, string> = kinds;
  const items = new Map(curated.map((s) => [s.qid, s]));
  let count = 0;
  for (const [kind, theme] of Object.entries(categories)) {
    const rows = snapshot[kind];
    if (rows === undefined) continue;
    if (!Array.isArray(rows)) throw new Error("Invalid category");
    for (const row of rows) {
      if (!Array.isArray(row)) throw new Error("Invalid sight");
      const [id, lat, lon, title, sitelinks, article] = row;
      if (
        !Number.isSafeInteger(id) ||
        id <= 0 ||
        !Number.isFinite(lat) ||
        !Number.isFinite(lon) ||
        Math.abs(lat) > 90 ||
        Math.abs(lon) > 180 ||
        typeof title !== "string" ||
        !title.trim() ||
        !Number.isSafeInteger(sitelinks) ||
        sitelinks < 0 ||
        (article !== 1 && typeof article !== "string")
      ) {
        throw new Error("Invalid sight fields");
      }
      count++;
      const qid = "Q" + id;
      const label = labels[kind];
      const existing = items.get(qid);
      if (existing && !existing.kind) items.set(qid, { ...existing, kind: label });
      if (!existing)
        items.set(qid, {
          kind: label,
          qid,
          lat,
          lon,
          title,
          sitelinks,
          theme,
          article: article === 1 ? title : article,
          commons: "",
          image: ""
        });
    }
  }
  if (!count) throw new Error("Empty guide");
  return [...items.values()];
}

export async function loadGuide(sources: string[], curated: Sight[], request: typeof fetch = fetch) {
  for (const url of sources) {
    try {
      const response = await request(url, { signal: AbortSignal.timeout(8000) });
      if (response.ok) return decodeGuide(await response.json(), curated);
      diagnostics.warn("Guide source unavailable", { status: response.status });
    } catch (error) {
      diagnostics.warn("Could not load guide source", { error: summarizeError(error) });
    }
  }
  return curated;
}

export function articleUrl(s: Sight) {
  if (s.page) return "https://en.wikipedia.org/?curid=" + s.page;
  return s.article
    ? "https://en.wikipedia.org/wiki/" + encodeURIComponent(s.article.replaceAll(" ", "_"))
    : null;
}
