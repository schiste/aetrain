import { productionData } from "../config/env.ts";
import { planShards } from "../journey/timetable-plan.ts";
import { collect, type Result } from "../journey/timetable.ts";
import { isIndex, isQuery, isShard } from "../journey/timetable-contracts.ts";

async function load<T>(url: string, validate: (data: unknown) => data is T): Promise<T> {
  const response = await fetch(url);
  if (!response.ok) throw new Error("Missing timetable");
  const data: unknown = await response.json();
  if (!validate(data)) throw new Error("Invalid timetable");
  return data;
}
async function loadIndex(source: "base" | "regional", url: string) {
  try {
    return await load(url, isIndex);
  } catch (error) {
    // No diagnostics relay on this worker. Keep the error local and omit URLs and user input.
    console.warn("[aetrain][journey] Timetable index unavailable", {
      source, error: error instanceof Error ? error.name : "Unknown error"
    });
    return null;
  }
}

async function search(q: unknown): Promise<Result> {
  if (!isQuery(q)) throw new Error("Invalid timetable request");
  const [base, regional] = await Promise.all([
    loadIndex("base", q.base + "index.json"),
    productionData ? loadIndex("regional", "/regional/index.json") : null
  ]);
  if (!base && !regional) throw new Error("Missing schedules");
  const sources = [];
  if (base) sources.push({ index: base, root: q.base });
  if (regional) sources.push({ index: regional, root: "/regional/" });
  const { files, start, end, covered } = planShards(q, sources);
  if (!files.length) return { options: [], start, end, covered };
  const result = collect(q, start);
  const count = files.length;
  let done = 0;
  async function run() {
    while (files.length) {
      const next = files.pop();
      if (!next) break;
      const { url: file, calendar } = next;
      result.scan(await load(file, isShard), file.slice(file.lastIndexOf("/") + 1), calendar);
      self.postMessage({ progress: ++done, total: count });
    }
  }
  await Promise.all([run(), run(), run()]);
  return { options: result.finish(), start, end, covered };
}
self.onmessage = (event: MessageEvent<unknown>) => {
  search(event.data)
    .then((result) => self.postMessage({ result }))
    .catch((error: unknown) => {
      console.error("[aetrain][journey] Timetable search failed", {
        error: error instanceof Error ? error.name : "Unknown error"
      });
      self.postMessage({ error: true });
    })
    .catch((error: unknown) => self.reportError(error));
};
