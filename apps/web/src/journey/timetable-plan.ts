import { required } from "../lib/required.ts";
import { DAY, iso, type Query } from "./timetable.ts";
import type { Index } from "./timetable-contracts.ts";

interface Source {
  index: Index;
  root: string;
}

export function planShards(query: Query, sources: Source[]) {
  const { from, to, connections, date } = query;
  const byCity = new Map<string, number[]>();
  const ranges: [string, string][] = [];
  let size = 0;
  const offsets = sources.map(({ index, root }) => {
    const offset = size;
    size += index.files.length;
    const cities = index.cities;
    if (Object.hasOwn(cities, from) || Object.hasOwn(cities, to)) {
      ranges.push([iso(Date.parse(index.start) + 2 * DAY), iso(Date.parse(index.start) + (index.days - 3) * DAY)]);
    }
    // A transfer can cross release boundaries. Only those searches need
    // the intermediate cities from each source.
    for (const city of connections ? Object.keys(cities) : new Set([from, to])) {
      if (!Object.hasOwn(cities, city)) continue;
      const ids = byCity.get(city) ?? [];
      for (const id of required(cities[city], "city shards")) ids.push(offset + id);
      byCity.set(city, ids);
    }
    return { index, root, offset };
  });

  const origin = new Set(byCity.get(from));
  const destination = new Set(byCity.get(to));
  const start = ranges.map(([first]) => first).sort()[0] ?? date;
  const end = ranges.map(([, last]) => last).sort().at(-1) ?? date;
  const covered = origin.size > 0 && destination.size > 0;
  const files: { url: string; calendar: string }[] = [];
  if (!covered || date < start || date > end) return { files, start, end, covered };

  const relevant = new Set([...origin].filter(id => destination.has(id)));
  if (connections) {
    for (const [city, ids] of byCity) {
      if (city === from || city === to) continue;
      if (ids.some(id => origin.has(id)) && ids.some(id => destination.has(id))) {
        for (const id of ids) if (origin.has(id) || destination.has(id)) relevant.add(id);
      }
    }
  }
  offsets.reverse();
  for (const id of relevant) {
    const source = required(offsets.find(item => item.offset <= id), "timetable source");
    const file = required(source.index.files[id - source.offset], "timetable shard");
    files.push({ url: source.root + file, calendar: source.index.start });
  }
  return { files, start, end, covered };
}
