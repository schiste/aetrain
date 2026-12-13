import {
  decodeRawEdgeGeometriesById,
  decodeRawEdgeGeometryLods,
  geometryKey
} from "../data/production-adapter.ts";
import { makeRouteKey, parseRouteKey } from "../data/route-keys.ts";
import type {
  GeoPoint,
  PlannerArtifacts,
  PlannerCity,
  PlannerRouteData,
  RawEdgeGeometries,
  RoutePair,
  SearchIndexEntry
} from "../types/planner-dataset.ts";
import {
  createHopResolver,
  edgeChanges,
  sanitizePenalty
} from "./planner-hops.ts";
import type {
  PlannerAdjacencyEntry,
  PlannerEdge,
  PlannerModel,
  PlannerModelOptions,
  PlannerReachableDistances,
  PlannerRouteResult,
  PlannerSearchIndexEntry,
  PlannerSegment,
  PlannerSuggestion,
  PlannerTripPlan
} from "../types/planner-engine.ts";

interface PlannerGraph {
  adjacency: PlannerAdjacencyEntry[][];
  cities: PlannerCity[];
  cityIndexById: Map<string, number>;
  cityMap: Record<string, PlannerCity>;
  edges: PlannerEdge[];
  invalidRouteKeys: string[];
  searchIndex: PlannerSearchIndexEntry[];
}

interface DijkstraIndexedResult {
  /** Optimised cost (minutes + penalty * changes). */
  distance: number;
  pathIndexes: number[];
  /** Embedded changes of each path edge. */
  legChanges: number[];
}

interface MinHeapItem {
  distance: number;
  node: number;
}

interface MinHeap {
  isEmpty(): boolean;
  pop(): MinHeapItem | null;
  push(node: number, distance: number): void;
}

interface DeriveTripContext {
  dijkstra(startId: string, endId: string): PlannerRouteResult | null;
  dijkstraAll(startId: string): PlannerReachableDistances;
  findInterestingStops(
    segments: (PlannerSegment | null)[],
    tripIds: string[]
  ): PlannerSuggestion[];
}

