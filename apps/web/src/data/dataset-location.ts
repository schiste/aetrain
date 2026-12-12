// Where the runtime dataset lives and which version is current.
//
// Layout (see docs/data-storage.md):
//   <data root>/datasets/current.json            small mutable pointer
//   <data root>/datasets/<dataset_version>/...   immutable artifacts
//
// `<data root>` is `VITE_DATA_BASE_URL`:
//   - production builds default to the public R2 bucket (see .env.production)
//   - dev defaults to same-origin `/data/production/` (local pipeline output)
//   - e2e builds use the checked-in fixture (`vite build --mode e2e`)
//
// If a root has no `datasets/current.json` (404) it is treated as a legacy flat
// dataset directory so a local `--sync-web-debug` output keeps working.

export interface DatasetPointer {
  schema_version: number;
  dataset_version: string;
  /** Relative to the data root, e.g. `datasets/20260525-163215.825338/`. */
  base_path: string;
  generated_at?: string;
  manifest_path?: string;
  manifest_sha256?: string;
  journey_guide?: boolean;
}

export interface ResolvedDataset {
  /** Absolute URL (trailing slash) every artifact name is resolved against. */
  basePath: string;
  /** Null for a legacy flat directory (the version then comes from meta.json). */
  datasetVersion: string | null;
  pointer: DatasetPointer | null;
}

export const DEFAULT_DEV_DATA_BASE_URL = "/data/production/";
export const POINTER_PATH = "datasets/current.json";

/** Normalise a configured base URL to an absolute URL with a trailing slash. */
export function normalizeDataRoot(raw: string, origin: string): string {
  const withSlash = raw.endsWith("/") ? raw : `${raw}/`;
  return new URL(withSlash, origin).href;
}

export function configuredDataRoot(
  env: { VITE_DATA_BASE_URL?: string } | undefined,
  origin: string
): string {
  const configured = env?.VITE_DATA_BASE_URL?.trim();
  return normalizeDataRoot(configured || DEFAULT_DEV_DATA_BASE_URL, origin);
}

export function assertDatasetPointer(
  json: unknown,
  context: string
): asserts json is DatasetPointer {
  if (!json || typeof json !== "object") {
    throw new Error(`${context} must be an object`);
  }
  const record = json as Record<string, unknown>;
  if (typeof record.dataset_version !== "string" || record.dataset_version.length === 0) {
    throw new Error(`${context}.dataset_version must be a non-empty string`);
  }
  if (typeof record.base_path !== "string" || record.base_path.length === 0) {
    throw new Error(`${context}.base_path must be a non-empty string`);
  }
  if (record.base_path.startsWith("/") || record.base_path.includes("..") || /^[a-z]+:/i.test(record.base_path)) {
    throw new Error(`${context}.base_path must be a relative path inside the data root`);
  }
}

export interface PointerFetchResult {
  status: number;
  json?: unknown;
}

/**
 * Resolve the dataset base URL. `fetchPointer` is injected so tests (and the
 * worker) can supply their own transport; it must return the HTTP status and,
 * on success, the parsed JSON.
 */
export async function resolveDatasetLocation(
  dataRoot: string,
  fetchPointer: (url: string) => Promise<PointerFetchResult>
): Promise<ResolvedDataset> {
  const pointerUrl = new URL(POINTER_PATH, dataRoot).href;
  const result = await fetchPointer(pointerUrl);
  if (result.status === 404) {
    return { basePath: dataRoot, datasetVersion: null, pointer: null };
  }
  if (result.status < 200 || result.status >= 300) {
    throw new Error(`HTTP ${result.status} fetching ${pointerUrl}`);
  }
  assertDatasetPointer(result.json, pointerUrl);
  return {
    basePath: new URL(result.json.base_path.endsWith("/") ? result.json.base_path : `${result.json.base_path}/`, dataRoot).href,
    datasetVersion: result.json.dataset_version,
    pointer: result.json
  };
}
