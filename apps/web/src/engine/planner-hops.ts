// Shared by both planner engines: turns a routed path into per-edge `hops`
// carrying the itinerary attributes known at boot (changes, class, night,
// direct). Kept engine-agnostic so the JS fallback and the wasm adapter
// produce identical route results (the wasm engine only returns ids,
// minutes and change counts).

import { geometryKey } from "../data/production-adapter.ts";
import type { PlannerEdge, PlannerHop } from "../types/planner-engine.ts";

export type PlannerHopEdge = Pick<
  PlannerEdge,
  "from" | "to" | "minutes" | "changes" | "serviceClass" | "night" | "direct"
>;

/** Non-negative integer embedded change count; unknown/invalid -> 0. */
export function edgeChanges(changes: number | null | undefined): number {
  if (typeof changes !== "number" || !Number.isFinite(changes) || changes < 0) {
    return 0;
  }
  return Math.trunc(changes);
}

export function sanitizePenalty(minutes: number | null | undefined): number {
  if (typeof minutes !== "number" || !Number.isFinite(minutes) || minutes < 0) {
    return 0;
  }
  return Math.trunc(minutes);
}

export interface HopResolver {
  resolve(path: readonly string[], penaltyMin: number): PlannerHop[];
}

/**
 * Indexes edges by undirected endpoint pair (lazily, on first resolve) and
 * resolves a path to hops. Among parallel edges the one with the lowest
 * routing cost (`minutes + penalty * changes`) wins, first-seen on ties,
 * mirroring how Dijkstra picks between them.
 */
export function createHopResolver(edges: readonly PlannerHopEdge[]): HopResolver {
  let index: Map<string, PlannerHopEdge[]> | null = null;

  function ensureIndex(): Map<string, PlannerHopEdge[]> {
    if (index) {
      return index;
    }
    const built = new Map<string, PlannerHopEdge[]>();
    for (const edge of edges) {
      for (const key of [
        geometryKey(edge.from, edge.to),
        geometryKey(edge.to, edge.from)
      ]) {
        const list = built.get(key);
        if (list) {
          list.push(edge);
        } else {
          built.set(key, [edge]);
        }
      }
    }
    index = built;
    return built;
  }

  return {
    resolve(path, penaltyMin) {
      const byPair = ensureIndex();
      const hops: PlannerHop[] = [];
      for (let position = 1; position < path.length; position += 1) {
        const from = path[position - 1];
        const to = path[position];
        if (from === undefined || to === undefined) {
          continue;
        }
        const candidates = byPair.get(geometryKey(from, to)) ?? [];
        let best: PlannerHopEdge | null = null;
        let bestCost = Number.POSITIVE_INFINITY;
        for (const candidate of candidates) {
          const cost = candidate.minutes + penaltyMin * edgeChanges(candidate.changes);
          if (cost < bestCost) {
            best = candidate;
            bestCost = cost;
          }
        }
        hops.push({
          from,
          to,
          minutes: best?.minutes ?? 0,
          changes:
            best && typeof best.changes === "number" ? edgeChanges(best.changes) : null,
          serviceClass: best?.serviceClass ?? null,
          night: best?.night === true,
          direct: best?.direct ?? null
        });
      }
      return hops;
    }
  };
}
