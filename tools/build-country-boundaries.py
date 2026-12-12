#!/usr/bin/env python3
"""Regenerate data/reference/europe-countries.geojson from Natural Earth.

Input : Natural Earth 1:10m Admin 0 - Countries (GeoJSON), public domain.
Output: compact GeoJSON, one MultiPolygon feature per country, properties
        {"cc": "<ISO 3166-1 alpha-2>"}.

Steps (stdlib only, deterministic):
  1. keep the countries listed in COUNTRIES (code taken from ISO_A2_EH, which is
     populated for France/Norway/Kosovo where ISO_A2 is -99; Northern Cyprus is
     folded into CY);
  2. clip every ring to the Europe window BBOX (Sutherland-Hodgman), which
     drops overseas territories and the Asian bulk of Russia/Turkey/etc.;
  3. simplify rings with Douglas-Peucker at TOLERANCE_DEG (tiny rings are kept as is);
  4. drop rings smaller than MIN_RING_AREA_DEG2 unless that would leave the
     country with no ring (keeps Monaco, Vatican, ...);
  5. round coordinates to PRECISION decimals (5 for tiny rings) and write compact JSON.

Usage:
  python3 -I tools/build-country-boundaries.py \
      --input path/to/ne_10m_admin_0_countries.geojson \
      --output data/reference/europe-countries.geojson
  (omit --input to download the pinned release into a temp file)
"""
import argparse
import json
import sys
import tempfile
import urllib.request
from pathlib import Path

NE_VERSION = "v5.1.2"
NE_URL = (
    "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/"
    f"{NE_VERSION}/geojson/ne_10m_admin_0_countries.geojson"
)
# lon_min, lat_min, lon_max, lat_max
BBOX = (-32.0, 26.0, 52.0, 72.0)
TOLERANCE_DEG = 0.006  # ~650 m
MIN_RING_AREA_DEG2 = 1e-4  # ~1 km2
PRECISION = 3  # ~110 m
SMALL_RING_EXTENT_DEG = 0.05  # rings smaller than this are not simplified and keep 5 decimals (Vatican, Monaco)
COUNTRIES = {
    "AD", "AL", "AM", "AT", "AX", "AZ", "BA", "BE", "BG", "BY", "CH", "CY", "CZ",
    "DE", "DK", "EE", "ES", "FI", "FO", "FR", "GB", "GE", "GG", "GI", "GR", "HR",
    "HU", "IE", "IM", "IS", "IT", "JE", "LI", "LT", "LU", "LV", "MC", "MD", "ME",
    "MK", "MT", "NL", "NO", "PL", "PT", "RO", "RS", "RU", "SE", "SI", "SK", "SM",
    "TR", "UA", "VA", "XK",
}


def country_code(props):
    if props.get("ADMIN") == "Northern Cyprus":
        return "CY"
    code = props.get("ISO_A2_EH")
    if not code or code == "-99":
        code = props.get("ISO_A2")
    return code


def clip_ring(ring, bbox):
    xmin, ymin, xmax, ymax = bbox

    def clip(points, inside, intersect):
        out = []
        for i, cur in enumerate(points):
            prev = points[i - 1]
            if inside(cur):
                if not inside(prev):
                    out.append(intersect(prev, cur))
                out.append(cur)
            elif inside(prev):
                out.append(intersect(prev, cur))
        return out

    def at_x(x):
        return lambda a, b: (x, a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0]))

    def at_y(y):
        return lambda a, b: (a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]), y)

    pts = [tuple(p[:2]) for p in (ring[:-1] if ring[0] == ring[-1] else ring)]
    for inside, inter in (
        (lambda p: p[0] >= xmin, at_x(xmin)),
        (lambda p: p[0] <= xmax, at_x(xmax)),
        (lambda p: p[1] >= ymin, at_y(ymin)),
        (lambda p: p[1] <= ymax, at_y(ymax)),
    ):
        if not pts:
            return []
        pts = clip(pts, inside, inter)
    return pts


