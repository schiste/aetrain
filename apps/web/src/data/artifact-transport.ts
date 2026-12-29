import { summarizeError } from "../app-shell/diagnostics.ts";
import type { Diagnostics } from "../types/diagnostics.ts";

export class ArtifactHttpError extends Error {
  readonly artifactStatus: number;

  constructor(status: number, message = `HTTP ${status}`) {
    super(message);
    this.artifactStatus = status;
  }
}

// The worker and its inline fallback must agree on what counts as an
// unpublished optional asset. Mirrors are tried in provider order.
export function artifactTransport(diagnostics: Diagnostics) {
  async function fetchJsonFromBasePath(basePath: string, fileName: string): Promise<unknown> {
    const context = { file_name: fileName, base_path: basePath };
    diagnostics.debug("fetching runtime artifact", context);
    // Keep normal caching for preload reuse. Cross-origin artifacts never need cookies.
    const response = await fetch(new URL(fileName, basePath), { credentials: "omit" });
    if (!response.ok) throw new ArtifactHttpError(response.status);
    // Static hosts may return the SPA shell with status 200 for a missing asset.
    if (response.headers.get("content-type")?.toLowerCase().includes("text/html")) {
      throw new ArtifactHttpError(404, "HTTP 404 (HTML fallback)");
    }
    const json: unknown = await response.json();
    diagnostics.debug("fetched runtime artifact", context);
    return json;
  }

  async function fetchJsonWithFallback(basePaths: readonly string[], fileName: string): Promise<unknown> {
    let lastError: unknown;
    for (const basePath of basePaths) {
      try {
        // eslint-disable-next-line no-await-in-loop -- Contact a mirror only after the previous host failed.
        return await fetchJsonFromBasePath(basePath, fileName);
      } catch (error) {
        diagnostics.warn("runtime artifact fetch failed", {
          file_name: fileName, base_path: basePath, error: summarizeError(error)
        });
        lastError = error;
      }
    }
    throw lastError || new Error(`Failed to load ${fileName}`);
  }

  async function fetchOptionalJsonWithFallback<T>(
    basePaths: readonly string[],
    fileName: string,
    assertShape: (json: unknown, context: string) => asserts json is T
  ): Promise<{ basePath: string; json: T } | null> {
    let failure: { error: unknown } | undefined;
    for (const basePath of basePaths) {
      try {
        // eslint-disable-next-line no-await-in-loop -- Contact a mirror only after the previous host failed.
        const json = await fetchJsonFromBasePath(basePath, fileName);
        assertShape(json, `${basePath}${fileName}`);
        return { basePath, json };
      } catch (error) {
        if (error instanceof ArtifactHttpError && error.artifactStatus === 404) continue;
        failure = { error };
      }
    }
    if (failure) throw failure.error;
    return null;
  }

  return { fetchJsonFromBasePath, fetchJsonWithFallback, fetchOptionalJsonWithFallback };
}
