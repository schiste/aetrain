// Run against a production preview with access to the release artifacts.
// Headless rAF cadence measures browser scheduling, not panel presentation.
import { chromium } from "@playwright/test";
import { strict as assert } from "node:assert";

const headed = process.env.HEADED?.trim().toLowerCase() || "false";
if (!["0", "1", "true", "false"].includes(headed)) throw new Error("HEADED must be 0, 1, true or false");
const browser = await chromium.launch({
  headless: headed === "0" || headed === "false",
  channel: process.env.BROWSER_CHANNEL
});
try {
  const page = await browser.newPage({ viewport: { width: 1366, height: 800 }, serviceWorkers: "block" });
  const assets = new Set(["/planner-snapshot.json", "/rail-overview.json"]);
  page.on("response", response => {
    if (response.ok()) assets.delete(new URL(response.url()).pathname);
  });
  page.on("pageerror", error => console.error(error));
  await page.addInitScript(() => {
    let entered = false;
    const observer = new MutationObserver(() => {
      const input = document.querySelector("#sinput");
      if (input && !entered) {
        entered = true;
        input.focus();
        input.value = "Paris";
        input.dispatchEvent(new Event("input", { bubbles: true }));
      }
      if (document.querySelector(".starter") && !performance.getEntriesByName("starter").length) {
        performance.mark("starter");
      }
      if (!document.querySelector('#sr [data-city="Paris"]')) return;
      observer.disconnect();
      requestAnimationFrame(() => performance.mark("result-frame"));
    });
    observer.observe(document, { childList: true, subtree: true });
  });
  await page.goto(process.argv[2] ?? "http://127.0.0.1:2413", { waitUntil: "domcontentloaded" });
  await page.waitForSelector('#sr [data-city="Paris"]', { timeout: 30000 });
  await page.waitForFunction(() => performance.getEntriesByName("result-frame").length);
  await page.keyboard.press("Escape");
  await page.waitForTimeout(2000);
  const model = await page.evaluate(() => globalThis.__AETRAIN_DIAGNOSTICS__?.dump()
    .find(event => event.message === "wasm planner model constructed")?.data);
  console.log("Active routing model", model);
  assert(model?.indexed_routes, "Expected indexed WebAssembly routing");
  const stats = await page.evaluate(async () => {
    const surface = document.querySelector(".aetrain-map-surface");
    const layer = document.querySelector(".rail-scene");
    const rect = surface.getBoundingClientRect();
    const cx = rect.x + rect.width / 2, cy = rect.y + rect.height / 2;
    const frame = () => new Promise(requestAnimationFrame);
    const results = [];
    // Synthetic events do not acquire a native pointer.
    surface.setPointerCapture = () => {};
    const pointer = (type, x, id = 1) => surface.dispatchEvent(new PointerEvent(type, {
      bubbles: true, pointerId: id, pointerType: "touch", clientX: cx+x, clientY: cy
    }));
    for (const gesture of ["idle", "pan", "pinch", "wheel"]) {
      const times = [], transforms = new Set();
      if (gesture === "pan") pointer("pointerdown", 0);
      if (gesture === "pinch") {
        pointer("pointerdown", -100);
        pointer("pointerdown", 100, 2);
      }
      let last = await frame();
      for (let i=1; i<=120; i++) {
        const offset = Math.sin(i*Math.PI/120);
        if (gesture === "pan") pointer("pointermove", 180*offset);
        if (gesture === "pinch") pointer("pointermove", 100+180*offset, 2);
        if (gesture === "wheel") surface.dispatchEvent(new WheelEvent("wheel", {
          clientX: cx, clientY: cy, deltaY: i<=60 ? -3 : 3, cancelable: true
        }));
        const t = await frame();
        times.push(t-last);
        transforms.add(layer.style.transform);
        last = t;
      }
      if (gesture === "pinch") pointer("pointerup", 100, 2);
      if (gesture === "pinch" || gesture === "pan") pointer("pointerup", 0);
      times.sort((a,b) => a-b);
      results.push({ gesture, p50: +times[59].toFixed(2), p95: +times[113].toFixed(2),
        max: +times.at(-1).toFixed(2), above12_5ms: times.filter(t => t>12.5).length,
        transforms: transforms.size });
      await new Promise(resolve => setTimeout(resolve, 600));
      if (layer.style.transform) throw Error("Map did not settle");
    }
    return results;
  });
  console.table(await page.evaluate(() => performance.getEntriesByType("mark")
    .filter(m => ["starter", "aetrain-snapshot", "result-frame", "aetrain-routing-ready"].includes(m.name))
    .map(m => ({ name: m.name, ms: Math.round(m.startTime) }))));
  console.table(await page.evaluate(() => performance.getEntriesByType("resource")
    .filter(r => /planner-snapshot|current.json|index-.*js|borders-.*js|rail-overview/.test(r.name))
    .map(r => ({ path: new URL(r.name).pathname, start: Math.round(r.startTime),
      end: Math.round(r.responseEnd), bytes: r.transferSize }))));
  console.table(stats);
  assert(!assets.size, "Missing production assets " + [...assets].join(", "));
  assert(await page.evaluate(() => performance.getEntriesByName("aetrain-routing-ready").length),
    "Routing did not initialize");
  for (const s of stats.slice(1)) assert(s.transforms > 20, s.gesture + " did not move the camera");
} finally {
  await browser.close();
}
