import { expect, test, type Page } from "@playwright/test";

// Phase 1.5 — exercises the WASM planner end-to-end and asserts the
// performance budget for derive-trip round-trips defined in
// docs/architecture/performance-budgets.md.
//
// "Equivalence" with the JS engine is guaranteed transitively: planner-core's
// Dijkstra + suggestion + search are unit-tested in apps/web/src/engine and
// the Rust PlannerGraph is tested in packages/rust/aetrain-routing. This spec
// proves the WASM engine actually drives the live golden path so a silent
// fallback to the JS path doesn't go unnoticed.

interface DiagEvent {
  scope: string;
  message: string;
  level: string;
  data?: { engine_kind?: string; duration_ms?: number; request_type?: string };
}

async function readDiagnostics(page: Page): Promise<DiagEvent[]> {
  return page.evaluate(() => {
    const store = (globalThis as { __AETRAIN_DIAGNOSTICS__?: { dump(): unknown[] } })
      .__AETRAIN_DIAGNOSTICS__;
    return (store?.dump() ?? []) as DiagEvent[];
  });
}

async function addCityFromSearch(page: Page, query: string, expectedStops: number): Promise<void> {
  await page.locator("#sinput").fill(query);
  await page.locator("#sr .sri").first().click();
  await expect(page.locator("#tl .ts")).toHaveCount(expectedStops);
}

async function exerciseTrip(page: Page): Promise<void> {
  await page.goto("/");
  await expect(page.locator("#fi-txt")).toContainText(/Showing/i, { timeout: 30_000 });
  await addCityFromSearch(page, "Lyon", 1);
  await addCityFromSearch(page, "Paris", 2);
}

// Run serially: the perf-budget test below is sensitive to preview-server
// contention from parallel workers. Strict budget enforcement belongs on a
// dedicated perf runner (see docs/architecture/performance-budgets.md "Open
// questions"). Here we use a relaxed envelope that catches order-of-magnitude
// regressions without flaking on shared CI runners.
test.describe.configure({ mode: "serial" });

test.describe("aetrain wasm engine", () => {
  test("worker reports engine_kind=wasm on initialise", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/Showing/i, { timeout: 30_000 });

    const events = await readDiagnostics(page);
    const init = events.find(
      (event) =>
        event.scope === "web/engine/planner-client"
        && event.message === "planner worker initialized"
    );
    expect(init, "planner worker should have initialised").toBeDefined();
    expect(init?.data?.engine_kind, "wasm engine must be the active worker engine").toBe(
      "wasm"
    );
  });

  test("derive-trip round-trip stays under desktop P50 budget", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-chromium",
      "perf budget only enforced on desktop project"
    );
    await exerciseTrip(page);

    // The trip list shows a stop as soon as it is added, before its derive-trip
    // round-trip returns, so wait for both round-trips to be recorded.
    const collectDeriveDurations = async (): Promise<number[]> =>
      (await readDiagnostics(page))
        .filter(
          (event) =>
            event.scope === "web/engine/planner-client"
            && event.message === "planner-worker-request:success"
            && event.data?.request_type === "planner/derive-trip"
            && typeof event.data?.duration_ms === "number"
        )
        .map((event) => event.data?.duration_ms ?? 0)
        .sort((a, b) => a - b);
    await expect
      .poll(async () => (await collectDeriveDurations()).length, { timeout: 10_000 })
      .toBeGreaterThanOrEqual(2);
    const deriveDurations = await collectDeriveDurations();

    expect(
      deriveDurations.length,
      "exerciseTrip should produce at least 2 derive-trip round-trips (one per added stop)"
    ).toBeGreaterThanOrEqual(2);

    const p50 = deriveDurations[Math.floor(deriveDurations.length * 0.5)] ?? 0;
    // Relaxed envelope: catches order-of-magnitude regressions in CI without
    // depending on a quiet runner. The 35ms desktop-baseline P50 budget in
    // docs/architecture/performance-budgets.md is enforced on the dedicated
    // strict-class runner once that lands (Phase 0.5 follow-up).
    //
    // Bumped to 600ms when the POC fallback was removed: every test now
    // routes against the 13.4k-city production dataset, where Dijkstra-all
    // + interesting-stop scoring takes ~400-500ms end-to-end on CI runners.
    const ciContentionEnvelope = 600;
    expect(
      p50,
      `derive-trip P50 ${p50}ms exceeded ${ciContentionEnvelope}ms — investigate before relaxing further`
    ).toBeLessThanOrEqual(ciContentionEnvelope);
  });
});

