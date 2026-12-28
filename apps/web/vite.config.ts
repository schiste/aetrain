import { cpSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { defineConfig, type Plugin } from "vite";
import { packBorders } from "./src/data/border-codec.ts";
import { validatePublicEnv } from "./src/config/public-env.ts";

// Local servers bind to uncommon fixed ports so they never collide with other
// apps running on vite's usual 5173/4173 defaults. dev and preview get
// distinct ports so both can run at once without fighting over a socket. The
// e2e preview server is configured separately in playwright.config.ts
// (port 4317) and is intentionally left untouched.
const DEV_PORT = 2403;
const PREVIEW_PORT = 2413;

// Only pack the app's private map chunk. Keep the shared GeoJSON file intact.
const packedBorders: Plugin = {
  name: "aetrain:packed-borders",
  enforce: "pre",
  load(id) {
    if (!id.endsWith(".geojson?packed")) return;
    const file = id.slice(0, -"?packed".length);
    this.addWatchFile(file);
    const packed = packBorders(JSON.parse(readFileSync(file, "utf8")));
    // Keep a single JSON literal so the browser need not compile 84k numbers.
    return `export default JSON.parse(${JSON.stringify(JSON.stringify(packed))})`;
  }
};

// Avoid copying the entire local production dataset only to delete it
// after every build. The fixture belongs only in hermetic browser tests.
function copyWebAssets(mode: string): Plugin {
  return {
    name: "aetrain:copy-web-assets",
    apply: "build",
    transformIndexHtml(html) {
      return mode === "production" ? html.replace("</head>",
        '<link rel="preload" href="/planner-snapshot.json" as="fetch" crossorigin="anonymous" fetchpriority="high" /></head>') : html;
    },
    writeBundle({ dir }) {
      if (!dir) return;
      const root = resolve(import.meta.dirname, "public");
      const data = resolve(root, "data");
      cpSync(root, dir, {
        recursive: true,
        filter: file => file !== data && (mode !== "e2e" || !["rail-atlas", "regional", "rail-overview.json", "planner-snapshot.json", "planner-stations.json"].some(name => file === resolve(root, name)))
      });
      if (mode === "e2e") {
        cpSync(resolve(data, "fixture"), resolve(dir, "data/fixture"), { recursive: true });
      }
    }
  };
}

export default defineConfig(({ mode, command }) => ({
  // Only serve the exported preview. The neighbouring raw feed cache and
  // source state must never enter a browser build.
  ...(command === "serve" && mode === "europe" ? {
    publicDir: resolve(import.meta.dirname, "../../data/build/europe-preview/public")
  } : {}),
  build: { copyPublicDir: false },
  plugins: [
    { name: "aetrain:public-env", configResolved: config => validatePublicEnv(config.env) },
    packedBorders,
    copyWebAssets(mode)
  ],
  server: {
    port: DEV_PORT
  },
  preview: {
    port: PREVIEW_PORT
  }
}));
