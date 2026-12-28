import { expect, test, type Route } from "@playwright/test";

// Fault-injection scenarios. Phase 4 deliverable, updated after the POC
// fallback was removed: when production fails, the shell now renders a
// hard error state (.ae-load-error) instead of silently degrading to the
// embedded POC dataset. Each test forces a specific failure mode and
// asserts the user-visible recovery path:
//
//   - dataset HTTP 500   → error card shown, retry button present
//   - dataset corrupted  → error card shown, JSON parse error surfaced
//   - malformed URL hash → app boots empty, replaces hash on first edit
//
// The "worker crash" scenario from the Phase 4 plan is documented as a gap
// at the bottom of this file: the planner worker reference is held in a
// closure inside engine/planner-client.ts and is not reachable from
// page.evaluate, so simulating a crash from outside production code would
// require adding a window-level test hook. We chose not to contaminate
// production code for this scenario.

// The dataset is addressed through a pointer (`datasets/current.json`) and
// immutable version directories (`datasets/<version>/...`), possibly on another
// origin (R2), hence the origin-agnostic globs. The cold path reads meta.json
// and the compact boot.json; geometry streams as tiles afterwards.
const DATASET_POINTER_GLOB = "**/datasets/current.json";
const PRODUCTION_META_GLOB = "**/datasets/*/meta.json";
const PRODUCTION_CITIES_GLOB = "**/datasets/*/boot.json";
const GEOMETRY_TILE_GLOB = "**/datasets/*/edge-geometries/*.json";

interface DiagnosticsEventSummary {
  scope: string;
  level: string;
  message: string;
}

async function fail500(route: Route): Promise<void> {
  await route.fulfill({
    status: 500,
    contentType: "application/json",
    body: JSON.stringify({ error: "fault-injected 500" })
  });
}

async function fulfillCorrupted(route: Route): Promise<void> {
  await route.fulfill({
    status: 200,
    contentType: "application/json",
    body: "{ this is not valid json"
  });
}

async function blockServiceWorker(
  page: import("@playwright/test").Page
): Promise<void> {
  // The service worker caches /data/* responses and would serve a cached
  // copy on repeat runs, defeating context-level route interception.
  // Replace the SW response with an empty 200 so registration succeeds-
  // but-noops, and proactively unregister any worker installed by a
  // previous test.
  await page.context().route("**/aetrain-sw.js", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/javascript",
      body: "/* test stub: service worker disabled for fault injection */"
    });
  });
  await page.addInitScript(() => {
    if (!navigator.serviceWorker) return;
    void navigator.serviceWorker
      .getRegistrations()
      .then((registrations) => {
        for (const registration of registrations) {
          void registration.unregister();
        }
      })
      .catch(() => {
        /* ignore — best effort cleanup */
      });
  });
}

async function dumpDiagnostics(
  page: import("@playwright/test").Page
): Promise<DiagnosticsEventSummary[]> {
  return page.evaluate<DiagnosticsEventSummary[]>(() => {
    const store = (
      window as unknown as {
        __AETRAIN_DIAGNOSTICS__?: {
          dump?: () => Array<{ scope: string; level: string; message: string }>;
        };
      }
    ).__AETRAIN_DIAGNOSTICS__;
    if (!store?.dump) return [];
    return store
      .dump()
      .map(({ scope, level, message }) => ({ scope, level, message }));
  });
}