def douglas_peucker(points, tol):
    """Douglas-Peucker over a closed ring given as an open list of points."""
    n = len(points)
    if n <= 4:
        return points
    a = min(range(n), key=lambda i: (points[i][0], points[i][1]))
    b = max(range(n), key=lambda i: (points[i][0], points[i][1]))
    if a > b:
        a, b = b, a
    keep = [False] * n
    keep[a] = keep[b] = True
    for start, end in ((a, b), (b, a + n)):
        stack = [(start, end)]
        while stack:
            lo, hi = stack.pop()
            if hi - lo < 2:
                continue
            p0, p1 = points[lo % n], points[hi % n]
            dx, dy = p1[0] - p0[0], p1[1] - p0[1]
            norm = dx * dx + dy * dy
            best, best_i = -1.0, -1
            for i in range(lo + 1, hi):
                p = points[i % n]
                if norm == 0:
                    d = ((p[0] - p0[0]) ** 2 + (p[1] - p0[1]) ** 2) ** 0.5
                else:
                    t = max(0.0, min(1.0, ((p[0] - p0[0]) * dx + (p[1] - p0[1]) * dy) / norm))
                    d = ((p[0] - (p0[0] + t * dx)) ** 2 + (p[1] - (p0[1] + t * dy)) ** 2) ** 0.5
                if d > best:
                    best, best_i = d, i
            if best > tol:
                keep[best_i % n] = True
                stack.append((lo, best_i))
                stack.append((best_i, hi))
    return [p for p, k in zip(points, keep) if k]


def ring_area(points):
    s = 0.0
    for i, p in enumerate(points):
        q = points[(i + 1) % len(points)]
        s += p[0] * q[1] - q[0] * p[1]
    return abs(s) / 2.0


def process_polygon(rings, tolerance=TOLERANCE_DEG):
    out = []
    for idx, ring in enumerate(rings):
        clipped = clip_ring(ring, BBOX)
        if len(clipped) < 3:
            if idx == 0:
                return None  # outer ring gone: drop the whole polygon
            continue
        xs = [p[0] for p in clipped]
        ys = [p[1] for p in clipped]
        small = max(max(xs) - min(xs), max(ys) - min(ys)) < SMALL_RING_EXTENT_DEG
        simple = clipped if small else douglas_peucker(clipped, tolerance)
        digits = 5 if small else PRECISION
        rounded = []
        for x, y in simple:
            pt = (round(x, digits), round(y, digits))
            if not rounded or rounded[-1] != pt:
                rounded.append(pt)
        if len(rounded) < 3:
            if idx == 0:
                return None
            continue
        rounded.append(rounded[0])
        out.append([list(p) for p in rounded])
    return out or None


def outer_area(polygon):
    return ring_area([tuple(c) for c in polygon[0][:-1]])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--input")
    parser.add_argument("--output", default="data/reference/europe-countries.geojson")
    parser.add_argument("--web-output", help="Optional compact canvas map by country code")
    args = parser.parse_args()

    if args.input:
        source = Path(args.input)
    else:
        tmp = Path(tempfile.mkdtemp()) / "ne_10m_admin_0_countries.geojson"
        print(f"downloading {NE_URL}", file=sys.stderr)
        urllib.request.urlretrieve(NE_URL, tmp)
        source = tmp
    data = json.loads(source.read_text(encoding="utf-8"))

    by_country = {}
    for feature in data["features"]:
        cc = country_code(feature["properties"])
        if cc not in COUNTRIES:
            continue
        geom = feature["geometry"]
        polys = geom["coordinates"] if geom["type"] == "MultiPolygon" else [geom["coordinates"]]
        for poly in polys:
            processed = process_polygon(poly)
            if processed:
                by_country.setdefault(cc, []).append(processed)

    features = []
    for cc in sorted(by_country):
        polys = by_country[cc]
        kept = [p for p in polys if outer_area(p) >= MIN_RING_AREA_DEG2]
        kept = kept or [max(polys, key=outer_area)]
        features.append(
            {
                "type": "Feature",
                "properties": {"cc": cc},
                "geometry": {"type": "MultiPolygon", "coordinates": kept},
            }
        )
    if args.web_output:
        # Keep small countries even when their entire area falls below the
        # island cutoff. The detailed geometry stays in the Rust pipeline.
        web = {}
        for feature in features:
            polygons = feature["geometry"]["coordinates"]
            largest = max(polygons, key=outer_area)
            web[feature["properties"]["cc"]] = [
                process_polygon(poly, 0.045) or poly
                for poly in polygons if poly is largest or outer_area(poly) >= 0.01
            ]
        Path(args.web_output).write_text(
            json.dumps(web, separators=(",", ":")) + "\n", encoding="utf-8"
        )
    missing = COUNTRIES - set(by_country)
    if missing:
        print(f"warning: no geometry for {sorted(missing)}", file=sys.stderr)
    Path(args.output).write_text(
        json.dumps({"type": "FeatureCollection", "features": features}, separators=(",", ":"))
        + "\n",
        encoding="utf-8",
    )
    print(f"wrote {args.output} ({len(features)} countries)", file=sys.stderr)


if __name__ == "__main__":
    main()
