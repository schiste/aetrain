# Data storage: versioned datasets on Cloudflare R2

## Current state

The production runtime dataset is **not** stored in git. The pipeline writes a
versioned, immutable dataset layout; `scripts/publish-dataset.mjs` uploads it to
the public R2 bucket `aetrain-data`; the web app loads it from there.
`apps/web/public/data/production/` is git-ignored local pipeline output only.
A tiny fixture dataset (`apps/web/public/data/fixture/`) is checked in for
tests.

```
<data root>/
  datasets/
    current.json                      mutable pointer, short cache (60 s)
    <dataset_version>/                immutable, cached for a year
      manifest.json                   every artifact: path, bytes, sha256, content type
      meta.json                       dataset metadata (+ boot_artifact_path)
      boot.json                       compact columnar boot payload (cities + edges)
      stations.json, cities.json, edges.json, ...   legacy/lazy artifacts
      edge-geometries.manifest.json   v2: per-tile bbox + LOD table
      edge-geometries/z{z}-x{x}-y{y}.l{lod}.json    spatial tiles, one file per LOD
      ...                             service patterns, places, rail profiles
```

`current.json`:

```json
{ "schema_version": 1, "dataset_version": "20260525-163215.825338",
  "base_path": "datasets/20260525-163215.825338/",
  "manifest_sha256": "..." }
```

Rules:

- A published `<dataset_version>/` directory is never modified. Publishing a
  new dataset adds a new directory and flips `current.json` last, after every
  object was re-downloaded and its size and sha256 checked against
  `manifest.json`.
- Old versions stay in the bucket for rollback (re-point `current.json` with
  `scripts/rollback-dataset.sh`, see [data-refresh.md](./data-refresh.md)).
  Delete old versions with `wrangler r2 object delete` when space matters.
