import { expect, test } from "@playwright/test";

test("the route follows stop order and each leg opens its own train search", async ({ page }) => {
  await page.goto("/#v2;t=paris-fr-q90,lyon-fr-q456,paris-fr-q90");
  await expect(page.locator("#tl .ts")).toHaveCount(3);
  const dialog = page.locator("dialog.journey");
  await page.locator(".journey-open").click();
  await expect(dialog.getByRole("listitem")).toHaveCount(3);
  await expect(dialog.locator(".jr-stop strong")).toHaveText(["Paris", "Lyon", "Paris"]);
  await dialog.getByRole("article", { name: "Lyon to Paris" }).getByRole("button", { name: "Find trains" }).click();
  await expect(dialog.getByLabel("Journey leg")).toHaveValue("2. Lyon → Paris");
  const tools = dialog.getByRole("navigation");
  await tools.getByRole("button", { name: "Trains" }).focus();
  await page.keyboard.press("ArrowLeft");
  await expect(tools.getByRole("button", { name: "Route" })).toBeFocused();
  await expect(dialog.getByLabel("Journey leg")).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(dialog.getByRole("listitem")).toHaveCount(3);
  await page.keyboard.press("Escape");
  await expect(page.locator(".journey-open")).toBeFocused();
});

test("narrow phones can reach every journey tool without page overflow", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  await page.goto("/#v2;t=paris-fr-q90,lyon-fr-q456");
  await expect(page.locator("#tl .ts")).toHaveCount(2);
  await page.locator(".journey-open").click();
  const dialog = page.locator("dialog.journey");
  for (const name of ["Route", "Trains", "Tickets", "Places", "Explore"]) {
    await dialog.locator("nav").getByRole("button", { name, exact: true }).click();
    const view = dialog.getByRole("region", { name, exact: true });
    await expect(view).toBeVisible();
    expect(await view.evaluate(el => el.scrollWidth - el.clientWidth), name).toBeLessThan(2);
  }
  await expect(dialog.getByRole("button", { name: "Direct only" })).toBeInViewport();
});
