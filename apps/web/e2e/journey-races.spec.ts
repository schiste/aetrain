import { expect, test } from "@playwright/test";

test("old timetable events cannot overwrite a new search or a reset", async ({ page }) => {
  await page.goto("/#v2;t=lyon-fr-q456,paris-fr-q90");
  await expect(page.locator("#tl .ts")).toHaveCount(2);
  await page.evaluate(() => {
    class TimetableWorker {
      onmessage?: (event: MessageEvent) => void;
      onerror?: () => void;
      postMessage() {
        this.onmessage?.(new MessageEvent("message", { data: { progress: 1, total: 3 } }));
      }
      terminate() {
        // Simulate an already queued delivery even after termination.
        window.addEventListener("deliver-late", () => {
          this.onmessage?.(new MessageEvent("message", { data: { progress: 2, total: 3 } }));
          this.onerror?.();
        }, { once: true });
      }
    }
    window.Worker = new Proxy(window.Worker, {
      construct(target, args) {
        return String(args[0]).includes("journey.worker")
          ? new TimetableWorker()
          : Reflect.construct(target, args);
      }
    });
  });
  await page.getByRole("button", { name: "Trains", exact: true }).click();
  const search = page.getByRole("button", { name: "Search trains" });
  const results = page.locator("dialog.journey .jr-results");
  await search.click();
  await expect(results).toContainText("1 / 3");
  await search.click();
  await page.evaluate(() => window.dispatchEvent(new Event("deliver-late")));
  await expect(results).toContainText("1 / 3");
  await page.getByRole("checkbox", { name: /Include one change/ }).check();
  await page.evaluate(() => window.dispatchEvent(new Event("deliver-late")));
  await expect(results).toBeEmpty();
});

test("clearing saved data keeps an older Tickets dialog from restoring quotes", async ({ page }) => {
  await page.goto("/#v2;t=lyon-fr-q456,paris-fr-q90");
  await expect(page.locator("#tl .ts")).toHaveCount(2);
  const dialog = page.locator("dialog.journey");
  const open = async () => {
    await page.locator(".journey-open").click();
    await dialog.getByRole("button", { name: "Tickets", exact: true }).click();
  };
  const pass = dialog.getByLabel("Pass price");
  await open();
  await pass.fill("125");
  await page.keyboard.press("Escape");
  await open();
  await expect(pass).toHaveValue("125");
  await page.evaluate(() => localStorage.removeItem("aetrain.journey.v1"));
  await pass.fill("145");
  await expect(dialog.getByRole("status")).toContainText("Saved data changed");
  await page.keyboard.press("Escape");
  await open();
  await expect(pass).toHaveValue("");
  expect(await page.evaluate(() => localStorage.getItem("aetrain.journey.v1"))).toBeNull();
});
