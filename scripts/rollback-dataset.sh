#!/usr/bin/env bash
# rollback-dataset.sh
# -----------------------------------------------------------------------------
# Re-point datasets/current.json in the R2 bucket at an already-published
# dataset version (see docs/data-refresh.md, docs/data-storage.md). Published
# versions are immutable, so a rollback only rewrites the tiny pointer.
#
#   scripts/rollback-dataset.sh --version <dataset_version> [options]
#   scripts/rollback-dataset.sh --show          # print what current.json says now
#
# Safety order:
#   1. fetch datasets/<version>/manifest.json from the PUBLIC URL
#   2. re-download every artifact it lists (Accept-Encoding: identity) and
#      verify size + sha256; abort without touching current.json on any mismatch
#   3. build the new current.json (same shape the pipeline's layout writes)
#   4. upload it with Cache-Control: public, max-age=60, must-revalidate
#   5. re-fetch the public current.json and verify it equals what was uploaded
# The previous current.json is printed and saved to --backup-file so the
# rollback itself can be undone with --version <previous>.
#
# Options:
#   --version V        dataset_version to roll back to (directory name under datasets/)
#   --bucket NAME      R2 bucket (default aetrain-data)
#   --public-url URL   public base URL (default $AETRAIN_DATA_PUBLIC_URL, else the
#                      r2.dev URL baked into scripts/publish-dataset.mjs)
#   --concurrency N    parallel artifact checks (default 8)
#   --backup-file F    where to save the previous current.json
#                      (default ./current.json.before-rollback)
#   --skip-artifacts   only verify manifest.json (NOT recommended; use when the
#                      version is known-good and the network is slow)
#   --dry-run          verify everything, print the new current.json, upload nothing
#   --show             print the live current.json and exit
#
# Auth: `npx wrangler` uses CLOUDFLARE_API_TOKEN + CLOUDFLARE_ACCOUNT_ID when set
# (R2 object write scope is enough), otherwise your `wrangler login` session.
# Requires: bash, curl, jq, shasum or sha256sum, npx (not needed for --dry-run/--show).
# -----------------------------------------------------------------------------
set -euo pipefail

BUCKET="aetrain-data"
PUBLIC_URL="${AETRAIN_DATA_PUBLIC_URL:-}"
CONCURRENCY=8
VERSION=""
BACKUP_FILE="./current.json.before-rollback"
SKIP_ARTIFACTS=0
DRY_RUN=0
SHOW=0

usage() { sed -n '2,40p' "$0" | sed 's/^# \{0,1\}//'; }
die() { echo "error: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:?missing value for --version}"; shift 2 ;;
    --bucket) BUCKET="${2:?missing value for --bucket}"; shift 2 ;;
    --public-url) PUBLIC_URL="${2:?missing value for --public-url}"; shift 2 ;;
    --concurrency) CONCURRENCY="${2:?missing value for --concurrency}"; shift 2 ;;
    --backup-file) BACKUP_FILE="${2:?missing value for --backup-file}"; shift 2 ;;
    --skip-artifacts) SKIP_ARTIFACTS=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    --show) SHOW=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

if [ -z "$PUBLIC_URL" ]; then
  # Single source of truth for the default: the publish script.
  script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  PUBLIC_URL="$(sed -n 's/^const DEFAULT_PUBLIC_URL = "\(.*\)";$/\1/p' "$script_dir/publish-dataset.mjs")"
  [ -n "$PUBLIC_URL" ] || die "no public URL: pass --public-url or set AETRAIN_DATA_PUBLIC_URL"
fi
PUBLIC_URL="${PUBLIC_URL%/}"

for tool in curl jq; do command -v "$tool" >/dev/null 2>&1 || die "$tool is required"; done
if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d' ' -f1; }
else
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/aetrain-rollback.XXXXXX")"
trap 'rm -rf "$work"' EXIT

fetch() { # url dest -> http status on stdout; retries transient failures
  curl --silent --show-error --location --retry 4 --retry-delay 2 --retry-all-errors \
    --header 'Accept-Encoding: identity' --header 'Cache-Control: no-cache' \
    --write-out '%{http_code}' --output "$2" "$1" || echo 000
}

# --- current pointer ---------------------------------------------------------
live="$work/current.live.json"
status="$(fetch "$PUBLIC_URL/datasets/current.json" "$live")"
if [ "$status" = "200" ] && jq -e . "$live" >/dev/null 2>&1; then
  echo "live current.json:"
  jq -c . "$live"
