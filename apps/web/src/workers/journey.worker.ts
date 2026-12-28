import { productionData } from "../config/env.ts";
import { required } from "../lib/required.ts";
import { collect, DAY, iso, type Result } from "../journey/timetable.ts";
import { isIndex, isQuery, isShard, type Index } from "../journey/timetable-contracts.ts";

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
  const index: Index = { files: [], cities: Object.create(null), start: "", days: 0 };
  const calendars: string[] = [];
  const ranges: [string, string][] = [];
  const { from, to } = q;
  function append(source: Index, root: string) {
    const offset = index.files.length;
    for (const file of source.files) {
      calendars.push(source.start);
      index.files.push(root + file);
    }
    for (const [city, files] of Object.entries(source.cities)) {
      (index.cities[city] ??= []).push(...files.map((i) => i + offset));
    }
    if (Object.hasOwn(source.cities, from) || Object.hasOwn(source.cities, to)) {
      ranges.push([
        iso(Date.parse(source.start) + 2 * DAY),
        iso(Date.parse(source.start) + (source.days - 3) * DAY)
      ]);
    }
  }
  if (base) append(base, q.base);
  if (regional) append(regional, "/regional/");
  const a = index.cities[q.from] ?? [],
    b = new Set(index.cities[q.to] ?? []);
  const start = ranges.map((r) => r[0]).sort()[0] ?? q.date;
  const end =
    ranges
      .map((r) => r[1])
      .sort()
      .at(-1) ?? q.date;
  const covered = !!a.length && !!b.size;
  if (!covered || q.date < start || q.date > end) return { options: [], start, end, covered };
  // Only shards with a potential common transfer city need to cross the network.
  const relevant = new Set(a.filter((i) => b.has(i)));
  if (q.connections) {
    const origin = new Set(a);
    for (const [city, indices] of Object.entries(index.cities)) {
      if (city === q.from || city === q.to) continue;
      if (indices.some((i) => origin.has(i)) && indices.some((i) => b.has(i))) {
        for (const i of indices) if (origin.has(i) || b.has(i)) relevant.add(i);
      }
    }
  }
  const files = [...relevant];
  const result = collect(q, start);
  const count = files.length;
  let done = 0;
  async function run() {
    while (files.length) {
      const id = files.pop();
      if (id === undefined) break;
      const file = required(index.files[id], "timetable shard");
      const calendar = required(calendars[id], "timetable calendar");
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
