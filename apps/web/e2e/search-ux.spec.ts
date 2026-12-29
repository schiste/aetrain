import { expect, test, type Page } from "@playwright/test";
import { assertBootArtifact } from "../src/data/boot-artifact.ts";

async function open(page: Page, path = "/") {
  await page.goto(path);
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 20_000 });
  return page.getByRole("combobox", { name: "Search for a city to add to your trip" });
}

test("Enter selects the unique normalized name among suggestions, after IME confirmation", async ({ page }) => {
  const input = await open(page);
  await input.fill("  KÖLN  ");
  await expect(page.locator("#sr .sri").nth(1)).toBeVisible();
  await input.dispatchEvent("keydown", { key: "Enter", isComposing: true });
  await expect(input).toHaveValue("  KÖLN  ");
  await expect(page.locator("#sv-s")).toHaveText("0");
  await input.press("Enter");
  await expect(page).toHaveURL(/t=koln-de-e272bc81/);
  await expect(input).toHaveValue("");
  await expect(page.getByRole("button", { name: "Clear search" })).toBeHidden();
});

test("arrow navigation overrides the exact name", async ({ page }) => {
  const input = await open(page);
  await input.fill("Bonn");
  await expect(page.locator("#sr .sri").nth(1)).toBeVisible();
  await input.press("ArrowUp");
  const option = page.locator('#sr [aria-selected="true"]');
  await expect(option).not.toHaveAttribute("data-city", "Bonn");
  const id = await option.getAttribute("data-city-id");
  await input.press("Enter");
  await expect(page).toHaveURL(new RegExp("t=" + id));
});

test.describe("same-name cities", () => {
  test.use({ serviceWorkers: "block" });
  test("Enter waits for an explicit choice when two names normalize identically", async ({ context, page }) => {
    await context.route("**/datasets/*/boot.json", async route => {
      const response = await route.fetch();
      const data: unknown = await response.json();
      assertBootArtifact(data, "search fixture");
      data.cities.name = data.cities.name.map(name => name === "Bonn Beuel" ? "Bónn" : name);
      await route.fulfill({ response, json: data });
    });
    const input = await open(page);
    await input.fill("Bonn");
    await expect(page.locator("#sr").getByText("Bónn", { exact: true })).toBeVisible();
    await input.press("Enter");
    await expect(input).toHaveValue("Bonn");
    await expect(page.locator("#sv-s")).toHaveText("0");
    await input.press("ArrowDown");
    await input.press("Enter");
    await expect(page.locator("#sv-s")).toHaveText("1");
  });
});

test("clear is keyboard and touch accessible, keeps focus and cancels pending input", async ({ page, isMobile }) => {
  const input = await open(page);
  const clear = page.getByRole("button", { name: "Clear search" });
  await expect(clear).toBeHidden();
  await input.fill("Bonn");
  await expect(input).toHaveAttribute("aria-expanded", "true");
  await input.press("ArrowDown");
  await input.press("Tab");
  await expect(clear).toBeFocused();
  await clear.press("Space");
  await expect(input).toBeFocused();
  await expect(input).toHaveValue("");
  await expect(input).not.toHaveAttribute("aria-activedescendant", /.+/);
  await expect(clear).toBeHidden();

  await input.fill("Paris");
  await expect(input).toHaveAttribute("aria-expanded", "true");
  if (isMobile) await clear.tap();
  else await clear.click();
  await expect(input).toBeFocused();
  await expect(page.locator("#sr")).toBeHidden();

  // Both actions in the same task, before the debounce timer can run.
  await page.clock.install();
  await input.evaluate((field: HTMLInputElement) => {
    field.value = "Lyon";
    field.dispatchEvent(new Event("input", { bubbles: true }));
    field.closest("ae-search")?.querySelector<HTMLButtonElement>(".search-clear")?.click();
  });
  await page.clock.runFor(350);
  await expect(input).toHaveValue("");
  await expect(input).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator("#sr-live")).toBeEmpty();
  await expect(page).not.toHaveURL(/ui\.q=/);
});

test("journey search prompts distinguish a first stop, an append and an internal gap", async ({ page }) => {
  const input = await open(page);
  const launch = page.locator(".journey-open");
  const dialog = page.locator("dialog.journey");
  await launch.click();
  await dialog.getByRole("button", { name: "Search cities" }).click();
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("placeholder", "Search for a starting city");

  await open(page, "/#v2;t=paris-fr-q90,lyon-fr-q456");
  await expect(page.locator("#sv-s")).toHaveText("2");
  await launch.click();
  await dialog.getByRole("button", { name: /Add destination/ }).click();
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("placeholder", "Add another city");
  await input.press("Escape");
  await launch.click();
  await dialog.getByRole("button", { name: "Insert stop" }).click();
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("placeholder", "Insert a city between Paris and Lyon…");
});
