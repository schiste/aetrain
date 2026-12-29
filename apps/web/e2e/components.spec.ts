import { expect, test, type Page } from "@playwright/test";

// Lightweight integration coverage for the custom elements, mounted
// inside the live preview server. We piggy-back on the shipped shell
// rather than mounting them in isolation so we exercise the AppContext
// wiring.

async function expandSheetIfMobile(page: Page): Promise<void> {
  const handle = page.locator(".sheet-handle");
  if (await handle.isVisible().catch(() => false)) {
    if ((await page.locator("#side").getAttribute("data-sheet-state")) === "peek") {
      await handle.click();
    }
  }
}

test.describe("aetrain components", () => {
  test("dataset meta line surfaces the loaded production dataset description", async ({
    page
  }) => {
    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, {
      timeout: 30_000
    });

    // On phones the sheet starts in "peek" (search + actions only); open it to
    // reach the header and the trip list.
    const sheetHandle = page.locator(".sheet-handle");
    if (await sheetHandle.isVisible().catch(() => false)) {
      await sheetHandle.click();
    }

    // The source-meta line is now read-only and renders the dataset
    // description served from the runtime artifact.
    await expect(page.locator("#source-meta")).toBeVisible();
    await expect(page.locator("#source-meta")).not.toContainText(/Loading/);
  });

  test("trip list renders the empty hint when no stops are present, then the stop after a search", async ({
    page
  }) => {
    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, {
      timeout: 30_000
    });

    // On phones the sheet starts in "peek" (search + actions only); open it to
    // reach the header and the trip list.
    const sheetHandle = page.locator(".sheet-handle");
    if (await sheetHandle.isVisible().catch(() => false)) {
      await sheetHandle.click();
    }

    // Empty state.
    await expect(page.locator("#tl #empty")).toBeVisible();

    // Add Lyon via search and assert the stop landed in the list.
    await page.locator("#sinput").fill("Lyon");
    const firstResult = page.locator("#sr .sri").first();
    await expect(firstResult).toBeVisible({ timeout: 5_000 });
    await firstResult.click();

    await expect(page.locator("#tl .ts")).toHaveCount(1);
    await expect(page.locator("#tl .ts .cn")).toContainText(/Lyon/);
    await expect(page.locator("#tl #empty")).toHaveCount(0);
  });
  test("a two-stop trip shows a leg card, a timeline and persists days in city in the URL", async ({
    page
  }) => {
    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, {
      timeout: 30_000
    });

    for (const query of ["Paris", "Lyon"]) {
      await page.locator("#sinput").fill(query);
      const result = page.locator("#sr .sri").first();
      await expect(result).toBeVisible({ timeout: 5_000 });
      await result.click();
      const times = page.getByRole("button", { name: "Travel time from " + query });
      await expect(times).toHaveAttribute("aria-pressed", query === "Paris" ? "true" : "false");
      if (query === "Paris") await times.click();
    }
    const limit = page.getByLabel("Maximum travel time from current stop");
    await limit.selectOption("30");
    await expect(page).toHaveURL(/ll=0-30(?:;|$)/);
    await page.getByRole("button", { name: "Travel time from Lyon" }).click();
    await expect(limit).toHaveValue("30");
    await limit.selectOption("all");
    await expandSheetIfMobile(page);
    await expect(page.locator("#tl .ts")).toHaveCount(2);

    // Leg card sits under the segment badge of the second stop.
    const card = page.locator("#tl .ts").nth(1).locator(".leg-card");
    await expect(card).toBeVisible({ timeout: 10_000 });
    await expect(card).toHaveAttribute("role", "group");
    await expect(card.locator(".lc-chip").first()).toContainText(/Direct|change|unknown/i);
    // The fixture ships edge-details + booking-providers, so the lazily loaded
    // frequency, operator and booking link must appear.
    await expect(card.locator(".lc-ops")).toContainText(/SNCF/, { timeout: 15_000 });
    await expect(card.locator(".lc-freq")).toBeVisible();
    await expect(card.locator("a.lc-book").first()).toBeVisible();
    // Any Book link must open safely in a new tab.
    for (const link of await card.locator("a.lc-book").all()) {
      await expect(link).toHaveAttribute("target", "_blank");
      await expect(link).toHaveAttribute("rel", /noopener/);
      await expect(link).toHaveAttribute("rel", /noreferrer/);
      await expect(link).toHaveAttribute("href", /^https:\/\//);
    }

    // Timeline: totals plus one labelled days input per stop.
    const timeline = page.locator("ae-trip-timeline");
    await expect(timeline.locator(".tl-stat", { hasText: "Legs" })).toContainText("1");
    const firstDays = timeline.locator("input.tl-days-input").first();
    await expect(firstDays).toBeVisible();
    await firstDays.fill("3");
    await firstDays.press("Enter");
    await firstDays.blur();

    await expect
      .poll(async () => page.evaluate(() => window.location.hash))
      .toMatch(/;d=3(;|$)/);
    await expect(timeline.locator(".tl-stat", { hasText: "Days in cities" })).toContainText("3");

    await page.reload();
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, {
      timeout: 30_000
    });
    await expandSheetIfMobile(page);
    await expect(page.locator("ae-trip-timeline input.tl-days-input").first()).toHaveValue("3");
  });
});

test.describe("journey download", () => {
  // Requests served by the service worker bypass page.route.
  test.use({ serviceWorkers: "block" });
  test("closing and reopening the journey tools during download mounts only the latest tab", async ({ page }) => {
    let resume: () => void = () => { throw new Error("Missing panel request"); };
    const pending = new Promise<void>(resolve => { resume = () => { resolve(); }; });
    await page.route("**/assets/panel-*.js", async route => {
      await pending;
      await route.continue();
    });
    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i);
    const nav = page.locator(".journey-nav");
    const dialog = page.locator("dialog.journey");
    await nav.getByRole("button", { name: "Trains" }).click();
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await nav.getByRole("button", { name: "Places" }).click();
    await expect(dialog).toBeVisible();
    await dialog.evaluate(element => {
      let count = 0;
      new MutationObserver(changes => {
        for (const change of changes) {
          for (const node of Array.from(change.addedNodes)) {
            if (node instanceof HTMLElement && node.matches("header")) count++;
          }
        }
        element.setAttribute("data-mount-count", String(count));
      }).observe(element, { childList: true });
    });
    resume();
    await expect(dialog.getByRole("heading", { name: "Explore a city" })).toBeVisible();
    await expect(dialog).toHaveAttribute("data-mount-count", "1");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
  });
});

test("Explore recalculates destinations when time and direct filters change", async ({ page }) => {
  await page.goto("/#v2;t=paris-fr-q90");
  await expect(page.locator("#tl .ts")).toHaveCount(1);
  await page.locator(".journey-open").click();
  const dialog = page.locator("dialog.journey");
  await expect(dialog.getByRole("heading", { name: "From Paris" })).toBeVisible();
  await dialog.getByRole("button", { name: "8h", exact: true }).click();
  await expect(dialog).toContainText("destinations within 8h");
  const direct = dialog.getByRole("button", { name: "Direct only" });
  await direct.click();
  await expect(direct).toHaveAttribute("aria-pressed", "true");
  await expect(dialog).toContainText("Only routes marked direct");
  await direct.click();
  await expect(dialog.locator("article").first()).toBeVisible();
  await dialog.getByRole("button", { name: "2h", exact: true }).click();
  await expect(dialog).toContainText("destinations within 2h");
});
