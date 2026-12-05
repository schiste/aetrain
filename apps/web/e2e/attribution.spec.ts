import { expect, test } from "@playwright/test";

test.describe("data sources and licences dialog", () => {
  test("opens from the credit line, traps focus, closes on Escape and restores focus", async ({ page }) => {
    // 80 sequential Tab presses each round-trip through the page; allow for slow runners.
    test.setTimeout(120_000);
    await page.goto("/");
    await expect(page.locator("#fi-txt")).toContainText(/cities shown/i, { timeout: 30_000 });

    await expect(page.locator(".ae-attr-credit")).toContainText("OpenStreetMap contributors");
    const opener = page.getByRole("button", { name: "Data sources & licences" });
    await opener.focus();
    await page.keyboard.press("Enter");

    const dialog = page.getByRole("dialog", { name: "Data sources & licences" });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("Wikidata");
    await expect(dialog).toContainText("ODbL-1.0");
    await expect(dialog).toContainText("AGPL-3.0");
    await expect(dialog.getByRole("link", { name: "github.com/schiste/aetrain" })).toHaveAttribute(
      "href",
      "https://github.com/schiste/aetrain"
    );

    // Focus stays inside the dialog while tabbing past its last control.
    for (let i = 0; i < 80; i += 1) {
      await page.keyboard.press("Tab");
      const inside = await page.evaluate(() => document.activeElement?.closest("dialog") !== null);
      expect(inside).toBe(true);
    }

    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(opener).toBeFocused();
  });
});
