import { chunkRows, e5Coordinates, isRow, optionalString, stringArray, unsigned } from "./artifact-rows.ts";
import type { Diagnostics } from "../types/diagnostics.ts";

type RawServicePatternMode = "rail" | "replacement_bus";

interface RawServicePatternStop {
  stop_index: number;
  stop_sequence: number;
  source_stop_id: string;
  station_key: string;
  station_id?: string | null;
  city_id?: string | null;
  display_name: string;
  lat_e5: number;
  lon_e5: number;
  arrival_seconds?: number | null;
  departure_seconds?: number | null;
}

export interface RawServicePattern {
  pattern_id: string;
  source_id: string;
  route_id: string;
  route_type: number;
  mode: RawServicePatternMode;
  replacement_bus: boolean;
  trip_count: number;
  sample_trip_ids: string[];
  service_ids: string[];
  headsigns: string[];
  service_date_count: number;
  first_service_date?: string | null;
  last_service_date?: string | null;
  stop_count: number;
  mapped_city_count: number;
  direct_journey_pair_count: number;
  stops: RawServicePatternStop[];
}

export interface RawServicePatternArtifact {
  schema_version: number;
  patterns: RawServicePattern[];
}

const SERVICE_PATTERN_MANIFEST_FILE = "services.manifest.json";
const SERVICE_PATTERN_LEGACY_FILE = "services.json";

interface ServicePatternManifestChunk {
  file: string;
  pattern_count?: number;
  rail_pattern_count?: number;
  replacement_bus_pattern_count?: number;
  [key: string]: unknown;
}

export interface ServicePatternManifest {
  schema_version?: number;
  total_pattern_count?: number;
  rail_pattern_count?: number;
  replacement_bus_pattern_count?: number;
  chunks: ServicePatternManifestChunk[];
  [key: string]: unknown;
}

export interface ServicePatternChunkResult {
  services: RawServicePatternArtifact;
  chunkFile: string;
  loadedCount: number;
  totalCount: number;
}

export interface ServicePatternFetcherDeps {
  basePaths: readonly string[];
  fetchJsonWithFallback(fileName: string): Promise<unknown>;
  fetchOptionalJsonWithFallback(
    fileName: string
  ): Promise<{ basePath: string; json: ServicePatternManifest } | null>;
  fetchJsonFromBasePath(basePath: string, fileName: string): Promise<unknown>;
  diagnostics?: Diagnostics;
}

export interface ServicePatternFetchOptions {
  seenChunkFiles?: ReadonlySet<string>;
  onChunk?(chunk: ServicePatternChunkResult): void | Promise<void>;
}

export interface ServicePatternFetchResult {
  services: RawServicePatternArtifact;
  loadedChunkFiles: string[];
}

function selectPendingServiceChunks(
  chunks: readonly ServicePatternManifestChunk[],
  alreadyLoaded: ReadonlySet<string> = new Set<string>()
): ServicePatternManifestChunk[] {
  return chunks.filter((chunk) => !alreadyLoaded.has(chunk.file));
}

