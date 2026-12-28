import { assertPlannerDataset, assertRuntimeEdgeGeometries } from "../data/planner-dataset-contracts.ts";
import type { EdgeGeometryBoundingBox } from "../data/edge-geometry-artifacts.ts";
import { PLANNER_WORKER_MESSAGE_TYPES as types } from "../engine/planner-protocol.ts";

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) &&
    (Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null);
}

function listOf<T>(items: unknown, check: (item: unknown) => item is T): items is T[] {
  if (!Array.isArray(items)) return false;
  // Unlike Array.every, iteration also checks holes in structured-cloned arrays.
  for (const item of items) if (!check(item)) return false;
  return true;
}

const text = (value: unknown) => typeof value === "string";
const pair = (value: unknown): value is [string, string] => listOf(value, text) && value.length === 2;

// Keep the caller's correlation fields even when validation rejects the body.
export function replyAddress(value: unknown) {
  const data = record(value) ? value : {};
  return {
    requestId: text(data.requestId) ? data.requestId : undefined,
    ...(text(data.layerId) ? { layerId: data.layerId } : {})
  };
}

function envelope(value: unknown): asserts value is Record<string, unknown> & { requestId: string } {
  if (!record(value) || !text(value.requestId) || !value.requestId) {
    throw new Error("Missing worker requestId");
  }
}

export function parsePlannerRequest(data: unknown) {
  envelope(data);
  const { type, requestId, payload = {} } = data;
  if (!record(payload)) throw new Error("Invalid planner payload");
  switch (type) {
    case types.INITIALIZE: {
      const { snapshot, reusePairs = false, routeData = {}, cities, plannerArtifacts } = payload;
      if (typeof reusePairs !== "boolean") break;
      if (snapshot instanceof ArrayBuffer) return { type, requestId, payload: { snapshot, reusePairs } } as const;
      if (snapshot !== undefined || !record(routeData)) break;
      if (plannerArtifacts !== undefined && (!record(plannerArtifacts) || plannerArtifacts.indexed !== undefined)) break;
      // The client sends the model fields alone. The indexed representation
      // contains functions and can only be built locally from snapshot bytes.
      const dataset = assertPlannerDataset({
        id: "production", label: "Production", description: "Planner initialization",
        cities, routeData, plannerArtifacts
      }, "planner initialization");
      return { type, requestId, payload: { ...dataset, snapshot, reusePairs } } as const;
    }
    case types.DERIVE_TRIP: {
      const { trip = [] } = payload;
      if (!listOf(trip, text)) break;
      return { type, requestId, payload: { trip } } as const;
    }
    case types.SEARCH_CITIES: {
      const { query = "", limit = 14 } = payload;
      if (!text(query) || typeof limit !== "number" || !Number.isSafeInteger(limit) || limit < 0) break;
      return { type, requestId, payload: { query, limit: limit || 14 } } as const;
    }
    case types.SET_TRANSFER_PENALTY: {
      const { minutes = 0 } = payload;
      if (typeof minutes !== "number" || !Number.isFinite(minutes)) break;
      return { type, requestId, payload: { minutes } } as const;
    }
    case types.AUGMENT_GEOMETRY: {
      const { rawEdgeGeometries } = payload;
      assertRuntimeEdgeGeometries(rawEdgeGeometries, "rawEdgeGeometries", true);
      if (rawEdgeGeometries.geometries.some(({ lod }) =>
        lod !== undefined && (!Number.isSafeInteger(lod) || lod < 0))) break;
      return { type, requestId, payload: { rawEdgeGeometries } } as const;
    }
    case types.RELEASE_GEOMETRY: {
      const { pairs = [] } = payload;
      if (!listOf(pairs, pair)) break;
      return { type, requestId, payload: { pairs } } as const;
    }
  }
  throw new Error("Unknown planner request or invalid payload");
}

function isViewport(value: unknown): value is EdgeGeometryBoundingBox {
  return record(value) && [value.west, value.east, value.north, value.south].every(Number.isFinite);
}

function isDataRoot(value: unknown): value is string {
  if (!text(value) || !URL.canParse(value)) return false;
  const url = new URL(value);
  return (url.protocol === "https:" || url.protocol === "http:") && !url.username && !url.password;
}

export function parseRuntimeRequest(data: unknown) {
  envelope(data);
  const { type, requestId, basePaths, stream = false, seenChunkFiles, viewport, manifestFile, layerId } = data;
  if (!listOf(basePaths, isDataRoot) || !basePaths.length || typeof stream !== "boolean" ||
      (seenChunkFiles !== undefined && !listOf(seenChunkFiles, text)) ||
      (viewport !== undefined && !isViewport(viewport)) ||
      (layerId !== undefined && !text(layerId))) {
    throw new Error("Invalid runtime data request");
  }
  const options = { requestId, basePaths, stream, seenChunkFiles, viewport, layerId };
  if (type === "load-runtime-places") {
    if (!text(manifestFile) || !manifestFile.trim()) throw new Error("load-runtime-places requires a manifestFile");
    return { type, ...options, manifestFile } as const;
  }
  if (type === "load-edge-geometries" || type === "load-service-patterns" || type === "load-production-dataset") {
    return { type, ...options } as const;
  }
  throw new Error("Unknown runtime data request");
}
