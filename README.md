# Aetrain

> Interactive European rail trip planner — built in the open.

[![License: AGPL v3](https://img.shields.io/badge/License-AGPL_v3-blue.svg)](./LICENSE)
[![Status: prototype](https://img.shields.io/badge/status-early%20prototype-orange.svg)](#project-status)

Plan a multi-stop rail trip on an interactive map. Search for cities, compare connections and explore detours. The planner uses published timetable snapshots. Check travel dates, disruptions and tickets with the operator.

**Coverage varies by route.** The [local Europe preview](docs/europe-preview.md) adds candidate timetables, including Great Britain and Eurostar, to the existing network. Its data is separate from the public release.

## Using the planner

1. Search for a starting city or choose one from the suggestions. Press Enter for an exact match, or use the arrow keys to pick a different city.
2. Open **Plan journey** to explore destinations by travel time. Add a stop to see your route. Use **Insert stop** to change one leg.
3. Choose **Find trains** for a leg. Times use the local clock at each station. In **Tickets**, enter operator quotes to compare the cost of a rail pass.
4. Use **Share link** to send the route. Train choices, ticket quotes and saved sights stay in the current browser. Remove the site's saved data to clear them.

## Project status

Aetrain is an early prototype. Rust powers the data pipeline and routing engine. The web app runs routing in a WebAssembly worker against versioned datasets. Native iOS and Android clients are planned. See [architecture](ARCHITECTURE.md) for the design and [audit ledger](AUDIT_LEDGER.md) for the checks, changes and known limits.

## Quick start

Use Node 22.18+ and the pinned Rust toolchain. From the repository root,
start the planner with the checked-in fixture dataset.

```sh
bash scripts/build-wasm.sh
cd apps/web
npm ci
npm run dev -- --mode e2e
```

Open <http://localhost:2403/>. See the [web guide](apps/web/README.md)
for full dataset setup and checks.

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
