import { expect, test, type Page } from "@playwright/test";

// UX-review regression suite: search reliability, plain-language copy, debug
// controls gating, share/help affordances, "not covered" messaging, via
// collapse, and the mobile sheet layout.

// The dataset boots a wasm engine and streams geometry; on loaded CI/dev
// machines that alone can take a good part of the default 30s budget.
test.beforeEach(async ({ page: _page }, testInfo) => {
  testInfo.setTimeout(300_000);
});

test("typing during dataset loading keeps focus and returns the first query", async ({ page }) => {
  let resume!: () => void;
  const gate = new Promise<void>(resolve => { resume = resolve; });
  await page.route("**/datasets/current.json", async route => {
    await gate;
    await route.continue();
  });
  await page.goto("/", { waitUntil: "domcontentloaded" });
  const input = page.locator("#sinput");
  try {
    await input.fill("Paris");
  } finally {
    resume();
  }
  await expect(page.locator('#sr [data-city="Paris"]').first()).toBeVisible({ timeout: 15000 });
  await expect(input).toBeFocused();
  await expect(input).toHaveValue("Paris");
});

async function ready(page: Page, path = "/"): Promise<void> {
  await page.goto(path);
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });
}

async function expandSheetIfMobile(page: Page): Promise<void> {
  const handle = page.locator(".sheet-handle");
  if (await handle.isVisible().catch(() => false)) {
    if ((await page.locator("#side").getAttribute("data-sheet-state")) === "peek") {
      await handle.click();
    }
  }
}

test.describe("search reliability (regression)", () => {
  // Root cause: a user's search-cities request queued behind long synchronous
  // augment-geometry work in the single-threaded planner worker, and the
  // dropdown was hidden whenever there were zero matches. The engine now
  // prioritises searches, and the UI shows "Searching…" while pending.
  test("typing a full city name always yields a dropdown, with varied timing", async ({ page }) => {
    await ready(page);
    const input = page.locator("#sinput");
    await input.focus();
    const names = ["Lyon", "Paris", "Koln", "Bruxelles"];
    for (let i = 0; i < 4; i += 1) {
      const name = names[i % names.length] as string;
      await input.fill("");
      await input.pressSequentially(name, { delay: 10 + (i % 4) * 45 });
      // Invariant 1: the panel is never blank. Either results (possibly the
      // previous query's while the new one is in flight) or the "Searching…"
      // note is on screen shortly after typing stops.
      await expect(page.locator("#sr .sri, #sr-note").first()).toBeVisible({ timeout: 10_000 });
      // Invariant 2: the real results arrive. The planner worker cannot
      // pre-empt a long geometry merge, so on a loaded machine this can take
      // a while; it must still arrive.
      await expect(page.locator("#sr .sri").first()).toBeVisible({ timeout: 90_000 });
    }
  });

  test("an unknown city explains that it is not covered yet", async ({ page }) => {
    await ready(page);
    await page.locator("#sinput").fill("Lisbon");
    const note = page.locator("#sr-note");
    await expect(note).toContainText(/No station found for/i, { timeout: 8_000 });
    await expect(note).toContainText(/Portugal/);
    await expect(note).toContainText(/isn.t covered yet/i);
    await expect(note).toContainText(/Stops in this dataset:.*France/);
    const link = note.getByRole("link", { name: /Google Maps/ });
    await expect(link).toHaveAttribute("href", /destination=Lisbon%2C\+Portugal/);
    await page.locator("#sinput").press("Tab");
    await expect(link).toBeFocused();
  });
});

