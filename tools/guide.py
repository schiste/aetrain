"""Build the bundled, deterministic Wikidata guide without keys or model calls."""

import argparse
import csv
import hashlib
import io
import json
import math
import os
import re
import subprocess
import time
from pathlib import Path
from urllib.parse import unquote

# Exact P31 classes avoid transitive queries against the public service.
ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "apps/web/src/journey/guide.json"
TYPES = json.loads(OUT.with_name("categories.json").read_text())
CACHE = Path(os.environ.get("CACHE_ROOT") or ROOT / "data/cache") / "journey-guide"
AGENT = "AetrainRailPlanner/0.1 (https://aetrain.pages.dev)"


def download(kind):
    query = f"""SELECT ?item ?coord ?name ?links ?article WHERE {{
      ?item wdt:P31 wd:{kind}; wikibase:sitelinks ?links; wdt:P625 ?coord; rdfs:label ?name.
      FILTER(?links>=4 && lang(?name)="en")
      FILTER NOT EXISTS {{ ?item wdt:P576 ?end. FILTER(?end < NOW()) }}
      OPTIONAL {{?article schema:about ?item; schema:isPartOf <https://en.wikipedia.org/>.}}
    }}"""
    return subprocess.check_output(
        [
            "curl",
            "-fsSG",
            "--compressed",
            "--max-time",
            "95",
            "-A",
            AGENT,
            "https://query.wikidata.org/sparql",
            "--data-urlencode",
            "query=" + query,
            "-H",
            "Accept: text/csv",
        ]
    ).decode()


def parse(raw):
    rows = csv.DictReader(io.StringIO(raw), strict=True)
    if rows.fieldnames != ["item", "coord", "name", "links", "article"]:
        raise ValueError("unexpected Wikidata response")
    found = {}
    for r in rows:
        if None in r or None in r.values():
            raise ValueError("truncated or malformed Wikidata row")
        item = re.fullmatch(r"https?://www.wikidata.org/entity/Q([1-9]\d*)", r["item"])
        coord = re.fullmatch(r"Point\(([-.\d]+) ([-.\d]+)\)", r["coord"])
        if not item or not r["links"].isdigit():
            raise ValueError("invalid row")
        if not coord or not r["name"].strip():
            continue
        lon, lat = map(float, coord.groups())
        if (
            not math.isfinite(lat)
            or not math.isfinite(lon)
            or not (-12 <= lon <= 53 and 34 <= lat <= 72)
        ):
            continue
        url = r["article"]
        article = (
            unquote(url.split("/wiki/", 1)[1]).replace("_", " ")
            if url.startswith("https://en.wikipedia.org/wiki/")
            else ""
        )
        name = r["name"].strip()
        row = [
            int(item[1]),
            round(lat, 5),
            round(lon, 5),
            name,
            int(r["links"]),
            1 if article == name else article,
        ]
        found.setdefault(row[0], row)
    if not found:
        raise ValueError("empty category")
    return sorted(found.values())


def write(path, content):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(
        json.dumps(content, ensure_ascii=False, separators=(",", ":")) + "\n"
    )
    tmp.replace(path)


def attach(root, result):
    """Add the optional guide before the versioned dataset is verified and published."""
    pointer = root / "datasets/current.json"
    current = json.loads(pointer.read_bytes())
    directory = root / current["base_path"]
    manifest = directory / current["manifest_path"]
    if hashlib.sha256(manifest.read_bytes()).hexdigest() != current["manifest_sha256"]:
        raise ValueError("unverified dataset manifest")
    meta = json.loads(manifest.read_bytes())
    if meta["dataset_version"] != current["dataset_version"]:
        raise ValueError("wrong dataset version")
    path = directory / "journey-guide.json"
    write(path, result)
    artifacts = [a for a in meta["artifacts"] if a["path"] != path.name]
    artifacts.append(
        {
            "path": path.name,
            "content_type": "application/json",
            "size": path.stat().st_size,
            "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        }
    )
    meta.update(
        artifacts=sorted(artifacts, key=lambda a: a["path"]),
        artifact_count=len(artifacts),
        total_bytes=sum(a["size"] for a in artifacts),
    )
    write(manifest, meta)
    current.update(
        manifest_sha256=hashlib.sha256(manifest.read_bytes()).hexdigest(),
        journey_guide=True,
    )
    write(pointer, current)


def refresh(force=False, offline=False, dataset=None, cache_only=False):
    CACHE.mkdir(parents=True, exist_ok=True)
    old = json.loads(OUT.read_text()) if OUT.exists() else {}
    result = {}
    for kind in TYPES:
        path = CACHE / (kind + "-active.json")
        rows = old.get(kind, [])
        cached = False
        if path.exists():
            try:
                candidate = json.loads(path.read_bytes())
                if (
                    isinstance(candidate, list)
                    and candidate
                    and len(candidate) >= 0.8 * len(rows)
                ):
                    rows = candidate
                    cached = True
            except ValueError:
                print(kind, "invalid cached category", flush=True)
        if not offline and (
            force or not cached or time.time() - path.stat().st_mtime > 30 * 86400
        ):
            try:
                fresh = parse(download(kind))
                if len(fresh) < 0.8 * len(rows):
                    raise ValueError("unexpected coverage drop")
                write(path, fresh)
                rows = fresh
            except (subprocess.CalledProcessError, ValueError, csv.Error) as exc:
                print(
                    kind,
                    "refresh failed, retaining previous records",
                    str(exc)[:100],
                    flush=True,
                )
            time.sleep(2)
        print(kind, len(rows), flush=True)
        if rows:
            result[kind] = rows
    if not result:
        raise SystemExit("No usable Wikidata guide available")
    if cache_only:
        return
    if dataset:
        attach(dataset, result)
    else:
        write(OUT, result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--force", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--cache-only", action="store_true")
    parser.add_argument(
        "--dataset", type=Path, help="Attach guide to an unpublished dataset layout"
    )
    args = parser.parse_args()
    refresh(args.force, args.offline, args.dataset, args.cache_only)
