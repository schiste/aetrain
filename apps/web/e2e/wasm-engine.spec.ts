import { mercatorProject, projectWorldToScreen } from "../src/map/camera-model.ts";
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

function deriveTripSuccesses(events: DiagEvent[]): number[] {
  return events
    .filter(
      (event) =>
        event.scope === "web/engine/planner-client"
        && event.message === "planner-worker-request:success"
        && event.data?.request_type === "planner/derive-trip"
        && typeof event.data?.duration_ms === "number"
    )
    .map((event) => event.data?.duration_ms ?? 0)
    .sort((a, b) => a - b);
}

/** Wait until at least `count` derive-trip round-trips have completed. */
async function waitForDeriveRoundTrips(page: Page, count: number): Promise<number[]> {
  await expect
    .poll(async () => deriveTripSuccesses(await readDiagnostics(page)).length, {
      timeout: 30_000
    })
    .toBeGreaterThanOrEqual(count);
  return deriveTripSuccesses(await readDiagnostics(page));
}

/**
 * The planner worker processes requests in order, and the one-off edge
 * geometry augmentation (large, deferred after boot) can sit ahead of a
 * derive-trip on slow runners. Measurements and settled-state assertions
 * must wait for it, or they measure queueing rather than the planner.
 */
async function waitForGeometryAugmented(page: Page): Promise<void> {
  await expect
    .poll(
      async () =>
        (await readDiagnostics(page)).some((event) => event.message === "geometry augmented"),
      { timeout: 90_000 }
    )
    .toBe(true);
}

async function addCityFromSearch(page: Page, query: string, expectedStops: number): Promise<void> {
  await page.locator("#sinput").fill(query);
  await page.locator("#sr .sri").first().click();
  await expect(page.locator("#tl .ts")).toHaveCount(expectedStops);
}

async function exerciseTrip(page: Page): Promise<void> {
  await page.goto("/");
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });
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
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });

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
    test.setTimeout(150_000);
    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });
    await waitForGeometryAugmented(page);
    await addCityFromSearch(page, "Lyon", 1);
    await addCityFromSearch(page, "Paris", 2);

    // The trip list shows a stop as soon as it is added, before its derive-trip
    // round-trip returns, so wait for both round-trips to be recorded.
    const deriveDurations = await waitForDeriveRoundTrips(page, 2);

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
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });
}

/**
 * Search fits both stops. Verify both markers project into the saved
 * viewport, including on phones where the sheet changes the map height.
 */
async function waitForSettledTripHash(page: Page): Promise<string> {
  await expect.poll(async () => {
    const hash = await page.evaluate(() => decodeURIComponent(window.location.hash));
    const match = /^#v2;t=lyon-fr-q456,paris-fr-q90;.*ui\.map=([\d.]+)\/([\d.]+)\/([\d.]+)/.exec(hash);
    const box = await page.locator("#map").boundingBox();
    if (!match || !box) return false;
    const camera = { zoom: Number(match[1]), lat: Number(match[2]), lon: Number(match[3]) };
    if (camera.lat < 46 || camera.lat > 48 || camera.lon < 3 || camera.lon > 4) return false;
    return [mercatorProject(4.84, 45.76), mercatorProject(2.35, 48.86)].every(point => {
      const { x, y } = projectWorldToScreen(point, camera, { x: box.width, y: box.height });
      return x > 0 && x < box.width && y > 0 && y < box.height;
    });
  }, { timeout: 15_000 }).toBe(true);
  // The auto population filter (`fp=`) follows the zoom while the camera
  // settles, so also wait until the hash stops changing before sampling it.
  let previous = await page.evaluate(() => window.location.hash);
  await expect
    .poll(
      async () => {
        await page.waitForTimeout(600);
        const current = await page.evaluate(() => window.location.hash);
        const stable = current === previous;
        previous = current;
        return stable;
      },
      { timeout: 10_000 }
    )
    .toBe(true);
  return previous;
}

test.describe("aetrain canonical city ids", () => {
  test("trip hash is written as v2 with canonical ids and survives reload", async ({ page }) => {
    test.setTimeout(150_000);
    await exerciseTrip(page);
    // Leg bounds in the hash (`ll=`) derive from the last stop's derive-trip,
    // which can land after the stop appears and the camera settles.
    await waitForDeriveRoundTrips(page, 2);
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
    await waitForDeriveRoundTrips(page, 1);
    expect(await waitForSettledTripHash(page)).toBe(hash);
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
    test.setTimeout(150_000);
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
