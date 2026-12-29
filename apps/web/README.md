# Aetrain web app

## Running locally

From the repository root, use Node 22.18+ and run the following commands.
The first build installs the Rust/WASM tools if needed and generates the
bindings for both TypeScript and Vite. Allow a few minutes on a cold cache.

```sh
bash scripts/build-wasm.sh
cd apps/web
npm ci
npm run dev -- --mode e2e
```

Open <http://localhost:2403/>. This mode uses the small checked-in dataset in
`public/data/fixture/`. For a full local dataset, run
`tools/pipeline/run-stage1.sh` from the repository root and use `npm run dev`
from this directory. The default development mode reads `public/data/production/`.

## Checks

From `apps/web` after setup, run the source checks and test suite.

```sh
npm run check:dead
npm run check:assets
node scripts/check-env.mjs
node scripts/check-types.mjs
node scripts/check-architecture.mjs
npm run check:layers
npm run check:clones
npm run lint
npm run typecheck
npm test
```

Check the output after **each** build. The fixture build replaces the production files in `dist/`.

```sh
npm run build
npm run check:size
node scripts/check-payloads.mjs
node scripts/check-env.mjs --dist
npm run build:e2e
npm run check:size
node scripts/check-payloads.mjs
node scripts/check-env.mjs --dist
npx playwright install chromium
npm run e2e -- --update-snapshots=none
```

The browser suite uses Chromium desktop and phone profiles. Visual baselines are platform-specific. Release schedules and the [Europe preview](../../docs/europe-preview.md) need additional local data. The [audit ledger](../../AUDIT_LEDGER.md) records the source checks, budgets and test scope.

## Where to start

- `index.html` loads `src/main.ts`. The app shell registers the service worker and mounts the UI.
- `src/ui/` contains the shell, custom elements and reactive runtime.
- `src/journey/` contains the journey editor, place guide and itinerary tools.
- `src/map/` draws and handles interactions on the canvas map.
- `src/data/` loads, checks and adapts versioned static datasets.
- `src/engine/` and `src/workers/` connect routing, WASM and background loading.
- `src/state/` coordinates trip state, filters and shareable URLs.

For browser diagnostics, inspect `window.__AETRAIN_DIAGNOSTICS__` in the
console or append `?debug=1` before the URL fragment to show developer controls.
