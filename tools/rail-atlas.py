"""Build static, viewport-addressable railway paths from preview-tracks.py extracts."""

import json
import math
from collections import defaultdict, deque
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


def railway_components(source, stations):
    # The free railway shapefile has no service or usage tags. Work with
    # connected ways, including two-point links for topology only.
    grid = defaultdict(list)
    for i, (_, x, y) in enumerate(stations):
        for a in range(int(x * 100) - 1, int(x * 100) + 2):
            for b in range(int(y * 100) - 1, int(y * 100) + 2):
                grid[a, b].append((i, x, y, math.cos(math.radians(y))))
    ways = {}
    links = defaultdict(set)
    anchors = {}
    seen = set()
    for k, coords in read_ways(source):
        ends = tuple(coords[0]), tuple(coords[-1])
        signature = (*sorted(ends), len(coords), tuple(coords[len(coords) // 2]))
        if signature in seen:
            continue
        seen.add(signature)
        ways[k] = ends
        for node in ends:
            links[node].add(k)
        for x, y in coords:
            for i, u, v, scale in grid.get((int(x * 100), int(y * 100)), ()):
                if ((x - u) * scale) ** 2 + (y - v) ** 2 <= (250 / 111320) ** 2:
                    anchors.setdefault(k, set()).add(i)
    # Trim unanchored terminal spurs, then drop isolated loops/yards.
    leaves = deque(n for n, ids in links.items() if len(ids) == 1)
    while leaves:
        node = leaves.popleft()
        if len(links[node]) != 1:
            continue
        k = next(iter(links[node]))
        if k in anchors:
            continue
        for end in ways[k]:
            links[end].discard(k)
            if len(links[end]) == 1:
                leaves.append(end)
    keep = set(anchors)
    pending = list(keep)
    while pending:
        for node in ways[pending.pop()]:
            for k in links.pop(node, ()):
                if k not in keep:
                    keep.add(k)
                    pending.append(k)
    return keep, anchors


def read_ways(source):
    decoder = json.JSONDecoder()
    with source.open() as stream:
        for k, record in enumerate(stream):
            feature = record.partition('"coordinates":')[2]
            if feature:
                coords, _ = decoder.raw_decode(feature)
                if len(coords) >= 2:
                    yield k, coords


def build(code):
    source = ROOT / (code + ".geojson")
    target = OUT / (code + ".json")
    points = ROOT.parent / "osm-stations" / (code + ".json")
    cached = ROOT / (code + ".matched.json")
    inputs = max(p.stat().st_mtime_ns for p in (source, points, Path(__file__)))
    if (
        cached.exists()
        and target.exists()
        and min(cached.stat().st_mtime_ns, target.stat().st_mtime_ns) >= inputs
    ):
        previous = json.loads(target.read_bytes())
        if all((OUT / tile[4]).exists() for tile in previous["tiles"]):
            return previous, json.loads(cached.read_bytes())
    stations = json.loads(points.read_bytes())
    keep, anchors = railway_components(source, stations)
    matched = set()
    groups = defaultdict(list)
    west, east, south, north = 180, -180, 90, -90
    for k, coords in read_ways(source):
        if k not in keep:
            continue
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
        matched.update(anchors.get(k, ()))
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
    rows = [stations[i] for i in sorted(matched)]
    cached.write_text(json.dumps(rows, ensure_ascii=False))
    return result, rows


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True, parents=True)
    manifest = {}
    stops = {}
    for region in REGIONS:
        data, stops[region] = build(region)
        manifest[region] = data["bounds"]
    (OUT / "stations.json").write_text(
        json.dumps(stops, ensure_ascii=False, separators=(",", ":"))
    )
    Path("apps/web/src/ui/shell/atlas-index.json").write_text(
        json.dumps(dict(scale=SCALE, regions=manifest), indent=2)
    )
