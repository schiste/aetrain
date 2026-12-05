import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";

// Loads the app with the production security headers (from public/_headers,
// the single source of truth) injected on every same-origin response, since
// `vite preview` does not apply _headers. Fails on any CSP violation (document
// or worker), console CSP error, or request leaving the origin.

const headersFile = readFileSync(new URL("../public/_headers", import.meta.url), "utf8");

function readProductionDataRoot(): string {
  const env = readFileSync(new URL("../.env.production", import.meta.url), "utf8");
  const match = /^VITE_DATA_BASE_URL=(\S+)$/m.exec(env);
  expect(match, ".env.production must define VITE_DATA_BASE_URL").not.toBeNull();
  return match![1]!;
}

function readGlobalHeaders(): Record<string, string> {
  const lines = headersFile.split("\n");
  const start = lines.findIndex((line) => line.trim() === "/*");
  expect(start, "public/_headers must define a /* block").toBeGreaterThanOrEqual(0);
  const out: Record<string, string> = {};
  for (const line of lines.slice(start + 1)) {
    if (!line.startsWith("  ")) break;
    const idx = line.indexOf(":");
    out[line.slice(0, idx).trim()] = line.slice(idx + 1).trim();
  }
  return out;
}

test.describe("security headers", () => {
  test("_headers defines the required security headers", () => {
    const headers = readGlobalHeaders();
    const csp = headers["Content-Security-Policy"] ?? "";
    for (const directive of [
      "default-src 'self'",
      "script-src 'self' 'wasm-unsafe-eval'",
      "frame-ancestors 'none'",
      "base-uri 'self'",
      "form-action 'self'",
      "object-src 'none'"
    ]) {
      expect(csp).toContain(directive);
    }
    // The dataset origin (public R2 bucket) is the only third-party origin the
    // page may talk to, and it must match the production build's data root.
    const dataOrigin = new URL(readProductionDataRoot()).origin;
    const connectSrc = csp
      .split(";")
      .map((part) => part.trim())
      .find((part) => part.startsWith("connect-src"));
    expect(connectSrc).toBe(`connect-src 'self' ${dataOrigin}`);
    expect(headers["X-Content-Type-Options"]).toBe("nosniff");
    expect(headers["Referrer-Policy"]).toBe("strict-origin-when-cross-origin");
    expect(headers["Strict-Transport-Security"]).toContain("max-age=31536000");
    expect(headers["Permissions-Policy"]).toContain("geolocation=()");
  });

  test("app loads and plans under the production CSP without violations", async ({ page, baseURL }) => {
    const securityHeaders = readGlobalHeaders();
    const violations: string[] = [];
    const consoleErrors: string[] = [];
    const externalRequests: string[] = [];

    await page.route("**/*", async (route) => {
      const url = new URL(route.request().url());
      if (url.origin !== new URL(baseURL ?? "http://127.0.0.1").origin) {
        externalRequests.push(url.href);
        await route.continue();
        return;
      }
      const response = await route.fetch();
      await route.fulfill({ response, headers: { ...response.headers(), ...securityHeaders } });
    });
    await page.addInitScript(() => {
      document.addEventListener("securitypolicyviolation", (event) => {
        (window as unknown as { __cspViolations?: string[] }).__cspViolations ??= [];
        (window as unknown as { __cspViolations: string[] }).__cspViolations.push(
          `${event.violatedDirective} blocked ${event.blockedURI} (${event.sourceFile}:${event.lineNumber})`
        );
      });
    });
    page.on("console", (message) => {
      const text = message.text();
      if (message.type() === "error" && /content security policy|refused to/i.test(text)) {
        consoleErrors.push(text);
      }
    });

    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });

    // Exercise the planner worker + wasm path and the map tooltip markup.
    for (const [index, city] of ["Lyon", "Paris"].entries()) {
      await page.locator("#sinput").fill(city);
      await page.locator(`#sr .sri[data-city="${city}"]`).first().click();
      await expect(page.locator("#tl .ts")).toHaveCount(index + 1);
    }
    await page.waitForTimeout(500);

    // wasm compilation must be permitted by 'wasm-unsafe-eval' (a minimal
    // valid module); the planner worker's wasm path is covered by
    // wasm-engine.spec.ts.
    const wasmOk = await page.evaluate(() => {
      try {
        new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]));
        return true;
      } catch {
        return false;
      }
    });
    expect(wasmOk, "WebAssembly.Module must compile under the CSP").toBe(true);

    violations.push(...(await page.evaluate(() => (window as unknown as { __cspViolations?: string[] }).__cspViolations ?? [])));
    expect(violations, `CSP violations:\n${violations.join("\n")}`).toEqual([]);
    expect(consoleErrors, `CSP console errors:\n${consoleErrors.join("\n")}`).toEqual([]);
    expect(externalRequests, "no third-party requests").toEqual([]);
  });
});