export function escapeHtml(value: unknown): string {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

export function formatMinutes(minutes: number | null | undefined): string {
  if (minutes !== 0 && !minutes) {
    return "—";
  }

  const hours = Math.floor(minutes / 60);
  const remainder = minutes % 60;

  if (hours > 0) {
    return remainder > 0 ? `${hours}h${String(remainder).padStart(2, "0")}` : `${hours}h`;
  }

  return `${remainder}min`;
}

export function formatPopulation(population: number): string {
  if (population >= 1_000_000) {
    return `${(population / 1_000_000).toFixed(1)}M`;
  }

  return `${Math.round(population / 1_000)}k`;
}

export function haversine(a: GeoPoint, b: GeoPoint): number {
  const radiusKm = 6371;
  const dLat = ((b.lat - a.lat) * Math.PI) / 180;
  const dLon = ((b.lon - a.lon) * Math.PI) / 180;
  const x =
    Math.sin(dLat / 2) * Math.sin(dLat / 2) +
    Math.cos((a.lat * Math.PI) / 180) *
      Math.cos((b.lat * Math.PI) / 180) *
      Math.sin(dLon / 2) *
      Math.sin(dLon / 2);

  return radiusKm * 2 * Math.atan2(Math.sqrt(x), Math.sqrt(1 - x));
}

export function buildPlannerGraph(
  cities: PlannerCity[],
  routeData: PlannerRouteData,
  options: PlannerArtifacts = {}
): PlannerGraph {
  const cityMap: Record<string, PlannerCity> = Object.create(null) as Record<
    string,
    PlannerCity
  >;
  const cityIndexById = new Map<string, number>();
  cities.forEach((city, index) => {
    if (cityIndexById.has(city.id)) {
      // Mirrors the Rust PlannerGraph::new DuplicateCityId error.
      throw new Error(`duplicate city id: ${city.id}`);
    }
    if (
      !Number.isFinite(city.lat) ||
      !Number.isFinite(city.lon) ||
      Math.abs(city.lat) > 90 ||
      Math.abs(city.lon) > 180
    ) {
      throw new Error(`city ${city.id} has a non-finite or out-of-range lat/lon`);
    }
    cityMap[city.id] = city;
    cityIndexById.set(city.id, index);
  });
  const adjacency: PlannerAdjacencyEntry[][] = Array.from(
    { length: cities.length },
    () => []
  );
  const edges: PlannerEdge[] = [];
  const invalidRouteKeys: string[] = [];

  if (Array.isArray(options.routePairs) && options.routePairs.length > 0) {
    for (const routePair of options.routePairs) {
      addRoute(
        routePair.from,
        routePair.to,
        routePair.minutes,
        makeRouteKey(routePair.from, routePair.to),
        routePair.geometry,
        routePair.isStubGeometry === true,
        routePair
      );
    }
  } else {
    for (const [routeKey, travelMinutes] of Object.entries(routeData || {})) {
      const endpoints = parseRouteKey(routeKey);
      if (!endpoints) {
        invalidRouteKeys.push(routeKey);
        continue;
      }

      // routeData-only entries have no geometry at all; treat them as stubs
      // so the map surface culls the implicit straight-line render.
      addRoute(endpoints[0], endpoints[1], travelMinutes, routeKey, undefined, true);
    }
  }

  const searchIndex = createSearchIndex(cities, options.searchIndex);

  return {
    adjacency,
    cities,
    cityIndexById,
    cityMap,
    edges,
    invalidRouteKeys,
    searchIndex
  };

  function addRoute(
    fromId: string,
    toId: string,
    travelMinutes: number,
    routeKey: string,
    geometry?: GeoPoint[],
    isStubGeometry: boolean = false,
    attributes?: Pick<RoutePair, "changes" | "serviceClass" | "night" | "direct">
  ): void {
    const fromIndex = cityIndexById.get(fromId);
    const toIndex = cityIndexById.get(toId);
    if (fromIndex === undefined || toIndex === undefined || fromIndex === toIndex) {
      invalidRouteKeys.push(routeKey);
      return;
    }

    const fromAdj = adjacency[fromIndex];
    const toAdj = adjacency[toIndex];
    if (!fromAdj || !toAdj) {
      return;
    }

    const changes =
      typeof attributes?.changes === "number" ? edgeChanges(attributes.changes) : undefined;
    fromAdj.push({ changes, geometry, isStubGeometry, t: travelMinutes, toIndex });
    toAdj.push({
      changes,
      geometry: reverseGeometry(geometry),
      isStubGeometry,
      t: travelMinutes,
      toIndex: fromIndex
    });
    edges.push({
      changes,
      direct: attributes?.direct,
      from: fromId,
      fromIndex,
      geometry,
      isStubGeometry,
      key: routeKey,
      minutes: travelMinutes,
      night: attributes?.night,
      serviceClass: attributes?.serviceClass,
      to: toId,
      toIndex
    });
  }
}

export function deriveTripPlan(
  model: DeriveTripContext,
  trip: string[]
): PlannerTripPlan {
  const segments: (PlannerSegment | null)[] = [];
  for (let index = 0; index < trip.length - 1; index += 1) {
    const from = trip[index];
    const to = trip[index + 1];
    if (from === undefined || to === undefined) {
      segments.push(null);
      continue;
    }
    segments.push(model.dijkstra(from, to));
  }

  const distFromLast: PlannerReachableDistances =
    trip.length >= 1 ? model.dijkstraAll(trip[trip.length - 1] as string) : {};

  return {
    distFromLast,
    segments,
    suggestions: model.findInterestingStops(segments, trip)
  };
}

interface SearchCitiesArgs {
  query: string;
  limit?: number;
}

export function searchCities(
  citiesOrModel: PlannerCity[] | { searchIndex?: PlannerSearchIndexEntry[]; cities?: PlannerCity[] },
  { query, limit = 14 }: SearchCitiesArgs
): PlannerCity[] {
  const normalizedQuery = normalizeSearchQuery(query);
  if (!normalizedQuery) {
    return [];
  }

  const searchIndex = Array.isArray(citiesOrModel)
    ? createSearchIndex(citiesOrModel)
    : citiesOrModel.searchIndex || createSearchIndex(citiesOrModel.cities || []);

  return rankSearchMatches(searchIndex, normalizedQuery, limit);
}

/**
 * Match quality: 0 = exact name/alias, 1 = name/alias prefix, 2 = any other
 * substring match (name, alias, country, combined text). Mirrors
 * `search_rank` in aetrain-routing/src/planner.rs.
 */
function searchRank(entry: PlannerSearchIndexEntry, query: string): number | null {
  const name = entry.cityNameNormalized;
  if (name === query) return 0;
  let prefix = name.startsWith(query);
  let partial = name.includes(query);
  for (const alias of entry.aliasesNormalized) {
    if (alias === query) return 0;
    prefix ||= alias.startsWith(query);
    partial ||= alias.includes(query);
  }
  if (prefix) return 1;
  return partial || entry.countryNormalized.includes(query) || entry.searchText.includes(query) ? 2 : null;
}

function compareCodepoints(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function rankSearchMatches(
  searchIndex: PlannerSearchIndexEntry[],
  normalizedQuery: string,
  limit: number
): PlannerCity[] {
  const ranked: { rank: number; city: PlannerCity }[] = [];
  for (const entry of searchIndex) {
    const rank = searchRank(entry, normalizedQuery);
    if (rank !== null) {
      ranked.push({ rank, city: entry.city });
    }
  }
  // Same order as the Rust engine: match rank, then interest DESC,
  // population DESC, name ASC, id ASC.
  ranked.sort(
    (left, right) =>
      left.rank - right.rank ||
      right.city.interest - left.city.interest ||
      right.city.pop - left.city.pop ||
      compareCodepoints(left.city.name, right.city.name) ||
      compareCodepoints(left.city.id, right.city.id)
  );
  return ranked.slice(0, limit).map((match) => match.city);
}

export function createPlannerModel(
  cities: PlannerCity[],
  routeData: PlannerRouteData,
  options: PlannerArtifacts & PlannerModelOptions = {}
): PlannerModel {
  const {
    adjacency,
    cityIndexById,
    cityMap,
    edges,
    invalidRouteKeys,
    searchIndex
  } = buildPlannerGraph(cities, routeData, options);
  let transferPenaltyMin = sanitizePenalty(options.transferPenaltyMin);
  const hopResolver = createHopResolver(edges);

  function dijkstra(startId: string, endId: string): PlannerRouteResult | null {
    // Unknown ids yield null even when start === end (parity with the Rust
    // PlannerGraph::shortest_path).
    const startIndex = cityIndexById.get(startId);
    const endIndex = cityIndexById.get(endId);
    if (startIndex === undefined || endIndex === undefined) {
      return null;
    }
    if (startIndex === endIndex) {
      return { time: 0, path: [startId], cost: 0, changes: 0, legChanges: [], hops: [] };
    }

    const result = dijkstraIndexed(adjacency, startIndex, endIndex, transferPenaltyMin);
    if (!result) {
      return null;
    }

    const path = result.pathIndexes.map((index) => {
      const city = cities[index];
      if (!city) throw new Error(`Missing city at index ${index}`);
      return city.id;
    });
    const changes = result.legChanges.reduce((sum, value) => sum + value, 0);
    return {
      geometry: buildPathGeometry(result.pathIndexes),
      path,
      // Pure travel minutes; the penalty only shapes the optimised cost.
      time: result.distance - transferPenaltyMin * changes,
      cost: result.distance,
      changes,
      legChanges: result.legChanges,
      hops: hopResolver.resolve(path, transferPenaltyMin)
    };
  }

  function dijkstraAll(startId: string): PlannerReachableDistances {
    const startIndex = cityIndexById.get(startId);
    if (startIndex === undefined) {
      return {};
    }

    const distances = dijkstraAllIndexed(adjacency, startIndex, transferPenaltyMin);
    const result: PlannerReachableDistances = {};
    for (let index = 0; index < distances.length; index += 1) {
      const distance = distances[index];
      if (distance === undefined || !Number.isFinite(distance)) {
        continue;
      }
      const city = cities[index];
      if (!city) continue;
      result[city.id] = distance;
    }

    return result;
  }

  function findInterestingStops(
    segments: (PlannerSegment | null)[],
    tripIds: string[]
  ): PlannerSuggestion[] {
    const suggestions: PlannerSuggestion[] = [];
    const tripSet = new Set(tripIds);

    for (let segmentIndex = 0; segmentIndex < segments.length; segmentIndex += 1) {
      const segment = segments[segmentIndex];
      if (!segment?.path || segment.path.length <= 2) {
        continue;
      }

      for (let pathIndex = 1; pathIndex < segment.path.length - 1; pathIndex += 1) {
        const id = segment.path[pathIndex];
        if (id === undefined || tripSet.has(id)) {
          continue;
        }

        const city = cityMap[id];
        if (!city || city.interest < 7) {
          continue;
        }

        suggestions.push({ id, city, afterStop: segmentIndex, detourMin: 0 });
      }

      const fromId = segment.path[0];
      const toId = segment.path[segment.path.length - 1];
      if (fromId === undefined || toId === undefined) {
        continue;
      }
      const from = cityMap[fromId];
      const to = cityMap[toId];
      if (!from || !to) {
        continue;
      }

      const routeSet = new Set(segment.path);
      for (const city of cities) {
        if (city.interest < 7 || routeSet.has(city.id) || tripSet.has(city.id)) {
          continue;
        }

        if (suggestions.some((suggestion) => suggestion.id === city.id)) {
          continue;
        }

        const midPoint = { lat: (from.lat + to.lat) / 2, lon: (from.lon + to.lon) / 2 };
        const distToMid = haversine(city, midPoint);
        const routeLen = haversine(from, to);
        if (distToMid >= routeLen * 0.4 || distToMid >= 120) {
          continue;
        }

        const toCandidate = dijkstra(fromId, city.id);
        const fromCandidate = dijkstra(city.id, toId);
        if (!toCandidate || !fromCandidate) {
          continue;
        }

        const detour = toCandidate.time + fromCandidate.time - segment.time;
        if (detour > 0 && detour < 180) {
          suggestions.push({ id: city.id, city, afterStop: segmentIndex, detourMin: detour });
        }
      }
    }

    const seen = new Set<string>();
    return suggestions
      .filter((suggestion) => {
        if (seen.has(suggestion.id)) {
          return false;
        }

        seen.add(suggestion.id);
        return true;
      })
      .sort((left, right) => {
        return right.city.interest - left.city.interest || left.detourMin - right.detourMin;
      });
  }

  function augmentGeometry(rawEdgeGeometries: RawEdgeGeometries): PlannerEdge[] {
    const geometryById = decodeRawEdgeGeometriesById(rawEdgeGeometries);
    const lodById = decodeRawEdgeGeometryLods(rawEdgeGeometries);

    // Edges that received a real polyline this call. Mirrors the wasm adapter:
    // the worker echoes only these back, not the whole edge array.
    const touchedEdges: PlannerEdge[] = [];

    for (const edge of edges) {
      const directGeometry = geometryById.get(geometryKey(edge.from, edge.to));
      if (directGeometry) {
        edge.geometry = directGeometry;
        edge.isStubGeometry = false;
        edge.geometryLod = lodById.get(geometryKey(edge.from, edge.to));
        touchedEdges.push(edge);
        const fromAdj = adjacency[edge.fromIndex];
        if (fromAdj) {
          for (const entry of fromAdj) {
            if (entry.toIndex === edge.toIndex) {
              entry.geometry = directGeometry;
              entry.isStubGeometry = false;
              break;
            }
          }
        }
        const toAdj = adjacency[edge.toIndex];
        if (toAdj) {
          const reversed = reverseGeometry(directGeometry);
          for (const entry of toAdj) {
            if (entry.toIndex === edge.fromIndex) {
              entry.geometry = reversed;
              entry.isStubGeometry = false;
              break;
            }
          }
        }
      } else {
        const reverseGeo = geometryById.get(geometryKey(edge.to, edge.from));
        if (reverseGeo) {
          const forward = reverseGeometry(reverseGeo);
          if (forward) {
            edge.geometry = forward;
            edge.isStubGeometry = false;
            edge.geometryLod = lodById.get(geometryKey(edge.to, edge.from));
            touchedEdges.push(edge);
            const fromAdj = adjacency[edge.fromIndex];
            if (fromAdj) {
              for (const entry of fromAdj) {
                if (entry.toIndex === edge.toIndex) {
                  entry.geometry = forward;
                  entry.isStubGeometry = false;
                  break;
                }
              }
            }
          }
          const toAdj = adjacency[edge.toIndex];
          if (toAdj) {
            for (const entry of toAdj) {
              if (entry.toIndex === edge.fromIndex) {
                entry.geometry = reverseGeo;
                entry.isStubGeometry = false;
                break;
              }
            }
          }
        }
      }
    }

    return touchedEdges;
  }

  function releaseGeometry(pairs: ReadonlyArray<readonly [string, string]>): PlannerEdge[] {
    const keys = new Set<string>();
    for (const [from, to] of pairs) {
      keys.add(geometryKey(from, to));
      keys.add(geometryKey(to, from));
    }
    const touchedEdges: PlannerEdge[] = [];
    for (const edge of edges) {
      if (!keys.has(geometryKey(edge.from, edge.to))) {
        continue;
      }
      const fromCity = cityMap[edge.from];
      const toCity = cityMap[edge.to];
      if (!fromCity || !toCity) {
        continue;
      }
      const stub: GeoPoint[] = [
        { lat: fromCity.lat, lon: fromCity.lon },
        { lat: toCity.lat, lon: toCity.lon }
      ];
      edge.geometry = stub;
      edge.isStubGeometry = true;
      touchedEdges.push(edge);
      for (const entry of adjacency[edge.fromIndex] ?? []) {
        if (entry.toIndex === edge.toIndex) {
          entry.geometry = stub;
          entry.isStubGeometry = true;
          break;
        }
      }
      for (const entry of adjacency[edge.toIndex] ?? []) {
        if (entry.toIndex === edge.fromIndex) {
          entry.geometry = reverseGeometry(stub);
          entry.isStubGeometry = true;
          break;
        }
      }
    }
    return touchedEdges;
  }

  return {
    adjacency,
    augmentGeometry,
    releaseGeometry,
    cities,
    cityIndexById,
    cityMap,
    deriveTripPlan(trip: string[]): PlannerTripPlan {
      return deriveTripPlan(
        {
          dijkstra,
          dijkstraAll,
          findInterestingStops
        },
        trip
      );
    },
    dijkstra,
    dijkstraAll,
    edges,
    findInterestingStops,
    invalidRouteKeys,
    searchCities(query: string, limit?: number): PlannerCity[] {
      return searchCities({ cities, searchIndex }, { query, limit });
    },
    searchIndex,
    get transferPenaltyMin(): number {
      return transferPenaltyMin;
    },
    setTransferPenalty(minutes: number): void {
      transferPenaltyMin = sanitizePenalty(minutes);
    }
  };

  function buildPathGeometry(pathIndexes: number[]): GeoPoint[] {
    const merged: GeoPoint[] = [];
    for (let index = 1; index < pathIndexes.length; index += 1) {
      const fromIndex = pathIndexes[index - 1];
      const toIndex = pathIndexes[index];
      if (fromIndex === undefined || toIndex === undefined) continue;
      const fromAdj = adjacency[fromIndex];
      const fromCity = cities[fromIndex];
      const toCity = cities[toIndex];
      if (!fromAdj || !fromCity || !toCity) continue;
      const edge = fromAdj.find((candidate) => candidate.toIndex === toIndex);
      const segmentGeometry: GeoPoint[] =
        edge?.geometry ||
        [
          { lat: fromCity.lat, lon: fromCity.lon },
          { lat: toCity.lat, lon: toCity.lon }
        ];
      appendGeometry(merged, segmentGeometry);
    }
    return merged;
  }
}

function normalizeSearchQuery(query: unknown): string {
  return String(query || "")
    .normalize("NFKD")
    .replaceAll(/\p{Diacritic}/gu, "")
    .toLowerCase()
    .trim();
}

export function createSearchIndex(
  cities: PlannerCity[],
  searchEntries?: SearchIndexEntry[]
): PlannerSearchIndexEntry[] {
  if (Array.isArray(searchEntries) && searchEntries.length > 0) {
    return searchEntries
      .map((entry): PlannerSearchIndexEntry | null => {
        const city = cities[entry.cityIndex];
        if (!city) return null;
        return {
          city,
          cityNameNormalized: entry.cityNameNormalized,
          countryNormalized: entry.countryNormalized,
          aliasesNormalized: entry.aliasesNormalized ?? [],
          searchText: entry.searchText
        };
      })
      .filter((entry): entry is PlannerSearchIndexEntry => entry !== null);
  }

  return [...cities]
    .sort((left, right) => {
      return right.interest - left.interest || right.pop - left.pop || left.name.localeCompare(right.name) || left.id.localeCompare(right.id);
    })
    .map((city): PlannerSearchIndexEntry => {
      const cityNameNormalized = normalizeSearchQuery(city.name);
      const countryNormalized = normalizeSearchQuery(city.country);
      return {
        city,
        cityNameNormalized,
        countryNormalized,
        aliasesNormalized: [],
        searchText: `${cityNameNormalized} ${countryNormalized}`
      };
    });
}

function reverseGeometry(geometry: GeoPoint[] | undefined): GeoPoint[] | undefined {
  if (!Array.isArray(geometry)) {
    return geometry;
  }
  return [...geometry].reverse();
}

function appendGeometry(target: GeoPoint[], segment: GeoPoint[]): GeoPoint[] {
  if (!Array.isArray(segment) || segment.length === 0) {
    return target;
  }

  for (const point of segment) {
    const last = target[target.length - 1];
    if (last && last.lat === point.lat && last.lon === point.lon) {
      continue;
    }
    target.push(point);
  }

  return target;
}

function dijkstraIndexed(
  adjacency: PlannerAdjacencyEntry[][],
  startIndex: number,
  endIndex: number,
  transferPenaltyMin: number
): DijkstraIndexedResult | null {
  const distance = new Float64Array(adjacency.length);
  distance.fill(Number.POSITIVE_INFINITY);
  const previous = new Int32Array(adjacency.length);
  previous.fill(-1);
  const previousChanges = new Int32Array(adjacency.length);
  const visited = new Uint8Array(adjacency.length);
  const queue = createMinHeap();

  distance[startIndex] = 0;
  queue.push(startIndex, 0);

  while (!queue.isEmpty()) {
    const current = queue.pop();
    if (!current || visited[current.node]) {
      continue;
    }

    visited[current.node] = 1;
    if (current.node === endIndex) {
      break;
    }

    const neighbors = adjacency[current.node];
    if (!neighbors) continue;
    for (const edge of neighbors) {
      const currentDistance = distance[current.node];
      if (currentDistance === undefined) continue;
      const changes = edgeChanges(edge.changes);
      const alt = currentDistance + edge.t + transferPenaltyMin * changes;
      const neighborDistance = distance[edge.toIndex];
      if (neighborDistance === undefined || alt >= neighborDistance) {
        continue;
      }

      distance[edge.toIndex] = alt;
      previous[edge.toIndex] = current.node;
      previousChanges[edge.toIndex] = changes;
      queue.push(edge.toIndex, alt);
    }
  }

  const endDistance = distance[endIndex];
  if (endDistance === undefined || !Number.isFinite(endDistance)) {
    return null;
  }

  const pathIndexes: number[] = [];
  const legChanges: number[] = [];
  for (let cursor = endIndex; cursor >= 0; cursor = previous[cursor] ?? -1) {
    pathIndexes.unshift(cursor);
    if (cursor === startIndex) {
      break;
    }
    legChanges.unshift(previousChanges[cursor] ?? 0);
  }

  return {
    distance: endDistance,
    pathIndexes,
    legChanges
  };
}

export function dijkstraAllIndexed(
  adjacency: PlannerAdjacencyEntry[][],
  startIndex: number,
  transferPenaltyMin: number
): Float64Array {
  const distance = new Float64Array(adjacency.length);
  distance.fill(Number.POSITIVE_INFINITY);
  const visited = new Uint8Array(adjacency.length);
  const queue = createMinHeap();

  distance[startIndex] = 0;
  queue.push(startIndex, 0);

  while (!queue.isEmpty()) {
    const current = queue.pop();
    if (!current || visited[current.node]) {
      continue;
    }

    visited[current.node] = 1;
    const neighbors = adjacency[current.node];
    if (!neighbors) continue;
    for (const edge of neighbors) {
      const currentDistance = distance[current.node];
      if (currentDistance === undefined) continue;
      const alt =
        currentDistance + edge.t + transferPenaltyMin * edgeChanges(edge.changes);
      const neighborDistance = distance[edge.toIndex];
      if (neighborDistance === undefined || alt >= neighborDistance) {
        continue;
      }

      distance[edge.toIndex] = alt;
      queue.push(edge.toIndex, alt);
    }
  }

  return distance;
}

function createMinHeap(): MinHeap {
  const items: MinHeapItem[] = [];

  return {
    isEmpty(): boolean {
      return items.length === 0;
    },
    pop(): MinHeapItem | null {
      if (items.length === 0) {
        return null;
      }

      const top = items[0];
      const last = items.pop();
      if (items.length > 0 && last) {
        items[0] = last;
        siftDown(items, 0);
      }
      return top ?? null;
    },
    push(node: number, distance: number): void {
      items.push({ distance, node });
      siftUp(items, items.length - 1);
    }
  };
}

function siftUp(items: MinHeapItem[], index: number): void {
  let cursor = index;
  while (cursor > 0) {
    const parentIndex = Math.floor((cursor - 1) / 2);
    const parent = items[parentIndex];
    const current = items[cursor];
    if (!parent || !current || parent.distance <= current.distance) {
      break;
    }

    items[parentIndex] = current;
    items[cursor] = parent;
    cursor = parentIndex;
  }
}

function siftDown(items: MinHeapItem[], index: number): void {
  let cursor = index;
  while (cursor < items.length) {
    const leftIndex = cursor * 2 + 1;
    const rightIndex = cursor * 2 + 2;
    let smallestIndex = cursor;

    const smallest = items[smallestIndex];
    const left = items[leftIndex];
    const right = items[rightIndex];

    if (left && smallest && left.distance < smallest.distance) {
      smallestIndex = leftIndex;
    }

    const newSmallest = items[smallestIndex];
    if (right && newSmallest && right.distance < newSmallest.distance) {
      smallestIndex = rightIndex;
    }

    if (smallestIndex === cursor) {
      break;
    }

    const swapItem = items[smallestIndex];
    const cursorItem = items[cursor];
    if (!swapItem || !cursorItem) break;
    items[cursor] = swapItem;
    items[smallestIndex] = cursorItem;
    cursor = smallestIndex;
  }
}