- `rail-extracts/<version>/` in the same bucket is a pipeline input, not part of
  a dataset: the railway tracks that the weekly refresh reads instead of the
  full Geofabrik maps (see [data-refresh.md](./data-refresh.md#map-data)).

## Producing the layout

```sh
# Stage 1 writes the flat debug dataset (as before)
tools/pipeline/run-stage1.sh               # -> apps/web/public/data/production (flat)
# Convert the flat dir to the versioned layout
cargo run -p aetrain-pipeline --release -- layout \
  --input apps/web/public/data/production --dataset-out dist-data
```

`run` / `build` also accept `--dataset-out DIR` to emit the layout directly.
Layout generation is deterministic.

### Geometry tiles and LODs

Edge geometry is split into spatial tiles by a quadtree over edge midpoints
(about 2 MB target per full-detail tile, max depth 12), instead of the old
size-only 20 MB chunks. Each tile exists at 3 levels of detail built with
Douglas-Peucker (tolerance in meters on a local projection):

| LOD | tolerance | used at zoom |
|-----|-----------|--------------|
| 0   | 0 m (full) | >= 9 |
| 1   | 120 m     | 6.5 - 9 |
| 2   | 800 m     | < 6.5 |

Endpoints of every polyline are always kept, so geometry still meets at shared
city nodes. Kept vertices at a larger tolerance are a subset of those at a
smaller one (monotone). `edge-geometries.manifest.json` lists, per tile, a
`bbox` plus one entry per LOD (`file`, `bytes`, `point_count`); this resolves
`docs/bugs/2026-05-edge-geometry-chunk-bboxes.md`. Tiles use a compact
delta-e5 encoding (`provenance` is dropped from web tiles).

### Boot artifact

`boot.json` is a columnar projection of `cities.json` + `edges.json` (parallel
arrays, sparse aliases, edges as index pairs plus minutes). The loader expands
it back to the same `Raw*` records, so the planner and wasm model are
unchanged. `city-rail-profiles.json`, service patterns and places are loaded
lazily and are not on the boot path.

## Publishing

One-time bucket setup (already done for the shared account):

```sh
npx wrangler r2 bucket create aetrain-data
npx wrangler r2 bucket dev-url enable aetrain-data     # public r2.dev URL
npx wrangler r2 bucket cors set aetrain-data --file infra/r2/cors.json
```

Per release:

```sh
node scripts/publish-dataset.mjs --input dist-data --dry-run   # inspect
node scripts/publish-dataset.mjs --input dist-data
```

The script verifies the local layout against `manifest.json`, compresses JSON
with Brotli, uploads each object with
`Cache-Control: public, max-age=31536000, immutable`, the right `Content-Type`
and `Content-Encoding: br` (the edge decompresses for clients that do not send
`Accept-Encoding: br`), uploads `manifest.json` last, then downloads every
object with `Accept-Encoding: identity` and compares size and sha256. Only
then does it write `datasets/current.json` (`max-age=60, must-revalidate`) and
verify that too. It uses the bucket-scoped R2 key from the
environment when set (CI), otherwise your `wrangler login` session. Flags: `--bucket`, `--public-url`, `--concurrency`,
`--resume`, `--no-current`, `--dry-run`. `AETRAIN_DATA_PUBLIC_URL` overrides the
default public URL.

CORS (`infra/r2/cors.json`): GET/HEAD from `https://aetrain.pages.dev`,
`https://*.aetrain.pages.dev` and localhost dev/preview ports; exposes
`Content-Length`, `Content-Encoding`, `ETag`; preflight cached 24 h.

## Web loading

The base URL is `VITE_DATA_BASE_URL` (trailing slash):

| build / mode | value |
|--------------|-------|
| `vite build` (production) | the R2 public URL (`apps/web/.env.production`) |
| `vite` dev, `vite preview`, unit tests | `/data/production/` (`apps/web/.env`) |
| `vite build --mode e2e` (`npm run build:e2e`) | `/data/fixture/` (`apps/web/.env.e2e`) |

The loader fetches `<root>/datasets/current.json`, then resolves everything
under `datasets/<version>/`. If the pointer 404s the root is treated as a
legacy flat dataset directory. The CSP `connect-src` allows `'self'` plus
exactly the R2 origin (`apps/web/public/_headers`, enforced by
`e2e/csp.spec.ts`, which also checks it matches `.env.production`).

To develop without a local production dataset, point dev at R2 (CORS allows
`localhost:2403`):

```sh
VITE_DATA_BASE_URL=https://pub-8807a773ee174142b7b6f969cc5e3581.r2.dev/ npm run dev
```

or generate a local one with the pipeline and `layout`, serving it under
`apps/web/public/data/production/`.

The service worker (`apps/web/public/aetrain-sw.js`, `ae-sw-v2`) keys data
caches by dataset version taken from the URL path: `datasets/<v>/...` is
cache-first (immutable); `datasets/current.json` is network-first with a cache
fallback; the `DATASET_VERSION` staleness message prunes other versions' caches.

Geometry streams after boot: the viewport plus a margin selects tiles, ordered
by distance to the view center, at the LOD for the current zoom. In-flight
fetches are cancelled when a fast pan makes them irrelevant, tiles are kept in
an LRU (cost counted in points: 800k, 300k on low-memory devices), and tiles
under the current trip are always pinned. Evicted edges revert to the
straight-line stub (`isStubGeometry`), which is also the fallback when a tile
fails to load.

## Test fixture

`apps/web/public/data/fixture/` (about 2 MB) is a trimmed slice of production
(large French/Benelux/Alsace/Alps cities, 90 cities / 284 routes, Lyon and
Paris connected) in the same layout, built with `--boot-only` and small tiles so
tile selection is exercised. Regenerate it, only when the format changes, with:

```sh
scripts/build-fixture-dataset.sh [FLAT_DATASET_DIR]
```

## Why not the alternatives

- **Git** (previous approach): every regenerated dataset added ~185 MB of blobs
  to history and made data PRs unreviewable. Existing history is untouched; new
  commits simply stop adding data.
- **Git LFS**: smaller object store but extra tooling, quotas, and no change to
  what the browser downloads.
- **Build-time generation**: needs every upstream source pinned by checksum
  first; build time and failure modes move into the Pages build.

## Known limits / follow-ups

- The `r2.dev` URL is rate-limited and not intended for heavy production
  traffic. Attach a custom domain to the bucket (Cloudflare dashboard or
  `wrangler r2 bucket domain add`) and update `.env.production`, `_headers`
  `connect-src` and `infra/r2/cors.json` together. This needs a domain the
  project owns; none was bought or registered.
- `stations.json` is still loaded at boot (about 0.44 MB gzipped); it could be
  deferred behind the first interaction.
