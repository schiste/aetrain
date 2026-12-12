import { expect, test } from "@playwright/test";

// Run against the local, full-size preview with npm run e2e:europe.
test.skip(process.env.E2E_EUROPE !== "1", "Requires the local timetable preview");

test("London connects to Scotland and continental Europe over shaped tracks", async ({ page }) => {
  test.setTimeout(240_000);
  await page.addInitScript(() => {
    // Capture the route stroke, excluding the filled badge and background.
    const proto = CanvasRenderingContext2D.prototype;
    const move = proto.moveTo, line = proto.lineTo, stroke = proto.stroke;
    const counts = new WeakMap<CanvasRenderingContext2D, number[]>();
    proto.moveTo = function (x, y) {
      counts.get(this)?.push(1);
      return move.call(this, x, y);
    };
    proto.lineTo = function (x, y) {
      const current = counts.get(this);
      if (current?.length) current[current.length - 1]!++;
      return line.call(this, x, y);
    };
    const begin = proto.beginPath;
    proto.beginPath = function () {
      if (this.canvas.classList.contains("routes")) counts.set(this, []);
      return begin.call(this);
    };
    proto.stroke = function (path?: Path2D) {
      const paths = counts.get(this);
      if (paths && this.lineWidth === 3 && this.getLineDash().length > 0) {
        this.canvas.dataset.trackVertices = JSON.stringify(paths);
        if (paths.some(n => n < 3)) this.canvas.dataset.chord = "true";
      }
      return Reflect.apply(stroke, this, path ? [path] : []);
    };
  });
  await page.goto("/");
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 90_000 });
  for (const city of ["Edinburgh", "London", "Paris"]) {
    await page.locator("#sinput").fill(city);
    const option = page.locator(`#sr .sri[data-city="${city}"]`).first();
    await option.click({ timeout: 45_000 });
    await expect(page.locator("#tl .ts .cn").last()).toContainText(city, { timeout: 15_000 });
  }
  await expect(page.locator("#tl .tt.pending")).toHaveCount(0, { timeout: 45_000 });
  await expect(page.locator("#tl .tt.err")).toHaveCount(0);
  await expect(page.locator("#tl .tt")).toHaveCount(2);
  const routes = page.locator("canvas.routes");
  await expect(routes).toHaveAttribute("data-track-vertices", /[1-9]/, { timeout: 90_000 });
  await expect(routes).not.toHaveAttribute("data-chord", "true");
});

test("infrastructure-only countries draw tracks without adding a journey", async ({ page }) => {
  test.setTimeout(240_000);
  await page.goto("/");
  await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 90_000 });
  for (const [query, country] of [["Tirana", "Albania"], ["Minsk", "Belarus"], ["Moscow", "Russia"]] as const) {
    await page.locator("#sinput").fill(query);
    await page.getByRole("button", { name: "View railway tracks only" }).click({ timeout: 15_000 });
    const close = page.locator(".track-map-close");
    await expect(close).toContainText(country + " · tracks only", { timeout: 45_000 });
    await expect.poll(() => page.locator("canvas.network").evaluate((node) => {
      const canvas = node as HTMLCanvasElement;
      const pixels = canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height).data;
      for (let i = 0; i < pixels.length; i += 4) {
        if (pixels[i] === 86 && pixels[i + 1] === 191 && pixels[i + 2] === 200) return true;
      }
      return false;
    }), { timeout: 15_000 }).toBe(true);
    await close.click();
    await expect(close).toBeHidden();
    await expect(page.locator("#sv-s")).toHaveText("0");
  }
});
