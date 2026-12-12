export type Stop = [city: string, station: string, name: string, timezone: string, zone: string];
type Fare = [route: string, origin: string, destination: string, price: string, currency: string];
export interface Shard {
  stops: Stop[];
  services: string[];
  lines: [route: string, zone: string, agency: string, url: string, line: string][];
  trains: [line: number, calendar: number, number: string, calls: number[]][];
  fares: Fare[];
}
export interface Query {
  base: string;
  from: string;
  to: string;
  date: string;
  time: string;
  connections: boolean;
}
export interface Ride {
  from: Stop;
  to: Stop;
  depart: number;
  arrive: number;
  operator: string;
  url: string;
  train: string;
  fare?: string;
  id: string;
}
export interface Result {
  options: Ride[][];
  start: string;
  end: string;
  covered: boolean;
}
export const DAY = 86400000;
export const iso = (ms: number) => new Date(ms).toISOString().slice(0, 10);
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

// GTFS defines day zero as local noon minus twelve elapsed hours, even on DST days.
const bases = new Map<string, number>();
function serviceDay(day: number, zone: string) {
  const key = day + zone;
  if (!bases.has(key)) {
    const noon = day + DAY / 2;
    bases.set(key, day + noon - Date.parse(local(noon, zone).replace(" ", "T") + ":00Z"));
  }
  return bases.get(key)!;
}

export function collect(query: Query, start: string) {
  const day = Date.parse(query.date);

  const direct: Ride[][] = [];
  const first = new Map<string, Ride[]>(),
    last = new Map<string, Ride[]>();
  function add(map: Map<string, Ride[]>, id: string, ride: Ride) {
    if (!map.has(id)) map.set(id, []);
    map.get(id)!.push(ride);
  }
  function scan(data: Shard, file: string, calendarStart = start) {
    const offset = (day - Date.parse(calendarStart)) / DAY;
    const { stops, services, lines, fares } = data;
    for (const [index, [line, calendar, train, calls]] of data.trains.entries()) {
      const [route, zone, operator, url] = lines[line]!;
      const mask = services[calendar]!;
      for (let i = 0; i < calls.length - 3; i += 3) {
        const a = stops[calls[i]!]!;
        const outgoing = a[0] === query.from;
        if ((!outgoing && !query.connections) || calls[i + 2]! < 0 || a[0] === query.to) continue;
        for (let j = i + 3; j < calls.length; j += 3) {
          const b = stops[calls[j]!]!;
          const incoming = b[0] === query.to;
          if (
            (!incoming && (!query.connections || !outgoing)) ||
            a[0] === b[0] ||
            calls[j + 1]! <= calls[i + 2]!
          )
            continue;
          for (let d = -2; d <= (outgoing ? 1 : 2); d++) {
            if (mask[offset + d] !== "1") continue;
            const base = serviceDay(day + d * DAY, zone);
            const depart = base + calls[i + 2]! * 1000;
            if (outgoing) {
              const when = local(depart, a[3]);
              if (!when.startsWith(query.date) || when.slice(-5) < query.time) continue;
            } else if (depart < day - DAY / 2 || depart > day + DAY * 2.5) continue;
            const prices = new Set(
              fares
                .filter(([r, x, y]) => (!r || r === route) && x === a[4] && y === b[4])
                .map((f) => f[3] + " " + f[4])
            );
            const ride: Ride = {
              from: a,
              to: b,
              depart,
              arrive: base + calls[j + 1]! * 1000,
              operator,
              url,
              train,
              fare: prices.size === 1 ? [...prices][0] : undefined,
              id: file + "/" + index + "/" + d
            };
            if (outgoing && incoming) direct.push([ride]);
            else if (outgoing) add(first, b[1], ride);
            else add(last, a[1], ride);
          }
        }
      }
    }
  }
  function finish() {
    const all = direct.slice();
    for (const [station, starts] of first) {
      const ends = last.get(station);
      if (!ends) continue;
      ends.sort((a, b) => a.depart - b.depart);
      starts.sort((a, b) => a.arrive - b.arrive);
      let cursor = 0;
      for (const a of starts) {
        while (ends[cursor] && ends[cursor]!.depart < a.arrive + 15 * 60000) cursor++;
        const best = new Map<string, Ride>();
        for (let i = cursor; i < ends.length; i++) {
          const b = ends[i]!;
          if (b.depart > a.arrive + 180 * 60000) break;
          if (b.id === a.id || b.from[0] !== a.to[0]) continue;
          if ((best.get(b.operator)?.arrive ?? Infinity) > b.arrive) best.set(b.operator, b);
        }
        for (const b of best.values()) all.push([a, b]);
      }
    }
    const seen = new Set<string>();
    return all
      .sort(
        (a, b) =>
          a.at(-1)!.arrive - b.at(-1)!.arrive || a.length - b.length || b[0]!.depart - a[0]!.depart
      )
      .filter((option) => {
        const key = JSON.stringify(
          option.map((r) => [r.operator, r.train, r.depart, r.arrive, r.from[1], r.to[1]])
        );
        if (seen.has(key)) return false;
        seen.add(key);
        return true;
      });
  }
  return { scan, finish };
}
