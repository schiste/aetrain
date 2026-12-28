import { productionData } from "../config/env.ts";
import { collect, DAY, iso, type Query, type Result, type Shard } from "../journey/timetable.ts";

interface Index {
  start: string;
  days: number;
  files: string[];
  cities: Record<string, number[]>;
}
async function load<T>(url: string): Promise<T> {
  const response = await fetch(url);
  if (!response.ok) throw new Error("Missing timetable");
  return response.json();
}
async function search(q: Query): Promise<Result> {
  const [base, regional] = await Promise.all([
    load<Index>(q.base + "index.json").catch(() => null),
    productionData ? load<Index>("/regional/index.json").catch(() => null) : null
  ]);
  if (!base && !regional) throw new Error("Missing schedules");
  const index: Index = { files: [], cities: Object.create(null), start: "", days: 0 };
  const calendars: string[] = [];
  const ranges: [string, string][] = [];
  function append(source: Index, root: string) {
    const offset = index.files.length;
    for (const file of source.files) {
      calendars.push(source.start);
      index.files.push(root + file);
    }
    for (const [city, files] of Object.entries(source.cities)) {
      (index.cities[city] ??= []).push(...files.map((i) => i + offset));
    }
    if (source.cities[q.from] || source.cities[q.to]) {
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
      const id = files.pop()!;
      const file = index.files[id]!;
      result.scan(await load<Shard>(file), file.split("/").pop()!, calendars[id]!);
      self.postMessage({ progress: ++done, total: count });
    }
  }
  await Promise.all([run(), run(), run()]);
  return { options: result.finish(), start, end, covered };
}
self.onmessage = (event: MessageEvent<Query>) => {
  search(event.data)
    .then((result) => self.postMessage({ result }))
    .catch(() => self.postMessage({ error: true }));
};