export async function fetchServicePatternArtifact(
  deps: ServicePatternFetcherDeps,
  options: ServicePatternFetchOptions = {}
): Promise<ServicePatternFetchResult> {
  const {
    basePaths,
    fetchJsonWithFallback,
    fetchOptionalJsonWithFallback,
    fetchJsonFromBasePath,
    diagnostics
  } = deps;
  const { seenChunkFiles, onChunk } = options;
  const manifestResult = await fetchOptionalJsonWithFallback(SERVICE_PATTERN_MANIFEST_FILE);
  if (manifestResult?.json) {
    const manifest = manifestResult.json;
    const allChunks = manifest.chunks;
    const pending = selectPendingServiceChunks(allChunks, seenChunkFiles);
    diagnostics?.info("loading chunked service pattern artifact", {
      base_path: manifestResult.basePath,
      chunk_count_total: allChunks.length,
      chunk_count_pending: pending.length,
      total_pattern_count: manifest.total_pattern_count ?? null,
      rail_pattern_count: manifest.rail_pattern_count ?? null,
      replacement_bus_pattern_count: manifest.replacement_bus_pattern_count ?? null,
      streaming: Boolean(onChunk)
    });
    if (pending.length === 0) {
      return {
        services: {
          schema_version: manifest.schema_version ?? 0,
          patterns: []
        },
        loadedChunkFiles: []
      };
    }

    const totalCount = pending.length;
    let loadedCount = 0;
    let emitChain: Promise<void> = Promise.resolve();
    const chunkPayloads = await Promise.all(
      pending.map(async (chunk, index) => {
        const payload = await fetchJsonFromBasePath(manifestResult.basePath, chunk.file);
        const patterns = chunkPayloadToPatterns(payload, index);
        if (onChunk) {
          emitChain = emitChain.then(() => {
            loadedCount += 1;
            return onChunk({
              services: {
                schema_version: manifest.schema_version ?? 0,
                patterns
              },
              chunkFile: chunk.file,
              loadedCount,
              totalCount
            });
          });
          await emitChain;
        }
        return patterns;
      })
    );

    return {
      services: combineChunkedServicePatternArtifact(
        { ...manifest, chunks: pending },
        chunkPayloads,
        { skipTotalCheck: pending.length !== allChunks.length }
      ),
      loadedChunkFiles: pending.map((chunk) => chunk.file)
    };
  }

  diagnostics?.info("loading legacy service pattern artifact", {
    base_path_count: basePaths.length
  });
  const services = await fetchJsonWithFallback(SERVICE_PATTERN_LEGACY_FILE);
  if (!isServiceArtifact(services)) throw new Error("Invalid service pattern artifact");
  return { services, loadedChunkFiles: [] };
}

export function combineChunkedServicePatternArtifact(
  manifest: ServicePatternManifest,
  chunks: readonly (RawServicePattern[] | { patterns: RawServicePattern[] })[],
  options: { skipTotalCheck?: boolean } = {}
): RawServicePatternArtifact {
  if (manifest.chunks.length !== chunks.length) {
    throw new Error("Service pattern chunk payload count does not match manifest");
  }
  const patterns = chunks.flatMap(chunk => Array.isArray(chunk) ? chunk : chunk.patterns);

  if (
    !options.skipTotalCheck
    && Number.isFinite(manifest.total_pattern_count)
    && patterns.length !== manifest.total_pattern_count
  ) {
    throw new Error("Service pattern chunk payloads do not match manifest pattern count");
  }

  return {
    schema_version: manifest.schema_version ?? 0,
    patterns
  };
}

function chunkPayloadToPatterns(
  chunkPayload: unknown,
  index: number
): RawServicePattern[] {
  return chunkRows(chunkPayload, "patterns", `service pattern chunk ${index}`, isPattern);
}

function isStop(row: unknown): row is RawServicePatternStop {
  return isRow(row) && unsigned(row.stop_index) && unsigned(row.stop_sequence) &&
    typeof row.source_stop_id === "string" && typeof row.station_key === "string" &&
    optionalString(row.station_id) && optionalString(row.city_id) &&
    typeof row.display_name === "string" && e5Coordinates(row) &&
    (row.arrival_seconds == null || unsigned(row.arrival_seconds)) &&
    (row.departure_seconds == null || unsigned(row.departure_seconds));
}

function isPattern(row: unknown): row is RawServicePattern {
  return isRow(row) && typeof row.pattern_id === "string" && typeof row.source_id === "string" &&
    typeof row.route_id === "string" && Number.isInteger(row.route_type) &&
    (row.mode === "rail" || row.mode === "replacement_bus") && typeof row.replacement_bus === "boolean" &&
    unsigned(row.trip_count) && stringArray(row.sample_trip_ids) && stringArray(row.service_ids) &&
    stringArray(row.headsigns) && unsigned(row.service_date_count) &&
    optionalString(row.first_service_date) && optionalString(row.last_service_date) &&
    unsigned(row.stop_count) && unsigned(row.mapped_city_count) && unsigned(row.direct_journey_pair_count) &&
    Array.isArray(row.stops) && Math.min(row.stops.length, 65535) === row.stop_count && row.stops.every(isStop);
}

function isServiceArtifact(value: unknown): value is RawServicePatternArtifact {
  return isRow(value) && unsigned(value.schema_version) &&
    Array.isArray(value.patterns) && value.patterns.every(isPattern);
}
