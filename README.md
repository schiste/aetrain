# Aetrain

> Interactive European rail trip planner — built in the open.

[![License: AGPL v3](https://img.shields.io/badge/License-AGPL_v3-blue.svg)](./LICENSE)
[![Status: prototype](https://img.shields.io/badge/status-early%20prototype-orange.svg)](#project-status)

<!--
TODO(you): write the project pitch here. 3-5 sentences, no more.

This block is the most important text in the repo: it's what someone sees in
the first 10 seconds on GitHub, in social previews, and in search results.
The decision is yours, not the converter's, because positioning is a
product/voice call:

  - Who is this *for*? (Trip planners? OSS rail-data folks? Curious devs?)
  - What does it *do* in one sentence a non-technical reader can grasp?
  - What makes it *different* from existing tools (interrail.eu, Rome2Rio,
    Google Maps)?

Suggested shape (5-10 lines):

  Aetrain helps you plan multi-stop European rail trips visually. Pick cities
  on an interactive map; Aetrain calculates routes, suggests interesting
  detours along the way, and filters destinations by travel time, popularity,
  or population. Built on a curated dataset of 369 cities and 748 connections
  derived from public GTFS feeds, it runs as a single static page with no
  external services or tracking.

Replace the placeholder paragraph below with your version.
-->

**Aetrain is an early-stage build.** _A clear pitch goes here — see the comment above._

## Project status

Early Stage 1 build-out, in public. `apps/web/` is the modularized web app
(the earlier single-file prototype has been removed), while shared Rust crates
and generated static datasets take shape underneath it. Expect breaking
changes; APIs, data contracts, and repo structure are intentionally still
moving.

The architectural direction is now explicit:

- `Rust` is the shared performance-critical core
- `apps/web` is a thin browser surface around generated datasets and the core
- future `apps/ios` and `apps/android` are intended to be native clients, not
  web wrappers

The staged technical decisions are documented in
[ARCHITECTURE.md](./ARCHITECTURE.md). Expect that document to evolve as the
web renderer, worker boundary, and runtime dataset contracts harden.

## Quick start

```sh
# Run the shared Rust workspace checks
cargo test

# Fetch or refresh the Stage 1 sources, build the selected target, and sync
# the runtime debug projection into the web app
tools/pipeline/run-stage1.sh

# Run the web app locally (Vite dev server)
cd apps/web && npm install && npm run dev

# Web checks: type-check, unit tests, and ESLint
cd apps/web && npm run typecheck && npm test && npm run lint
```

The web app is split into modules (`apps/web/src/`), with the routing engine
running as WebAssembly in a worker. The Stage 1 pipeline manages:

- raw source cache state under `data/cache/`
- target-scoped canonical artifacts under `data/build/stage1/<target>/canonical/`
- a compact runtime projection under `data/build/stage1/<target>/runtime/web/`
- a runtime `web-debug` projection under `data/build/stage1/<target>/runtime/web-debug/`
- optional sync into `apps/web/public/data/production/`

## Repository layout

```
aetrain/
├── apps/
│   ├── web/              # current web surface, future high-performance browser app
│   ├── ios/              # future native iOS client
│   ├── android/          # future native Android client
│   └── chatgpt/          # secondary assistant surface, never product truth
├── ARCHITECTURE.md       # public architecture and staged technical decisions
├── data/                 # source manifests, overrides, cache, build artifacts
├── packages/
│   ├── rust/             # shared engine: domain, routing, parsing, normalization
│   └── ts/               # thin browser-only glue around the Rust core
├── tools/                # operator-facing utilities and orchestration
├── docs/                 # architecture notes and long-form repo documentation
├── scripts/              # compatibility shims for relocated tools
├── LICENSE               # AGPL-3.0
├── CONTRIBUTING.md
├── CODE_OF_CONDUCT.md
└── SECURITY.md
```

The detailed folder intent is documented in the per-directory `README.md`
files throughout the repo.

## Data refresh

A scheduled GitHub Actions workflow rebuilds the Europe dataset weekly, checks
quality gates, and publishes it to R2; see [docs/data-refresh.md](./docs/data-refresh.md)
for secrets, runner requirements, dry runs and rollback.

## Data sources and licences

The dataset is built from public sources (GTFS feeds, registry and Wikidata
data, and supplementary sources). Each source is declared in
`data/manifests/*.toml` with its licence. The web app's attribution dialog is
generated from those manifests (`npm run gen:attribution` in `apps/web`). Check
the dialog or the manifests before reusing the data, since licence terms differ
by source.

## Contributing

We welcome contributions of all sizes. Please read [CONTRIBUTING.md](./CONTRIBUTING.md)
before opening a pull request, and abide by our [Code of Conduct](./CODE_OF_CONDUCT.md).

To report a security issue privately, see [SECURITY.md](./SECURITY.md).

## License

Aetrain is licensed under the [GNU Affero General Public License v3.0](./LICENSE).

The AGPL's network-use clause means: if you run a modified version of Aetrain
as a network service, you must offer the source of your modifications to its
users. We chose AGPL deliberately — see CONTRIBUTING.md for context.
