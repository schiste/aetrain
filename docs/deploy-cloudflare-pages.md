# Cloudflare Pages deployment

The Aetrain web app deploys to Cloudflare Pages at
`aetrain.pages.dev`. The deploy is git-integrated — every push to
`main` triggers a build. Cloudflare Pages is the only deploy target: no
GitHub Pages workflow exists in `.github/workflows/`, and GitHub Pages should
stay disabled for the repository (that setting is not visible from the repo).

## Build configuration

CF Pages reads the build config in this order:

1. `wrangler.toml` at the repo root (committed) declares
   `pages_build_output_dir = "apps/web/dist"`. This tells CF Pages
   where to find the production artifact.
2. The project `package.json` at repo root (committed) exposes
   `npm run build`, which delegates to
   `scripts/build-for-pages.sh`, which calls `scripts/build-wasm.sh`.
   That script owns the wasm toolchain: it ensures the
   `wasm32-unknown-unknown` rustup target is present, installs
   `wasm-pack` if it's missing, and rebuilds
   `packages/rust/aetrain-routing-wasm` in release mode. The
   `wasm-pack` version is pinned by `WASM_PACK_VERSION` in
   `scripts/build-wasm.sh` (currently `0.15.0`), installed with
   `cargo install --locked`. Override the variable only when upgrading.
   Then the script runs `npm ci && npm run build` inside `apps/web`.
   CF Pages re-runs the full pipeline on every deploy, so the wasm
   artifact is always in sync with the routing crate. The `pkg/`
   output is gitignored, so there is no committed copy to drift.
3. `apps/web/public/_headers` (committed) ships into `dist/` via
   Vite's static-asset pipeline. It sets:
   - Security headers on every response: a Content-Security-Policy
     (`script-src 'self' 'wasm-unsafe-eval'`, `worker-src 'self'`,
     `connect-src 'self' https://<bucket>.r2.dev`, `frame-ancestors 'none'`),
     `Strict-Transport-Security`, `X-Content-Type-Options`,
     `Referrer-Policy`, and a `Permissions-Policy` that disables unused
     browser features. Fonts are self-hosted. The only third-party origin
     is the public R2 bucket that serves the dataset (it must match
     `VITE_DATA_BASE_URL` in `apps/web/.env.production`; `e2e/csp.spec.ts`
     enforces this). Any change to scripts, styles, or fonts must keep the
     CSP valid.
   - `Content-Type: text/javascript` for any `.ts` URL that ever
     leaks into the deploy (defensive against the original symptom).
   - Long cache for `/assets/*` (vite-fingerprinted).
   - Short cache + SWR for same-origin `/data/*` (local pipeline output and
     the e2e fixture). Production data is not served from Pages: it comes from
     R2 with its own headers (immutable versioned artifacts, 60 s pointer).
   - Never-cache for the HTML shell.

## Dataset hosting (R2)

The Pages deploy no longer carries any dataset. `npm run build` bakes
`VITE_DATA_BASE_URL` (from `apps/web/.env.production`) into the bundle, and the
app fetches `datasets/current.json` and the immutable `datasets/<version>/`
artifacts from the public R2 bucket `aetrain-data`. A data release is therefore
independent of a code deploy: publish with `scripts/publish-dataset.mjs`
(see `docs/data-storage.md`), and clients pick up the new version on their next
`current.json` revalidation (at most about a minute, then the service worker
swaps versions). Publishing needs wrangler authenticated to the Cloudflare
account (`npx wrangler login`); the Pages build itself needs no Cloudflare
credentials for data. Switching the data origin (for example to a custom
domain) means changing `.env.production`, the `_headers` `connect-src`, and
`infra/r2/cors.json` together.

Data releases are normally produced by the weekly `data-refresh` workflow
(quality-gated, publishes on schedule); its secrets, dry runs and the rollback
procedure (`scripts/rollback-dataset.sh`) are in
[data-refresh.md](./data-refresh.md).

To build against the checked-in test fixture instead (what CI e2e does), run
`npm run build:e2e` in `apps/web`.

## Dashboard settings (one-time)

If a fresh Pages project doesn't pick up the `wrangler.toml`
automatically (it usually does, but the UI can lag), set these
manually in the dashboard:

- **Production branch**: `main`
- **Build command**: `npm run build`
- **Build output directory**: `apps/web/dist`
- **Root directory**: leave blank (`/`)
- **Environment variables**:
  - `RUST_VERSION` = `1.92.0` — must match the `channel` in
    `rust-toolchain.toml`. CF Pages uses this to provision rustup
    + the matching toolchain in the build image; without it the
    build script can't add the `wasm32-unknown-unknown` target.
  - `NODE_VERSION` — optional; pin if you want to lock the
    Node version the Pages image uses for `npm ci`.

## Why this matters

The first symptom of a misconfigured deploy is the browser console
showing:

```
TypeError: 'video/mp2t' is not a valid JavaScript MIME type.
The resource …/datasets/current.json was preloaded …
  but not used within a few seconds…
```

Both come from the same root cause: CF Pages is serving the
*source* `apps/web/index.html` instead of the built one. Source
`index.html` references `/src/main.ts` directly; CF serves `.ts`
as MPEG-2 Transport Stream MIME (`video/mp2t`); the browser
refuses to import it as an ESM module; bootstrap fails; the
worker never spawns; the preloaded JSON never gets consumed; ergo
the preload warnings.

If you see those symptoms, check the deploy log for evidence that
`npm run build` ran and emitted `apps/web/dist/`. If it didn't,
the dashboard build command is wrong.
