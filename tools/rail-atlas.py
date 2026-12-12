"""Build static, viewport-addressable railway paths from preview-tracks.py extracts."""

import json
import math
from collections import defaultdict
from pathlib import Path

ROOT = Path("data/build/europe-preview/tracks")
OUT = Path("apps/web/public/rail-atlas")
REGIONS = "GB IE IT FR-COR PT DK SE PL CZ SK HU SI HR RO BG GR EE LV LT UA MD BA RS MK ME XK LI MC TR GE AM AZ".split()
SCALE = 40_000_000


def project(lon, lat):
    return (
        round((lon + 180) / 360 * SCALE),
        round((0.5 - math.asinh(math.tan(math.radians(lat))) / math.tau) * SCALE),
    )


def simplify(points, tolerance):
    # Preserve the most significant bend even on short ways at overview zoom.
    stack = [(0, len(points) - 1)]
    keep = {0, len(points) - 1}
    while stack:
        i, j = stack.pop()
        x, y = points[i]
        dx, dy = points[j][0] - x, points[j][1] - y
        threshold = tolerance * math.hypot(dx, dy) if len(keep) > 2 else 0
        best = None
        for k in range(i + 1, j):
            u, v = points[k]
            d = abs(dx * (v - y) - dy * (u - x))
            if d > threshold:
                threshold, best = d, k
        if best is not None:
            keep.add(best)
            stack.extend([(i, best), (best, j)])
    if len(keep) < 3:
        return ""
    line = [points[k] for k in sorted(keep)]
    return f"M{line[0][0]} {line[0][1]}l" + " ".join(
        f"{u - x} {v - y}" for (x, y), (u, v) in zip(line, line[1:])
    )


def build(code):
    source = ROOT / (code + ".geojson")
    target = OUT / (code + ".json")
    if target.exists() and target.stat().st_mtime_ns >= max(
        source.stat().st_mtime_ns, Path(__file__).stat().st_mtime_ns
    ):
        return json.loads(target.read_bytes())
    groups = defaultdict(list)
    west, east, south, north = 180, -180, 90, -90
    with source.open() as stream:
        for record in stream:
            feature = record.partition('"coordinates":')[2]
            if not feature:
                continue
            coords, _ = json.JSONDecoder().raw_decode(feature)
            if len(coords) < 3:
                continue
            xs, ys = zip(*coords)
            a, b, c, d = min(xs), min(ys), max(xs), max(ys)
            # Omit short sidings at overview scales.
            if max(c - a, d - b) < 0.001:
                continue
            line = [project(*p) for p in coords]
            path = simplify(line, 12)
            if not path:
                continue
            key = math.floor(a / 3), math.floor(b / 2)
            overview = simplify(line, 130) if max(c - a, d - b) >= 0.009 else ""
            groups[key].append((a, b, c, d, overview, path))
            west, south, east, north = (
                min(a, west),
                min(b, south),
                max(c, east),
                max(d, north),
            )
    if not groups:
        raise ValueError(f"No railway paths in {code}")
    tiles = []
    for (x, y), rows in sorted(groups.items()):
        a, b, c, d, overview, detail = zip(*rows)
        file = f"{code}-{x}-{y}.txt"
        (OUT / file).write_text("".join(detail))
        tiles.append([min(a), min(b), max(c), max(d), file, "".join(overview)])
    result = dict(bounds=[west, south, east, north], tiles=tiles)
    target.write_text(json.dumps(result, separators=(",", ":")))
    print(code, len(tiles), flush=True)
    return result


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True, parents=True)
    manifest = {}
    for region in REGIONS:
        manifest[region] = build(region)["bounds"]
    Path("apps/web/src/ui/shell/atlas-index.json").write_text(
        json.dumps(dict(scale=SCALE, regions=manifest), indent=2)
    )