else
  echo "warning: could not read live current.json (HTTP $status)" >&2
  rm -f "$live"
fi
[ "$SHOW" -eq 1 ] && exit 0
[ -n "$VERSION" ] || die "--version is required (see --help)"
case "$VERSION" in
  */*|*..*|"") die "invalid version: $VERSION" ;;
esac

if [ -f "$live" ] && [ "$(jq -r .dataset_version "$live")" = "$VERSION" ]; then
  echo "current.json already points at $VERSION; nothing to do"
  exit 0
fi

# --- verify target version ---------------------------------------------------
base="datasets/$VERSION/"
manifest="$work/manifest.json"
status="$(fetch "$PUBLIC_URL/${base}manifest.json" "$manifest")"
[ "$status" = "200" ] || die "$PUBLIC_URL/${base}manifest.json returned HTTP $status (version not published?)"
jq -e --arg v "$VERSION" '.dataset_version == $v and (.artifacts | type == "array")' "$manifest" >/dev/null \
  || die "manifest.json is malformed or names a different dataset_version"
count="$(jq '.artifacts | length' "$manifest")"
echo "target $VERSION: $count artifacts, generated $(jq -r .generated_at "$manifest")"

if [ "$SKIP_ARTIFACTS" -eq 0 ]; then
  echo "verifying every artifact from the public URL (size + sha256, concurrency $CONCURRENCY) ..."
  # Artifact paths are generated (no whitespace); refuse anything else so the
  # whitespace-split xargs input below stays unambiguous.
  if jq -e '[.artifacts[].path | test("\\s")] | any' "$manifest" >/dev/null; then
    die "manifest contains artifact paths with whitespace"
  fi
  export PUBLIC_URL base work
  export -f sha256
  verify_one() {
    local path="$1" size="$2" sum="$3" out code reason=""
    out="$(mktemp "$work/artifact.XXXXXX")"
    code="$(curl --silent --show-error --location --retry 4 --retry-delay 2 --retry-all-errors \
      --header 'Accept-Encoding: identity' --write-out '%{http_code}' --output "$out" \
      "$PUBLIC_URL/${base}${path}" 2>/dev/null || echo 000)"
    if [ "$code" != "200" ]; then reason="HTTP $code"
    elif [ "$(wc -c <"$out" | tr -d ' ')" != "$size" ]; then reason="size mismatch"
    elif [ "$(sha256 "$out")" != "$sum" ]; then reason="sha256 mismatch"
    fi
    rm -f "$out"
    if [ -n "$reason" ]; then echo "FAIL $path: $reason"; fi
  }
  export -f verify_one
  failures="$work/failures.txt"
  jq -r '.artifacts[] | "\(.path) \(.size) \(.sha256)"' "$manifest" \
    | xargs -n 3 -P "$CONCURRENCY" bash -c 'verify_one "$@"' _ >"$failures"
  if [ -s "$failures" ]; then
    echo "verification failed; current.json NOT changed:" >&2
    head -n 20 "$failures" >&2
    exit 1
  fi
  echo "all $count artifacts verified"
fi

# --- build + upload new pointer ----------------------------------------------
new="$work/current.json"
manifest_sha="$(sha256 "$manifest")"
jq -S -n --arg v "$VERSION" --arg base "$base" --arg sha "$manifest_sha" \
  --arg gen "$(jq -r .generated_at "$manifest")" \
  '{base_path: $base, dataset_version: $v, generated_at: $gen, manifest_path: "manifest.json", manifest_sha256: $sha, schema_version: 1}' >"$new"
echo "new current.json:"
jq -c . "$new"

if [ "$DRY_RUN" -eq 1 ]; then
  echo "[dry-run] would upload datasets/current.json to $BUCKET"
  exit 0
fi

if [ -f "$live" ]; then
  cp "$live" "$BACKUP_FILE"
  echo "previous current.json saved to $BACKUP_FILE (undo with --version $(jq -r .dataset_version "$live"))"
fi

npx --yes wrangler r2 object put "$BUCKET/datasets/current.json" \
  --file "$new" --content-type application/json \
  --cache-control "public, max-age=60, must-revalidate" --remote

check="$work/current.check.json"
status="$(fetch "$PUBLIC_URL/datasets/current.json" "$check")"
if [ "$status" != "200" ] || ! cmp -s "$new" "$check"; then
  echo "error: public current.json does not match the uploaded pointer (HTTP $status)" >&2
  exit 1
fi
echo "rolled back: $PUBLIC_URL/datasets/current.json -> $VERSION (clients pick it up within ~60 s)"
