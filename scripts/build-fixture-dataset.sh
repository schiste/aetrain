#!/usr/bin/env bash
# build-fixture-dataset.sh
# -----------------------------------------------------------------------------
# Regenerate the checked-in e2e/test fixture (apps/web/public/data/fixture)
# from a full flat web-debug dataset: trim a regional slice, then run the
# pipeline layout step so the fixture has exactly the production layout
# (datasets/current.json + datasets/<version>/ with boot.json, geometry tiles
# at several LODs, manifest.json).
#
#   scripts/build-fixture-dataset.sh [FLAT_INPUT_DIR]
#
# FLAT_INPUT_DIR defaults to apps/web/public/data/production when that is a
# flat dataset (local `--sync-web-debug` output). The fixture's own pointer
# lives in apps/web/public/data/fixture/datasets/current.json.
# -----------------------------------------------------------------------------
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

INPUT="${1:-apps/web/public/data/production}"
FIXTURE_ROOT="apps/web/public/data/fixture"
WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT

if [[ ! -f "${INPUT}/cities.json" ]]; then
  echo "error: ${INPUT} is not a flat web-debug dataset (no cities.json)." >&2
  echo "Generate one with tools/pipeline/run-stage1.sh, or pass the directory explicitly." >&2
  exit 1
fi

node scripts/trim-dataset-slice.mjs --input "${INPUT}" --output "${WORK}/flat"
rm -rf "${FIXTURE_ROOT}/datasets"
cargo run --quiet -p aetrain-pipeline -- layout \
  --input "${WORK}/flat" --dataset-out "${FIXTURE_ROOT}" \
  --tile-target-bytes 120000 --boot-only >/dev/null

# The slice drops service patterns, so when the input had no real edge-details
# the itinerary layer is synthesized (deterministic, test-only values) so e2e
# can exercise leg cards. See scripts/extend-fixture-itinerary.mjs.
FIXTURE_DIR="$(node -e 'const p=require("./'"${FIXTURE_ROOT}"'/datasets/current.json");console.log(p.base_path)')"
if [[ ! -f "${FIXTURE_ROOT}/${FIXTURE_DIR}edge-details.json" ]]; then
  mkdir -p "${WORK}/booking"
  echo '[]' > "${WORK}/booking/edges.json"
  echo '{"chunks":[]}' > "${WORK}/booking/services.manifest.json"
  cargo run --quiet -p aetrain-pipeline -- enrich-edges \
    --data-dir "${WORK}/booking" --manifest data/manifests/sources.toml >/dev/null
  node scripts/extend-fixture-itinerary.mjs --booking "${WORK}/booking/booking-providers.json" --root "${FIXTURE_ROOT}"
fi
du -sh "${FIXTURE_ROOT}"
