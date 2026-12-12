import { defineConfig, devices } from "@playwright/test";

const PREVIEW_PORT = Number(process.env.E2E_PREVIEW_PORT ?? 4317);

export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  expect: {
    timeout: 5_000,
    toHaveScreenshot: { animations: "disabled", caret: "hide", scale: "css", maxDiffPixels: 200 }
  },
  fullyParallel: true,
  // Avoid starting a browser per CPU pair alongside local feed builds.
  workers: process.env.CI ? undefined : 2,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  // Baselines are per platform ({name}-{project}-{platform}.png). On CI a
  // missing baseline must fail loudly rather than silently self-writing;
  // the visual-regression workflow's dispatch mode sets
  // UPDATE_VISUAL_BASELINES=1 to generate them. Locally, missing baselines are
  // written on first run.
  updateSnapshots: process.env.CI && !process.env.UPDATE_VISUAL_BASELINES ? "none" : "missing",
  reporter: process.env.CI ? [["github"], ["list"]] : "list",
  use: {
    baseURL: `http://127.0.0.1:${PREVIEW_PORT}`,
    trace: "on-first-retry",
    screenshot: "only-on-failure"
  },
  projects: [
    {
      name: "desktop-chromium",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1366, height: 800 } }
    },
    {
      name: "mobile-chromium",
      use: { ...devices["Pixel 7"] }
    }
  ],
  webServer: {
    command: `npm run ${process.env.E2E_EUROPE === "1" ? "dev:europe" : "preview"} -- --port ${PREVIEW_PORT} --strictPort --host 127.0.0.1`,
    url: `http://127.0.0.1:${PREVIEW_PORT}`,
    reuseExistingServer: !process.env.CI,
    timeout: 60_000,
    stdout: "ignore",
    stderr: "pipe"
  }
});
