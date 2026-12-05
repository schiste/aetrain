// Optional `city-id-redirects.json` artifact: old city id -> current city id.
//
// City ids are persisted in shared URLs (`#v2;t=<ids>`). When a pipeline run
// corrects a city (e.g. its country, which is part of the id), the old id is
// published here so existing links keep resolving. Older datasets do not ship
// the artifact; every consumer treats it as optional.

import type { CityIdRedirectsArtifact } from "../types/planner-dataset.ts";

export function assertCityIdRedirectsArtifact(
  json: unknown,
  context = "city-id-redirects.json"
): asserts json is CityIdRedirectsArtifact {
  if (!json || typeof json !== "object" || Array.isArray(json)) {
    throw new Error(`${context} must be an object`);
  }
  const record = json as Record<string, unknown>;
  const redirects = record.redirects;
  if (!redirects || typeof redirects !== "object" || Array.isArray(redirects)) {
    throw new Error(`${context}.redirects must be an object`);
  }
  for (const [from, to] of Object.entries(redirects)) {
    if (typeof to !== "string" || to.length === 0) {
      throw new Error(`${context}.redirects[${JSON.stringify(from)}] must be a non-empty string`);
    }
  }
  if (record.dataset_version !== undefined && typeof record.dataset_version !== "string") {
    throw new Error(`${context}.dataset_version must be a string when present`);
  }
}

/**
 * Follows `redirects` from `id` until a target that is not itself redirected.
 * Chains are followed (a -> b -> c) with a hop limit and cycle guard; an id
 * with no redirect (or one that loops) is returned unchanged.
 */
export function resolveCityIdRedirect(
  redirects: Readonly<Record<string, string>> | undefined,
  id: string
): string {
  if (!redirects) return id;
  const seen = new Set<string>([id]);
  let current = id;
  for (let hop = 0; hop < 16; hop += 1) {
    const next = Object.hasOwn(redirects, current) ? redirects[current] : undefined;
    if (next === undefined) return current;
    if (seen.has(next)) return id;
    seen.add(next);
    current = next;
  }
  return id;
}
