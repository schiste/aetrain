# Data storage: production JSON in git

## Current state

The production runtime dataset lives in `apps/web/public/data/production/`
(about 185 MB across 26 files, including `cities.json`, `edges.json`, and the
`*.manifest.json` files). It is tracked in git on purpose for now. The web app
fetches it from the same origin (`/data/production/`, see
`apps/web/src/data/runtime-data.ts`), and Cloudflare Pages serves it as static
files. The Stage 1 pipeline writes it with `--sync-web-debug`
(`tools/pipeline/run-stage1.sh`).

Keeping it in git has these effects:

- A clone or Pages build gets a working app with no extra fetch or credentials.
- Every regenerated dataset adds a new set of blobs to history. The `.git`
  directory is about 120 MB today, so this is manageable but will grow.
- Pull requests that change data show large diffs and are hard to review.

This is an accepted trade-off while the dataset format is still changing. The
options below are recorded so the choice can be revisited.

## Options considered

### 1. Keep in git (current)

- Pros: simplest. Reproducible from the commit alone. No new service or
  toolchain.
- Cons: repository growth on each regeneration. Large data diffs.
- When to revisit: when history growth slows clones or CI noticeably, or when
  data changes become frequent.

### 2. Git LFS

- Pros: keeps the Git object store small. Data files stay at the same paths,
  so the loader does not change.
- Cons: contributors need `git-lfs` installed. Hosting has storage and
  bandwidth quotas. Pages builds and any CI jobs must fetch LFS objects
  explicitly, which has to be verified for Cloudflare Pages before adopting
  it. LFS does not reduce the size of the files the browser downloads.

### 3. Cloudflare R2 with a loader change

- Pros: the data lives outside git and is served from object storage with its
  own cache and versioning. Deploys no longer carry 185 MB.
- Cons: the loader must fetch from a configurable base URL instead of
  `/data/production/`. The CSP currently allows only `connect-src 'self'`
  (`apps/web/public/_headers`), so the R2 origin must be added. Cross-origin
  fetches also need CORS on the bucket. The service worker
  (`apps/web/public/aetrain-sw.js`) and the cache rules in `_headers` must be
  updated. Uploads become a separate, credentialed deploy step.

### 4. Build-time generation

- Pros: nothing large is stored at all. The dataset is regenerated from
  pinned source inputs in CI or at deploy time. Upstream pinning already exists
  in part: manifests accept an optional `sha256`, and `aetrain-pipeline --locked`
  is available.
- Cons: the build depends on upstream sources being reachable and on the
  pipeline's run time. Full reproducibility needs every source pinned with a
  checksum. Build times and CI cost grow. Failures move from "data commit" to
  "pipeline run".

## Recommendation

Keep the files in git for Stage 1. Revisit when either the repository size or
the data change rate becomes a problem. If that happens, R2 with a loader change
(option 3) is the most likely next step. Build-time generation (option 4) needs
every source pinned first.
