import { test, expect } from "@playwright/test";
import { resolve } from "node:path";

// Opt-in. Use the real production bundle with the matching local release
// archives so the browser does not need R2 CORS access from a test port.
test.skip(process.env.E2E_REGIONAL !== "1", "requires local release artifacts");
test.use({ serviceWorkers: "block" });
test("mobile rail map and dated regional timetable", async ({ page }, testInfo) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  test.setTimeout(480000);
  page.on("console", (message) => {
    if (message.type() === "error" || message.type() === "warning") console.warn(message.text().slice(0, 320));
  });
  page.on("requestfailed", (request) => console.warn(request.url(), request.failure()?.errorText));
  await page.route("https://*.r2.dev/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    const root = path.startsWith("/departures/") ? "data/build/release-schedules/public" : "dist-data";
    await route.fulfill({
      path: resolve("../..", root, "." + path),
      headers: { "Access-Control-Allow-Origin": "*" }
    });
  });
  const shape = page.waitForResponse((response) => response.url().endsWith("/regional/track-corse.json"), {
    timeout: 150000
  });
  await page.goto("/#v2;t=fr-cfc-bas,fr-cfc-aja");
  await expect(page.getByRole("button", { name: "Plan journey" })).toBeVisible({ timeout: 120000 });
  await expect(page.locator("#map-legend")).toContainText("All railways", { timeout: 30000 });
  expect((await shape).ok()).toBe(true);
  // The response can arrive before projection and the next paint.
  await expect.poll(() => page.locator("canvas.routes").evaluate((node) => {
    const canvas = node as HTMLCanvasElement;
    const pixels = canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height);
    return new Uint32Array(pixels.data.buffer).some(pixel => pixel !== 0);
  }), { timeout: 30000 }).toBe(true);
  await page.screenshot({ path: testInfo.outputPath("map.png"), scale: "css" });
  await page.getByRole("button", { name: "Plan journey" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Trains", exact: true }).click();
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
  await expect(page.locator('#sr [data-city-id="edinburgh-gb-5327dd7b"]')).toBeVisible({ timeout: 30000 });
  await page.locator('#sr [data-city-id="edinburgh-gb-5327dd7b"]').click();
  await expect(page).toHaveURL(/edinburgh-gb-5327dd7b/, { timeout: 15000 });
  // Bo'ness is a heritage station outside the regular national timetable.
  await page.goto("about:blank");
  const stations = page.waitForResponse((response) => response.url().endsWith("/rail-atlas/stations.json"), {
    timeout: 150000
  });
  await page.goto("/#v2;ui.map=14.000%2F56.01796%2F-3.60050");
  expect((await stations).ok()).toBe(true);
  const card = page.getByRole("region", { name: "Mapped station" });
  const map = await page.locator("#map").boundingBox();
  if (!map) throw new Error("Missing map bounds");
  await expect(async () => {
    await page.touchscreen.tap(map.x + map.width / 2, map.y + map.height / 2);
    await expect(card).toBeVisible({ timeout: 1000 });
  }).toPass({ timeout: 30000 });
  await expect(card).toContainText("Bo'ness");
  await expect(card.getByRole("link")).toHaveAttribute("href", /nationalrail/);
  await expect(page).not.toHaveURL(/;t=[^;]+/);
  await card.getByRole("button", { name: "Close station" }).click();
  await expect(card).toBeHidden();
  await page.goto("about:blank");
  await page.goto("/#v2;t=london-st-pancras-int-gb-8641c358,edinburgh-gb-5327dd7b");
  await page.getByRole("button", { name: "Plan journey" }).click({ timeout: 120000 });
  await page.getByRole("dialog").getByRole("button", { name: "Trains", exact: true }).click();
  await page.getByLabel("Departure date").fill("2026-12-14");
  await page.getByRole("button", { name: "Search trains" }).click();
  await expect(page.locator(".jr-results")).toContainText(/Kings Cross|King.s Cross/i, { timeout: 45000 });
  await expect(page.getByRole("button", { name: "Choose train" }).first()).toBeVisible();
  expect(errors).toEqual([]);
});