// ---- Canonical-ID URL state (v2) ---------------------------------------------
// The wasm engine routes strictly by canonical city id, so these exercise the
// id API end to end: ids in the hash, legacy v1 (names) migration, and
// hashchange rehydration.

async function waitForShell(page: Page): Promise<void> {
  await expect(page.locator("#fi-txt")).toContainText(/Showing/i, { timeout: 30_000 });
}

/**
 * Wait for the URL hash to carry both stops AND the settled map view. The hash
 * lags the fly-to animation (debounced commits keep firing until the camera
 * settles at zoom 7 on the last stop, Paris), so asserting or editing it
 * earlier races with those pending commits.
 */
async function waitForSettledTripHash(page: Page): Promise<string> {
  await expect
    .poll(async () => page.evaluate(() => window.location.hash), { timeout: 10_000 })
    .toMatch(/^#v2;t=[a-z0-9-]+,[a-z0-9-]+;.*ui\.map=7\.000%2F48\./);
  return page.evaluate(() => window.location.hash);
}

test.describe("aetrain canonical city ids", () => {
  test("trip hash is written as v2 with canonical ids and survives reload", async ({ page }) => {
    await exerciseTrip(page);
    const hash = await waitForSettledTripHash(page);
    const events = await readDiagnostics(page);
    const init = events.find(
      (event) =>
        event.scope === "web/engine/planner-client"
        && event.message === "planner worker initialized"
    );
    expect(init?.data?.engine_kind).toBe("wasm");

    await page.reload();
    await waitForShell(page);
    await expect(page.locator("#tl .ts")).toHaveCount(2);
    expect(await page.evaluate(() => window.location.hash)).toBe(hash);
  });

  test("a legacy v1 (display names) link is migrated to v2 ids", async ({ page }) => {
    await page.goto("/#v1;t=Lyon,Paris;fi=5;fp=100;ll=0-1440");
    await waitForShell(page);
    await expect(page.locator("#tl .ts")).toHaveCount(2);
    await expect
      .poll(async () => page.evaluate(() => window.location.hash), { timeout: 5_000 })
      .toMatch(/^#v2;t=[a-z0-9-]+,[a-z0-9-]+;/);
  });

  test("an unresolvable v1 name is dropped without breaking the rest of the trip", async ({ page }) => {
    await page.goto("/#v1;t=Lyon,Atlantis;fi=5;fp=100;ll=0-1440");
    await waitForShell(page);
    await expect(page.locator("#tl .ts")).toHaveCount(1);
  });

  test("editing the hash in an open tab rehydrates the trip", async ({ page }) => {
    await exerciseTrip(page);
    // The URL commit is debounced; wait for it to settle before editing the hash.
    const hash = await waitForSettledTripHash(page);
    const ids = /^#v2;t=([^;]*)/.exec(hash)?.[1]?.split(",") ?? [];
    expect(ids).toHaveLength(2);

    // Reduce the trip to its first stop purely via the hash. The trip list only
    // re-renders once the re-derived plan returns, and the planner worker may
    // still be busy merging streamed edge geometry, so allow for that queueing.
    await page.evaluate((id) => {
      window.location.hash = `#v2;t=${id};fi=5;fp=100;ll=0-1440`;
    }, ids[0]);
    await expect(page.locator("#tl .ts")).toHaveCount(1, { timeout: 20_000 });

    // And grow it back.
    await page.evaluate((value) => {
      window.location.hash = `#v2;t=${value};fi=5;fp=100;ll=0-1440`;
    }, ids.join(","));
    await expect(page.locator("#tl .ts")).toHaveCount(2, { timeout: 20_000 });
  });
});
