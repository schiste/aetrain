import { rmSync } from "node:fs";
import { resolve } from "node:path";
import { defineConfig, type Plugin } from "vite";

// Local servers bind to uncommon fixed ports so they never collide with other
// apps running on vite's usual 5173/4173 defaults. dev and preview get
// distinct ports so both can run at once without fighting over a socket. The
// e2e preview server is configured separately in playwright.config.ts
// (port 4317) and is intentionally left untouched.
const DEV_PORT = 2403;
const PREVIEW_PORT = 2413;

// Datasets live in public/data/ for dev servers and tests, which makes Vite
// copy them into dist/. A deployable build must not carry any dataset: the
// production data root is R2 (see docs/data-storage.md). Local pipeline output
// (public/data/production) never ships; the small test fixture ships only in
// the hermetic e2e build (`vite build --mode e2e`).
function pruneBundledDatasets(mode: string): Plugin {
  return {
    name: "aetrain:prune-bundled-datasets",
    apply: "build",
    closeBundle() {
      const dist = resolve(import.meta.dirname, "dist/data");
      rmSync(resolve(dist, "production"), { recursive: true, force: true });
      if (mode !== "e2e") {
        rmSync(resolve(dist, "fixture"), { recursive: true, force: true });
      }
    }
  };
}

export default defineConfig(({ mode }) => ({
  plugins: [pruneBundledDatasets(mode)],
  server: {
    port: DEV_PORT
  },
  preview: {
    port: PREVIEW_PORT
  }
}));
