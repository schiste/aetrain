import { required } from "../lib/required.ts";
import { dijkstraAllIndexed, haversine } from "../engine/planner-core.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";
import type { PlannerAdjacencyEntry, PlannerModelMetadata } from "../types/planner-engine.ts";

export interface Sight {
  kind?: string;
  editions?: number;
  sitelinks?: number;
  article?: string;
  commons: string;
  qid: string;
  title: string;
  lat: number;
  lon: number;
  theme: string;
  image: string;
  page?: number;
}
export type Nearby = Sight & { km: number };

export function guide(cities: PlannerCity[], sights: Sight[]) {
  // At European latitudes, six km fits the neighbouring 0.1° × 0.25° cells.
  // Compute a conservative longitude bound for the northernmost stops.
  const grid = new Map<number, Sight[]>();
  const key = (y: number, x: number) => y * 2048 + x;
  for (const s of sights) {
    const k = key(Math.floor(s.lat * 10), Math.floor(s.lon * 4));
    const cell = grid.get(k);
    if (cell) cell.push(s);
    else grid.set(k, [s]);
  }
  const byCity = new Map<string, Nearby[]>();
  for (const city of cities) {
    const y = Math.floor(city.lat * 10),
      x = Math.floor(city.lon * 4);
    const radius = Math.ceil(0.22 / Math.cos(((Math.abs(city.lat) + 0.06) * Math.PI) / 180));
    const found: Nearby[] = [];
    for (let i = y - 1; i <= y + 1; i++)
      for (let j = x - radius; j <= x + radius; j++) {
        const cell = grid.get(key(i, j));
        if (!cell) continue;
        for (const sight of cell) {
          const km = haversine(sight, city);
          if (km <= 6) found.push({ ...sight, km });
        }
      }
    if (found.length)
      byCity.set(
        city.id,
        found.sort((a, b) => a.km - b.km || a.qid.localeCompare(b.qid))
      );
  }
  return byCity;
}

// Editorial fit, not a review rating. Cap edition counts to limit popularity bias.
export function sightScore(place: Nearby, theme: string, saved: Set<string>) {
  const coverage = Math.min(30, Math.round(5 * Math.log2(1 + (place.sitelinks ?? place.editions ?? 0))));
  const distance = Math.max(0, 30 - Math.round(5 * place.km));
  const interest = theme === place.theme ? 20 : 0;
  const bookmark = saved.has(place.qid) ? 20 : 0;
  return { coverage, distance, interest, bookmark, total: coverage + distance + interest + bookmark };
}

export function score(places: Nearby[], extra: number, theme: string, saved: Set<string>) {
  const themes = new Set(places.map((p) => p.theme));
  const variety = Math.min(20, themes.size * 5);
  const choice = Math.min(25, places.length * 5);
  const match = theme
    ? themes.has(theme)
      ? 20
      : 0
    : Math.min(
        20,
        Math.round(3 * Math.log2(1 + Math.max(0, ...places.map((p) => p.sitelinks ?? p.editions ?? 0))))
      );
  const proximity = Math.max(0, 10 - Math.round((places[0]?.km ?? 6) * 2));
  const time = Math.max(0, 15 - Math.ceil(extra / 8));
  const favourite = places.some((p) => saved.has(p.qid)) ? 10 : 0;
  return {
    total: variety + choice + match + proximity + time + favourite,
    variety,
    choice,
    match,
    proximity,
    time,
    favourite
  };
}

// Use the same map travel times and undirected connections as the planner.
// A tree costs ~235 KB on the Europe snapshot. Keep the cache local to the dialog.
export function network(graph: PlannerModelMetadata) {
  const ids = new Map(graph.cities.map((c, i) => [c.id, i]));
  const adj: PlannerAdjacencyEntry[][] = graph.cities.map(() => []);
  for (const edge of graph.edges) {
    const a = required(ids.get(edge.from), "edge origin");
    const b = required(ids.get(edge.to), "edge destination");
    required(adj[a], "origin adjacency").push({ toIndex: b, t: edge.minutes });
    required(adj[b], "destination adjacency").push({ toIndex: a, t: edge.minutes });
  }
  const cache = new Map<number, Float64Array>();
  return (from: string, to: string) => {
    const a = ids.get(from);
    const b = ids.get(to);
    if (a === undefined || b === undefined) return Infinity;
    const reverse = cache.get(b);
    if (reverse) return required(reverse[a], "reverse distance");
    let distances = cache.get(a);
    if (!distances) {
      if (cache.size >= 14) {
        const oldest = cache.keys().next();
        if (!oldest.done) cache.delete(oldest.value);
      }
      distances = dijkstraAllIndexed(adj, a, 0);
      cache.set(a, distances);
    }
    return required(distances[b], "route distance");
  };
}

type Travel = (from: string, to: string) => number;
function total(trip: string[], travel: Travel) {
  return trip.slice(1).reduce((sum, to, i) => sum + travel(required(trip[i], "leg origin"), to), 0);
}

// Held–Karp with fixed endpoints. Keep each occurrence of a repeated city.
export function optimize(trip: string[], travel: Travel) {
  const via = trip.slice(1, -1);
  if (via.length < 2 || via.length > 10) return null;
  const origin = required(trip[0], "trip origin");
  const destination = required(trip.at(-1), "trip destination");
  const memo = new Map<number, { time: number; next: number }>();
  function visit(i: number, mask: number): number {
    const current = required(trip[i], "trip stop");
    if (!mask) return current === destination ? Infinity : travel(current, destination);
    const key = mask * 16 + i;
    const cached = memo.get(key);
    if (cached) return cached.time;
    let time = Infinity,
      next = -1;
    for (const [n, stop] of via.entries()) {
      if (!(mask & (1 << n)) || current === stop) continue;
      const cost = travel(current, stop) + visit(n + 1, mask ^ (1 << n));
      if (cost < time) {
        time = cost;
        next = n;
      }
    }
    memo.set(key, { time, next });
    return time;
  }
  let mask = (1 << via.length) - 1,
    i = 0;
  const time = visit(0, mask);
  const original = total(trip, travel);
  if (!Number.isFinite(original) || time >= original) return null;
  const order = [origin];
  while (mask) {
    const n = required(memo.get(mask * 16 + i), "optimal route").next;
    order.push(required(via[n], "intermediate stop"));
    mask ^= 1 << n;
    i = n + 1;
  }
  return { order: [...order, destination], saving: original - time };
}
