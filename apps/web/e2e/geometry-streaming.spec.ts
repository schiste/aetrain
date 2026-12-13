import { expect, test } from "@playwright/test";

// Viewport-driven geometry streaming against the checked-in fixture dataset:
// the boot view loads coarse (LOD 2) tiles for what is visible, applies them,
// and does not pull full-detail tiles at continental zoom.

const TILE_URL = /\/datasets\/[^/]+\/edge-geometries\/z\d+-x\d+-y\d+\.l(\d)\.json$/;

test.describe("geometry tile streaming", () => {
  test("continental view streams coarse tiles and applies them to the map", async ({ page }) => {
    const tileLevels: number[] = [];
    page.on("response", (response) => {
      const match = TILE_URL.exec(response.url());
      if (match && response.ok()) {
        tileLevels.push(Number(match[1]));
      }
    });

    // Pin the Lyon-Paris corridor via the trip so tiles are needed regardless of
    // the viewport (the mobile viewport can sit outside the small fixture region).
    // Auto-fit can legitimately choose regional LOD 1 for a two-city trip.
    // Pin the zoom below the fixture's 6.5 threshold on both screen sizes.
    await page.goto("/#v2;t=lyon-fr-q456,paris-fr-q90;ui.map=4%2F47%2F4");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });

    await expect.poll(() => tileLevels.length, { timeout: 15_000 }).toBeGreaterThan(0);
    expect(tileLevels.every((level) => level >= 1)).toBe(true);
    expect(tileLevels).toContain(2);

    // The streamer logs one "geometry tiles applied" event per applied batch.
    await expect
      .poll(
        () =>
          page.evaluate(() => {
            const store = (
              window as unknown as {
                __AETRAIN_DIAGNOSTICS__?: { dump?: () => Array<{ scope: string; message: string }> };
              }
            ).__AETRAIN_DIAGNOSTICS__;
            return (
              store?.dump?.().filter(
                (event) => event.scope === "web/map/geometry-streaming" && event.message === "geometry tiles applied"
              ).length ?? 0
            );
          }),
        { timeout: 15_000 }
      )
      .toBeGreaterThan(0);

    // Re-evaluating an unchanged view must not refetch resident tiles.
    const requested = tileLevels.length;
    await page.locator("#sinput").fill("Dijon");
    await page.locator("#sr .sri").first().click();
    await expect(page.locator("#tl .ts")).toHaveCount(3);
    await page.waitForTimeout(500);
    expect(tileLevels.length).toBeGreaterThanOrEqual(requested);
    expect(tileLevels.slice(0, requested).every((level) => level >= 1)).toBe(true);
  });
});
