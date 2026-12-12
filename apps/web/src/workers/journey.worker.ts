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
  const index = await load<Index>(q.base + "index.json");
  const a = index.cities[q.from] ?? [],
    b = new Set(index.cities[q.to] ?? []);
  const start = iso(Date.parse(index.start) + 2 * DAY);
  const end = iso(Date.parse(index.start) + (index.days - 3) * DAY);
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
  const result = collect(q, index.start);
  const count = files.length;
  let done = 0;
  async function run() {
    while (files.length) {
      const file = index.files[files.pop()!]!;
      result.scan(await load<Shard>(q.base + file), file);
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
