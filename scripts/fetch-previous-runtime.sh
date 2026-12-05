#!/usr/bin/env bash
# fetch-previous-runtime.sh
# -----------------------------------------------------------------------------
# Download the currently published dataset's cities.json (plus the live
# current.json) from the public R2 URL, so a rebuild can pass
#   aetrain-pipeline run ... --previous-runtime <out dir>
# and publish city-id-redirects.json against it.
#
#   scripts/fetch-previous-runtime.sh --out DIR [--public-url URL]
#
# Writes DIR/current.json and DIR/cities.json (sha256 checked against the
# manifest of the published version) and prints "previous_version=<version>".
#
# Exit codes: 0 ok, 3 nothing published yet (HTTP 404 on current.json: first
# publish), 1 any other failure (never silently build without redirects when a
# dataset is live).
# -----------------------------------------------------------------------------
set -euo pipefail

OUT=""
PUBLIC_URL="${AETRAIN_DATA_PUBLIC_URL:-}"
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="${2:?missing value for --out}"; shift 2 ;;
    --public-url) PUBLIC_URL="${2:?missing value for --public-url}"; shift 2 ;;
    -h|--help) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; exit 1 ;;
  esac
done
[ -n "$OUT" ] || { echo "error: --out DIR is required" >&2; exit 1; }

if [ -z "$PUBLIC_URL" ]; then
  script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  PUBLIC_URL="$(sed -n 's/^const DEFAULT_PUBLIC_URL = "\(.*\)";$/\1/p' "$script_dir/publish-dataset.mjs")"
fi
[ -n "$PUBLIC_URL" ] || { echo "error: no public URL" >&2; exit 1; }
PUBLIC_URL="${PUBLIC_URL%/}"

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d' ' -f1; }
else
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi

fetch() { # url dest -> http status
  curl --silent --show-error --location --retry 4 --retry-delay 3 --retry-all-errors \
    --header 'Accept-Encoding: identity' --header 'Cache-Control: no-cache' \
    --write-out '%{http_code}' --output "$2" "$1" || echo 000
}

mkdir -p "$OUT"
status="$(fetch "$PUBLIC_URL/datasets/current.json" "$OUT/current.json")"
if [ "$status" = "404" ]; then
  rm -f "$OUT/current.json"
  echo "no published dataset at $PUBLIC_URL (HTTP 404); first publish" >&2
  exit 3
fi
[ "$status" = "200" ] || { echo "error: current.json returned HTTP $status" >&2; exit 1; }

version="$(jq -er .dataset_version "$OUT/current.json")"
base="$(jq -er .base_path "$OUT/current.json")"
manifest_sha="$(jq -er .manifest_sha256 "$OUT/current.json")"
manifest_path="$(jq -er .manifest_path "$OUT/current.json")"

tmp_manifest="$(mktemp)"
trap 'rm -f "$tmp_manifest"' EXIT
status="$(fetch "$PUBLIC_URL/${base}${manifest_path}" "$tmp_manifest")"
[ "$status" = "200" ] || { echo "error: manifest returned HTTP $status" >&2; exit 1; }
[ "$(sha256 "$tmp_manifest")" = "$manifest_sha" ] || { echo "error: manifest sha256 differs from current.json" >&2; exit 1; }

status="$(fetch "$PUBLIC_URL/${base}cities.json" "$OUT/cities.json")"
[ "$status" = "200" ] || { echo "error: ${base}cities.json returned HTTP $status" >&2; exit 1; }
want="$(jq -er '.artifacts[] | select(.path == "cities.json") | .sha256' "$tmp_manifest")" \
  || { echo "error: cities.json is not listed in the published manifest" >&2; exit 1; }
[ "$(sha256 "$OUT/cities.json")" = "$want" ] || { echo "error: cities.json sha256 mismatch" >&2; exit 1; }

echo "previous_version=$version"