test.describe("aetrain fault injection", () => {
  test("dataset 500 surfaces the hard error card with a retry affordance", async ({
    page
  }) => {
    await blockServiceWorker(page);
    // page.route() does NOT intercept dedicated-worker fetches; the runtime
    // data layer fetches the production artifacts from inside a worker
    // (workers/runtime-data.worker.ts), so we have to register on the
    // browser context to catch them.
    await page.context().route(PRODUCTION_META_GLOB, fail500);

    await page.goto("/");

    const errorCard = page.locator("[data-testid=ae-load-error]");
    await expect(errorCard).toBeVisible({ timeout: 20_000 });
    await expect(errorCard).toContainText(/Couldn't load planner data/i);
    // Retry button is the recovery affordance.
    await expect(errorCard.locator("button", { hasText: /Retry/i })).toBeVisible();
    // Sidebar must NOT have mounted — there's no dataset to plan against.
    await expect(page.locator("#side")).toHaveCount(0);

    // The runtime data scope should have logged at least one error
    // during the failed attempt.
    const events = await dumpDiagnostics(page);
    const runtimeErrors = events.filter(
      (event) => event.level === "error"
        && (event.scope === "web/data/runtime" || event.scope === "web/ui/app")
    );
    expect(runtimeErrors.length).toBeGreaterThan(0);
  });

  test("dataset pointer 500 surfaces the hard error card", async ({ page }) => {
    await blockServiceWorker(page);
    await page.context().route(DATASET_POINTER_GLOB, fail500);

    await page.goto("/");

    const errorCard = page.locator("[data-testid=ae-load-error]");
    await expect(errorCard).toBeVisible({ timeout: 20_000 });
    await expect(errorCard).toContainText(/Couldn't load planner data/i);
    await expect(page.locator("#side")).toHaveCount(0);
  });

  test("failing geometry tiles degrade to the hidden straight-line stubs, not an error", async ({
    page
  }) => {
    await blockServiceWorker(page);
    await page.context().route(GEOMETRY_TILE_GLOB, fail500);

    await page.goto("/");

    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });
    await expect(page.locator("[data-testid=ae-load-error]")).toHaveCount(0);
    // Planning still works on the straight-line fallback geometry.
    await page.locator("#sinput").fill("Lyon");
    await page.locator("#sr .sri").first().click();
    await expect(page.locator("#tl .ts")).toHaveCount(1);
  });

  test("corrupted dataset surfaces the hard error card with a parse-error detail", async ({
    page
  }) => {
    await blockServiceWorker(page);
    await page.context().route(PRODUCTION_CITIES_GLOB, fulfillCorrupted);

    await page.goto("/");

    const errorCard = page.locator("[data-testid=ae-load-error]");
    await expect(errorCard).toBeVisible({ timeout: 20_000 });
    // The detail block should mention a JSON or parse error of some kind.
    await expect(errorCard.locator(".ae-load-error-detail")).toContainText(
      /JSON|parse|valid|Unexpected/i
    );
    await expect(page.locator("#side")).toHaveCount(0);

    const events = await dumpDiagnostics(page);
    const errors = events.filter((event) => event.level === "error");
    expect(errors.length).toBeGreaterThan(0);
    const acceptableScopes = new Set([
      "web/data/runtime",
      "web/worker/runtime-data",
      "web/data/production-adapter",
      "web/ui/app"
    ]);
    const onAcceptableScope = errors.some((event) =>
      acceptableScopes.has(event.scope)
    );
    expect(onAcceptableScope).toBe(true);
  });

  test("malformed URL hash boots an empty trip and rewrites the hash on first edit", async ({
    page
  }) => {
    await page.goto("/#bogus-not-a-version");

    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, {
      timeout: 30_000
    });

    // On phones the sheet starts in "peek" (search + actions only); open it to
    // reach the header and the trip list.
    const sheetHandle = page.locator(".sheet-handle");
    if (await sheetHandle.isVisible().catch(() => false)) {
      await sheetHandle.click();
    }

    // Empty trip is the recovery state — an unparseable hash is treated
    // exactly like a fresh load.
    await expect(page.locator("#tl #empty")).toBeVisible();
    await expect(page.locator("#tl .ts")).toHaveCount(0);

    await page.locator("#sinput").fill("Lyon");
    const lyon = page.locator("#sr .sri").first();
    await expect(lyon).toBeVisible({ timeout: 5_000 });
    await lyon.click();

    await expect(page.locator("#tl .ts")).toHaveCount(1);

    // The URL state binding debounces planner-store changes by ~50ms, so
    // poll the hash until it flips to the canonical schema.
    await expect
      .poll(async () => page.evaluate(() => window.location.hash), {
        timeout: 5_000
      })
      .toMatch(/^#v2;t=[^;]+/);
  });
});

// Worker crash scenario — deferred. See file header. To enable, the planner
// client would need to expose its underlying Worker via a test-only window
// hook (e.g. window.__aetrainTest.plannerWorker). We chose to keep the
// closure boundary intact and not ship a production-side hook for a single
// test. The inline JS fallback in src/engine/planner-client.ts already
// catches `worker.addEventListener("error", ...)` and rejects pending
// requests; the equivalence corpus exercises the recovery shape.

test("one failed component leaves trip planning usable", async ({ page }) => {
  await page.addInitScript(() => {
    const replace = Element.prototype.replaceChildren;
    Element.prototype.replaceChildren = function (...nodes) {
      if (this.localName === "ae-stats" && nodes[0] instanceof DocumentFragment) {
        throw new Error("Injected stats render failure");
      }
      replace.apply(this, nodes);
    };
  });
  await page.goto("/");
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i);
  await expect(page.locator("ae-stats [role=alert]")).toContainText("Reload planner");
  await page.locator("#sinput").fill("Lyon");
  await page.locator("#sr .sri").first().click();
  await expect(page.locator("#tl .ts")).toHaveCount(1);
});

test("failed route calculation restores the trip and permits a retry", async ({ page }) => {
  await page.addInitScript(() => {
    const post = Worker.prototype.postMessage;
    let rejectNext = true;
    Worker.prototype.postMessage = function (message, options?: StructuredSerializeOptions | Transferable[]) {
      if (rejectNext && message.type === "planner/derive-trip" && message.payload.trip.length) {
        rejectNext = false;
        const data = { requestId: message.requestId, ok: false, error: { message: "Injected routing failure" } };
        queueMicrotask(() => this.dispatchEvent(new MessageEvent("message", { data })));
        return;
      }
      if (Array.isArray(options)) post.call(this, message, { transfer: options });
      else post.call(this, message, options);
    };
  });
  await page.goto("/");
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i);
  const input = page.locator("#sinput");
  await input.fill("Lyon");
  await page.locator("#sr .sri").first().click();
  const notice = page.locator(".ae-action-error");
  await expect(notice).toContainText(/try again/i);
  await expect(page.locator("#sv-s")).toHaveText("0");
  await notice.getByRole("button", { name: "Dismiss" }).click();
  await input.fill("Paris");
  await page.locator("#sr .sri").first().click();
  await expect(page.locator("#tl .ts .cn")).toContainText("Paris");
  await expect(notice).toHaveCount(0);
});
