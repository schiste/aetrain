import { test, expect } from "@playwright/test";
import { resolve } from "node:path";

// Opt-in. Use the real production bundle with the matching local release
// archives so the browser does not need R2 CORS access from a test port.
test.skip(process.env.E2E_REGIONAL !== "1", "requires local release artifacts");
test.use({ serviceWorkers: "block" });
test("mobile rail map and dated regional timetable", async ({ page }, testInfo) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  test.setTimeout(180000);
  await page.route("https://*.r2.dev/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    const root = path.startsWith("/departures/") ? "data/build/release-schedules/public" : "dist-data";
    await route.fulfill({
      path: resolve("../..", root, "." + path),
      headers: { "Access-Control-Allow-Origin": "*" }
    });
  });
  const shape = page.waitForResponse((response) => response.url().endsWith("/regional/track-corse.json"), {
    timeout: 90000
  });
  await page.goto("/#v2;t=fr-cfc-bas,fr-cfc-aja");
  await expect(page.getByRole("button", { name: "Plan journey" })).toBeVisible({ timeout: 60000 });
  await expect(page.locator("#map-legend")).toContainText("All railways", { timeout: 30000 });
  expect((await shape).ok()).toBe(true);
  await page.screenshot({ path: testInfo.outputPath("map.png"), scale: "css" });
  await page.getByRole("button", { name: "Plan journey" }).click();
  await page.getByRole("button", { name: "Trains", exact: true }).click();
  await page.getByLabel("Departure date").fill("2026-12-14");
  await page.getByRole("button", { name: "Search trains" }).click();
  await expect(page.getByRole("button", { name: "Choose train" }).first()).toBeVisible({ timeout: 30000 });
  await expect(page.locator(".jr-results")).toContainText("15:48");
  await page.screenshot({ path: testInfo.outputPath("trains.png"), scale: "css" });

  expect(
    await page.locator("dialog.journey section").evaluate((el) => el.scrollWidth - el.clientWidth)
  ).toBeLessThan(2);
  await page.keyboard.press("Escape");
  await page.locator("#sinput").fill("Edinburgh");
  const waverley = page.getByRole("button", { name: /Locate Edinburgh Waverley/ });
  await expect(waverley).toBeVisible({ timeout: 30000 });
  await waverley.click();
  await expect.poll(() => decodeURIComponent(page.url()), { timeout: 15000 }).toContain("55.95");
  await page.screenshot({ path: testInfo.outputPath("edinburgh.png"), scale: "css" });
  const card = page.getByRole("region", { name: "Mapped station" });
  await expect(card).toContainText("Edinburgh Waverley");
  await card.getByRole("button", { name: "Close station" }).click();
  await expect(card).toBeHidden();
  const map = await page.locator("#map").boundingBox();
  if (!map) throw new Error("Missing map bounds");
  await page.touchscreen.tap(map.x + map.width / 2, map.y + map.height / 2);
  await expect(card).toContainText("Edinburgh Waverley");
  await expect(card.getByRole("link")).toHaveAttribute("href", /nationalrail/);
  await expect(page).toHaveURL(/fr-cfc-bas.*fr-cfc-aja/);
  expect(errors).toEqual([]);
});
