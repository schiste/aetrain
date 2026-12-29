import { expect, test, type Page } from "@playwright/test";

test.use({ timezoneId: "America/Los_Angeles" });

async function openTrains(page: Page) {
  // Just past midnight UTC, still December on the device.
  await page.clock.setFixedTime(new Date("2027-01-01T00:30:00Z"));
  await page.goto("/#v2;t=lyon-fr-q456,paris-fr-q90,lyon-fr-q456");
  await expect(page.locator("#tl .ts")).toHaveCount(3);
  await page.getByRole("button", { name: "Trains", exact: true }).click();
  const dialog = page.locator("dialog.journey");
  await expect(dialog.getByRole("button", { name: "Search trains" })).toBeVisible();
  return dialog;
}

test("quick dates use local days, never submit and respect the previous arrival", async ({ page }) => {
  const dialog = await openTrains(page);
  await page.evaluate(() => {
    class TrainWorker {
      onmessage?: (event: MessageEvent) => void;
      postMessage() {
        const ride = {
          from: ["lyon-fr-q456", "a", "Lyon", "UTC", ""],
          to: ["paris-fr-q90", "b", "Paris", "UTC", ""],
          depart: Date.parse("2026-12-31T22:00Z"), arrive: Date.parse("2027-01-01T09:00Z"),
          id: "n1", train: "Night train", operator: "Rail", url: ""
        };
        const result = { options: [[ride]], covered: true, start: "2026-12-30", end: "2027-01-04" };
        this.onmessage?.(new MessageEvent("message", { data: { result } }));
      }
      terminate() {}
    }
    window.Worker = new Proxy(window.Worker, {
      construct(target, args) {
        if (!String(args[0]).includes("journey.worker")) return Reflect.construct(target, args);
        document.documentElement.dataset.trainSearch = "started";
        return new TrainWorker();
      }
    });
  });
  const date = dialog.getByLabel("Departure date");
  const time = dialog.getByLabel("Depart at or after");
  const today = dialog.getByRole("button", { name: "Today", exact: true });
  const tomorrow = dialog.getByRole("button", { name: "Tomorrow", exact: true });
  await expect(today).toHaveAttribute("aria-pressed", "true");
  await tomorrow.press("Enter");
  await expect(date).toHaveValue("2027-01-01");
  await expect(tomorrow).toHaveAttribute("aria-pressed", "true");
  await date.fill("2027-01-02");
  await expect(tomorrow).toHaveAttribute("aria-pressed", "false");
  await today.click();
  await expect(date).toHaveValue("2026-12-31");
  expect(await page.locator("html").getAttribute("data-train-search")).toBeNull();
  await dialog.getByRole("button", { name: "Search trains" }).click();
  await dialog.getByRole("button", { name: "Choose train" }).click();
  await dialog.locator("nav").getByRole("button", { name: "Trains", exact: true }).click();
  await dialog.getByLabel("Journey leg").selectOption({ index: 1 });
  await expect(today).toBeDisabled();
  await expect(date).toHaveAttribute("min", "2027-01-01");
  await expect(time).toHaveValue("09:15");
  await date.fill("2027-01-02");
  await time.fill("06:30");
  await tomorrow.click();
  await expect(time).toHaveValue("09:15");
  await expect(time).toHaveAttribute("min", "09:15");
  expect(await dialog.locator("section").evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThan(2);
});

test("a blocked search can be retried and an empty timetable offers a next step", async ({ page }) => {
  const dialog = await openTrains(page);
  const errors: Error[] = [];
  page.on("pageerror", error => errors.push(error));
  await page.evaluate(() => {
    let count = 0;
    window.Worker = new Proxy(window.Worker, {
      construct(target, args) {
        if (!String(args[0]).includes("journey.worker")) return Reflect.construct(target, args);
        if (++count === 1) throw new DOMException("Worker disabled", "SecurityError");
        return {
          postMessage(this: { onmessage: (event: MessageEvent) => void }) {
            const result = { options: [], covered: count === 2, start: "2026-12-30", end: "2027-01-04" };
            this.onmessage(new MessageEvent("message", { data: { result } }));
          },
          terminate() {}
        };
      }
    });
  });
  const submit = dialog.getByRole("button", { name: "Search trains" });
  const results = dialog.locator(".jr-results");
  await submit.click();
  await expect(results).toContainText("Search couldn’t start");
  await submit.click();
  await expect(results).toContainText("include one change");
  await dialog.getByRole("button", { name: "Tomorrow" }).click();
  await expect(results).toBeEmpty();
  await submit.click();
  await expect(results).toContainText("Check the operator links in Tickets");
  expect(errors).toEqual([]);
});