test.describe("plain language and discoverability", () => {
  test("header and counter use plain wording", async ({ page }) => {
    await ready(page);
    await expect(page.locator("#source-meta")).toContainText(/Rail trips across \d+ countries/);
    await expect(page.locator("#source-meta")).toContainText(/data from \d+ sources/);
    await expect(page.locator("#citycount")).toContainText(/\d+ cities shown — adjust filters/);
    await expect(page.locator("#map-legend")).toContainText("Not covered yet");
  });

  test("debug controls are hidden by default and shown with ?debug=1", async ({ page }) => {
    await ready(page);
    await expect(page.locator("ae-debug-toggles button")).toHaveCount(0);
    await ready(page, "/?debug=1");
    await expect(page.locator("ae-debug-toggles button").first()).toBeVisible();
  });

  test("help dialog opens, traps focus, closes and restores focus", async ({ page }) => {
    await ready(page);
    const opener = page.locator(".ae-help-open");
    await opener.click();
    const dialog = page.locator(".ae-help-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText(/shortcuts|keyboard/i);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(opener).toBeFocused();
  });

  test("filter sliders carry inline help", async ({ page }) => {
    await ready(page);
    await page.locator("#citycount").click();
    await expect(page.locator(".filters summary")).toBeFocused();
    await expect(page.locator("#fh-int")).toBeVisible();
    await expect(page.locator("#fh-pop")).toBeVisible();
  });
});

test.describe("share link", () => {
  test("Share link copies the URL and announces it politely", async ({ page, context }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await ready(page, "/#v2;t=paris-fr-q90,lyon-fr-q456");
    await expect(page.locator("#sv-s")).toHaveText("2", { timeout: 30_000 });
    await page.locator("#shareBtn").click();
    await expect(page.locator("#action-status")).toContainText(/copied/i);
    await expect(page.locator("#action-status")).toHaveAttribute("aria-live", "polite");
    const clip = await page.evaluate(() => navigator.clipboard.readText());
    expect(clip).toContain("#v2");
  });
});

test.describe("trip list", () => {
  test("long legs collapse intermediate stops behind an accessible toggle", async ({ page }) => {
    // Deep link: a Paris -> Koln trip has many intermediate stops in the fixture.
    await ready(page, "/#v2;t=paris-fr-q90,koln-de-e272bc81");
    await expandSheetIfMobile(page);
    const toggle = page.locator(".via-toggle").first();
    await expect(toggle).toBeVisible({ timeout: 30_000 });
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    await expect(page.locator(".via-all").first()).toBeVisible();
  });
});

test.describe("mobile sheet", () => {
  test("pinch zooms both ways and releasing fingers does not select a city", async ({ page, isMobile }) => {
    test.skip(!isMobile, "touch device only");
    await ready(page, "/#v2;ui.map=6.000%2F48.8500%2F2.3500");
    const zoom = () => page.evaluate(() => Number(/ui\.map=([0-9.]+)/.exec(location.hash)?.[1]));
    await expect.poll(zoom, { timeout: 15000 }).toBeCloseTo(6);
    const client = await page.context().newCDPSession(page);
    const points = (distance: number) => [
      { x: 190 - distance, y: 270, id: 1 },
      { x: 190 + distance, y: 270, id: 2 }
    ];
    async function pinch(from: number, to: number) {
      await client.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: points(from) });
      for (let step = 1; step <= 5; step++) {
        const distance = from + (to - from) * step / 5;
        await client.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: points(distance) });
      }
      await client.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    }
    await pinch(50, 100);
    await expect.poll(zoom, { timeout: 10000 }).toBeCloseTo(7, 1);
    await pinch(100, 50);
    await expect.poll(zoom, { timeout: 10000 }).toBeCloseTo(6, 1);
    expect(page.url()).not.toContain("t=paris");
    await expect(page.locator("#side")).toHaveAttribute("data-sheet-state", "peek");
  });

  test("peek shows search, data sources reachable and no overlap with zoom", async ({ page, isMobile }) => {
    test.skip(!isMobile, "mobile only");
    await ready(page);
    await expect(page.locator("#side")).toHaveAttribute("data-sheet-state", "peek");
    await expect(page.locator("#sinput")).toBeInViewport();

    const attr = await page.locator(".ae-attr-line").boundingBox();
    const zoom = await page.locator("#map button", { hasText: "+" }).first().locator("..").boundingBox();
    if (attr && zoom) {
      const overlap =
        attr.x < zoom.x + zoom.width &&
        attr.x + attr.width > zoom.x &&
        attr.y < zoom.y + zoom.height &&
        attr.y + attr.height > zoom.y;
      expect(overlap).toBe(false);
    }

    await page.locator(".ae-attr-open").click();
    await expect(page.locator(".ae-attr-dialog")).toBeVisible();
  });

  test("search results are not clipped", async ({ page, isMobile }) => {
    test.skip(!isMobile, "mobile only");
    await ready(page);
    await page.locator("#sinput").fill("Lyon");
    const items = page.locator("#sr .sri");
    await expect(items.first()).toBeVisible({ timeout: 20_000 });
    expect(await items.count()).toBeGreaterThan(1);
    await expect(items.nth(1)).toBeInViewport();
  });
});

test.describe("initial view", () => {
  test("fits the network on first load", async ({ page }) => {
    await ready(page);
    // The hash records the map view once the fit has been applied; a fit to
    // the network lands well below the closed-in zoom levels.
    await expect
      .poll(async () => page.evaluate(() => /ui\.map=(\d+(?:\.\d+)?)/.exec(location.hash)?.[1] ?? ""), {
        timeout: 10_000
      })
      .not.toBe("");
    const zoom = Number(await page.evaluate(() => /ui\.map=(\d+(?:\.\d+)?)/.exec(location.hash)?.[1] ?? "99"));
    // The network fit is capped at zoom 7; the small e2e fixture region fits
    // at ~6.4-6.8 (full Europe fits near 4), so "below the cap" proves a fit.
    expect(zoom).toBeLessThan(7);
  });
});

test("start from a suggested city, then add a stop by keyboard", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await ready(page);
  await expect(page.locator("#shareBtn")).toBeHidden();
  await expect(page.getByRole("button", { name: "Zoom in" })).toBeVisible();
  await expandSheetIfMobile(page);
  await expect(page.locator(".filters")).not.toHaveAttribute("open", "");
  await page.getByRole("button", { name: "Start in Paris, France" }).click();
  await expect(page.locator("#sv-s")).toHaveText("1");
  await expect(page.locator("#shareBtn")).toBeVisible();
  const search = page.locator("#sinput");
  await search.fill("Lyon");
  await expect(page.locator("#sr .sri").first()).toBeVisible();
  await search.press("ArrowDown");
  await search.press("Enter");
  await expect(search).toHaveValue("");
  await expect(page.locator("#sv-s")).toHaveText("2");
  await expect(page.locator("#fit-view")).toHaveAttribute("aria-label", "Fit trip on map");
  await expect(page.locator("#tl .tt:not(.pending):not(.err)")).toBeVisible();
});

test("narrow phones keep trip actions and search reachable", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 568 });
  await ready(page, "/#v2;t=paris-fr-q90,lyon-fr-q456");
  await expect(page.locator(".sheet-summary")).toContainText("2 stops");
  for (const selector of ["#sinput", "#shareBtn", "#copyBtn", ".sheet-handle"]) {
    await expect(page.locator(selector)).toBeInViewport({ ratio: 1 });
  }
  await expect(page.locator("ae-trip-timeline")).toBeHidden();
  await expandSheetIfMobile(page);
  await expect(page.locator(".tl-days-input").first()).toBeVisible();
});
