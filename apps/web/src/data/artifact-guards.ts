// Runtime guards for fetched JSON manifests. Fetched bytes are `unknown`
// until one of these asserts passes; there are deliberately no `as` casts on
// network data. The big per-record arrays (cities/edges/stations) are
// validated in planner-dataset-contracts.ts in a single pass each.

import type { EdgeGeometryManifest } from "./edge-geometry-artifacts.ts";
import type { RuntimePlaceManifest } from "./runtime-place-artifacts.ts";
import type { ServicePatternManifest } from "./service-pattern-artifacts.ts";

function assertObject(
  value: unknown,
  context: string
): asserts value is Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`${context} must be an object`);
  }
}

function assertChunkList(
  manifest: Record<string, unknown>,
  context: string,
  checkChunk?: (chunk: Record<string, unknown>, chunkContext: string) => void
): void {
  const chunks = manifest.chunks;
  if (!Array.isArray(chunks)) {
    throw new Error(`${context}.chunks must be an array`);
  }
  for (let index = 0; index < chunks.length; index += 1) {
    const chunk: unknown = chunks[index];
    assertObject(chunk, `${context}.chunks[${index}]`);
    if (typeof chunk.file !== "string" || chunk.file.length === 0) {
      throw new Error(`${context}.chunks[${index}].file must be a non-empty string`);
    }
    checkChunk?.(chunk, `${context}.chunks[${index}]`);
  }
}

function assertOptionalFiniteNumber(
  record: Record<string, unknown>,
  key: string,
  context: string
): void {
  const value = record[key];
  if (value !== undefined && (typeof value !== "number" || !Number.isFinite(value))) {
    throw new Error(`${context}.${key} must be a finite number when present`);
  }
}

export function assertEdgeGeometryManifest(
  json: unknown,
  context = "edge geometry manifest"
): asserts json is EdgeGeometryManifest {
  assertObject(json, context);
  assertChunkList(json, context, (chunk, chunkContext) => {
    if (chunk.bbox === undefined) return;
    assertObject(chunk.bbox, `${chunkContext}.bbox`);
    for (const side of ["west", "south", "east", "north"]) {
      const value = chunk.bbox[side];
      if (typeof value !== "number" || !Number.isFinite(value)) {
        throw new Error(`${chunkContext}.bbox.${side} must be a finite number`);
      }
    }
  });
  assertOptionalFiniteNumber(json, "total_geometry_count", context);
}

export function assertServicePatternManifest(
  json: unknown,
  context = "service pattern manifest"
): asserts json is ServicePatternManifest {
  assertObject(json, context);
  assertChunkList(json, context);
  assertOptionalFiniteNumber(json, "total_pattern_count", context);
}

export function assertRuntimePlaceManifest(
  json: unknown,
  context = "runtime place manifest"
): asserts json is RuntimePlaceManifest {
  assertObject(json, context);
  assertChunkList(json, context);
  assertOptionalFiniteNumber(json, "total_place_count", context);
}
