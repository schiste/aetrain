import type { PlannerEdge, PlannerReachableDistances } from "../types/planner-engine.ts";

type Guide = ReadonlyMap<string, readonly { qid: string }[]>;
type Graph = { readonly edges: ReadonlyArray<Pick<PlannerEdge, "from" | "to" | "minutes" | "direct">> };

interface Selection {
  trip: readonly string[];
  times: PlannerReachableDistances;
  nearby: Guide;
  direct: boolean;
  hours: number;
}

function rank({ trip, times, nearby, direct, hours }: Selection, nonStop: Map<string, number>) {
  const stops = new Set(trip);
  const rows = [];
  for (const [id, minutes] of Object.entries(times)) {
    const t = direct ? nonStop.get(id) : minutes;
    if (t !== undefined && t > 0 && t <= hours * 60 && !stops.has(id)) rows.push({ id, t });
  }
  rows.sort((a, b) => (nearby.get(b.id)?.length ?? 0) - (nearby.get(a.id)?.length ?? 0) || a.t - b.t);
  const seen = new Set(trip.flatMap(id => nearby.get(id)?.map(s => s.qid) ?? []));
  const curated = rows.filter(({ id }) => {
    const list = nearby.get(id);
    if (!list?.length) return true;
    if (list.every(s => seen.has(s.qid))) return false;
    for (const sight of list) seen.add(sight.qid);
    return true;
  });
  return { count: rows.length, curated, nonStop };
}

// One selection per dialog. Store distances and guide maps are replaced on
// change, but the dialog edits its trip in place, so snapshot that array.
export function createExplorer(graph: Graph) {
  let previous: (Selection & { result: ReturnType<typeof rank> }) | undefined;
  let directOrigin: string | undefined;
  let nonStop = new Map<string, number>();
  return (input: Selection) => {
    const { trip, direct, hours, times, nearby } = input;
    if (previous && previous.direct === direct && previous.hours === hours &&
      previous.times === times && previous.nearby === nearby &&
      previous.trip.length === trip.length && previous.trip.every((id, i) => id === trip[i])) {
      return previous.result;
    }
    const origin = trip.at(-1);
    // Reading graph.edges can materialize the entire snapshot.
    if (direct && origin !== directOrigin) {
      const next = new Map<string, number>();
      for (const edge of graph.edges) {
        if (edge.from === origin && edge.direct) {
          next.set(edge.to, Math.min(next.get(edge.to) ?? Infinity, edge.minutes));
        }
      }
      directOrigin = origin;
      nonStop = next;
    }
    const result = rank(input, nonStop);
    previous = { ...input, trip: [...trip], result };
    return result;
  };
}
