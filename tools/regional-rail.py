"""Export reviewed additional rail feeds for the app, independent of the R2 map."""

from array import array
import csv
import datetime as dt
import hashlib
import io
import json
import sys
import zipfile
from collections import defaultdict
from pathlib import Path

PUBLIC = Path("data/build/europe-preview/public")
VERSION = json.loads((PUBLIC / "datasets/current.json").read_bytes())["dataset_version"]
WEB = PUBLIC / "datasets" / VERSION
SCHEDULES = PUBLIC / "departures" / VERSION
OUT = Path("apps/web/public/regional")
OUT.mkdir(parents=True, exist_ok=True)
INDEX = json.loads((SCHEDULES / "index.json").read_bytes())
START = dt.date.fromisoformat(INDEX["start"])
DAYS = INDEX["days"]
# IDs already delivered via the base release. Include every other preview
# operator, including the national services alongside international feeds.
BASE_FEEDS = {
    "at-oebb-gtfs",
    "be-sncb-gtfs",
    "ch-gtfs",
    "de-delfi-gtfs",
    "es-renfe-cercanias-gtfs",
    "es-renfe-mainline-gtfs",
    "fi-digitraffic-gtfs",
    "ie-nta-irish-rail-gtfs",
    "lu-atp-gtfs",
    "nl-ovapi-gtfs",
    "no-entur-netex",
    "sncf-fr-gtfs",
}
LONDON = "london-st-pancras-int-gb-8641c358"


REDIRECTS = {
    "london-gb-4554a3f0": LONDON,
    "monaco-monte-carlo-mc-35feba72": "monaco-monte-carlo-zz-fb9faa5f",
    "nendeln-li-898783bc": "nendeln-at-898783bc",
}


def canonical(city):
    return REDIRECTS.get(city, city)


def encode(data):
    return json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode()


def corsica(archive, cities, paths):
    # Collectivité de Corse GTFS, Open Licence 2.0. Use only locations and
    # track shapes. Its calendar does not cover the winter timetable.
    with zipfile.ZipFile(archive) as feed:

        def rows(name):
            return csv.DictReader(
                io.TextIOWrapper(feed.open(name + ".txt"), encoding="utf-8-sig")
            )

        stops = {s["stop_code"]: s for s in rows("stops")}
        shapes = defaultdict(list)
        for row in rows("shapes"):
            shapes[row["shape_id"]].append(
                (
                    int(row["shape_pt_sequence"]),
                    round(float(row["shape_pt_lat"]) * 1e5),
                    round(float(row["shape_pt_lon"]) * 1e5),
                )
            )
    lines = [[(y, x) for _, y, x in sorted(line)] for line in shapes.values()]
    names = dict(
        BAS="Bastia",
        CAS="Casamozza",
        LEC="Ponte Leccia",
        COR="Corte",
        VIZ="Vizzavona",
        AJA="Ajaccio",
        ROU="L’Île-Rousse",
        CAL="Calvi",
    )
    calls = []
    for code, name in names.items():
        s = stops[code]
        city = "fr-cfc-" + code.lower()
        lat, lon = float(s["stop_lat"]), float(s["stop_lon"])
        cities[city] = dict(
            city_id=city,
            display_name=name,
            country_code="FR",
            location=dict(lat=lat, lon=lon),
            aliases=[s["stop_name"]],
            station_count=1,
        )
        calls.append([city, "CFC-" + code, name, "Europe/Paris", ""])

    def nearest(code, line):
        s = stops[code]
        y, x = float(s["stop_lat"]) * 1e5, float(s["stop_lon"]) * 1e5
        return min(((a - y) ** 2 + (b - x) ** 2, i) for i, (a, b) in enumerate(line))

    for route in ("BAS CAS LEC COR VIZ AJA", "LEC ROU CAL"):
        codes = route.split()
        for u, v in zip(codes, codes[1:]):
            options = []
            for line in lines:
                a, i = nearest(u, line)
                b, j = nearest(v, line)
                if max(a, b) < 100**2 and abs(i - j) > 3:
                    segment = line[min(i, j) : max(i, j) + 1]
                    options.append((a + b, segment if i < j else segment[::-1]))
            path = min(options)[1]
            paths["fr-cfc-" + u.lower(), "fr-cfc-" + v.lower()] = (
                "gtfs_shape_segment",
                pack_curve(path),
            )
    # Selected daily services at major stops, from the operator's Grandes
    # Lignes winter sheet. No weekday-only, conditional or connecting runs.
    mask = "".join(
        "1"
        if dt.date(2026, 11, 2) <= START + dt.timedelta(days=i) <= dt.date(2027, 1, 3)
        else "0"
        for i in range(DAYS)
    )
    trains = []

    def add(number, order, times):
        flat = []
        for i, t in zip(order, times.split(), strict=True):
            seconds = int(t[:2]) * 3600 + int(t[2:]) * 60
            flat.extend([i, seconds, seconds])
        trains.append([0, 0, str(number), flat])

    if "1" in mask:
        add(3, range(6), "0750 0826 0904 0945 1033 1139")
        add(7, range(6), "1548 1620 1655 1736 1826 1932")
        add(9, range(6), "1726 1800 1838 1919 2007 2110")
        add(4, range(5, -1, -1), "0741 0850 0945 1026 1101 1139")
        add(8, range(5, -1, -1), "1534 1639 1735 1813 1848 1922")
        add(10, range(5, -1, -1), "1717 1826 1919 1957 2031 2100")
        add(151, [2, 6, 7], "1030 1145 1225")
        add(153, [2, 6, 7], "1840 1955 2035")
        add(152, [7, 6, 2], "1610 1651 1802")
    return dict(
        stops=calls,
        services=[mask],
        trains=trains,
        fares=[],
        lines=[
            [
                "CFC",
                "Europe/Paris",
                "Chemin de Fer de la Corse",
                "https://cf-corse.corsica/horaires/",
                "Grandes lignes",
            ]
        ],
    )


def reduce_curve(points):
    # Roughly 15 metres. Preserve the most significant bend at every scale.
    keep = {0, len(points) - 1}
    work = [(0, len(points) - 1)]
    while work:
        i, j = work.pop()
        y, x = points[i]
        dy, dx = points[j][0] - y, points[j][1] - x
        best = 0 if len(keep) == 2 else 15 * (dx * dx + dy * dy) ** 0.5
        pivot = None
        for k in range(i + 1, j):
            v, u = points[k]
            area = abs((u - x) * dy - (v - y) * dx)
            if area > best:
                best, pivot = area, k
        if pivot is not None:
            keep.add(pivot)
            work.extend([(i, pivot), (pivot, j)])
    if len(keep) < 3:
        raise ValueError("Missing curve")
    return [points[i] for i in sorted(keep)]


def pack_curve(points):
    # Discard full-resolution vertices before advancing to the next tile.
    return array("i", (v for point in reduce_curve(points) for v in point))


def export_network(cities, edges, geometry):
    groups = defaultdict(list)
    by_id = {c["city_id"]: c for c in cities}
    for a, b, source, flat in geometry:
        if a not in by_id or b not in by_id:
            continue
        key = "corse" if a.startswith("fr-cfc-") else by_id[a]["country_code"].lower()
        groups[key].append((a, b, source, flat))
    chunks = []
    for key, rows in groups.items():
        ids, sources, records = {}, {}, []
        ys, xs = [], []
        for a, b, source, flat in rows:
            i, j = ids.setdefault(a, len(ids)), ids.setdefault(b, len(ids))
            k = sources.setdefault(source, len(sources))
            points = list(zip(flat[::2], flat[1::2]))
            ys.extend(flat[::2])
            xs.extend(flat[1::2])
            y, x = points[-1]
            forward = [i, j, k, *points[0]]
            for (p, q), (u, v) in zip(points, points[1:]):
                forward.extend([u - p, v - q])
            records.append(forward)
            reverse = [j, i, k, y, x]
            for (p, q), (u, v) in zip(reversed(points), reversed(points[:-1])):
                reverse.extend([u - p, v - q])
            records.append(reverse)
        raw = encode(
            dict(version=2, cities=list(ids), sources=list(sources), geometries=records)
        )
        file = "track-" + key + ".json"
        (OUT / file).write_bytes(raw)
        print(key, len(rows), flush=True)
        box = dict(
            west=min(xs) / 1e5,
            east=max(xs) / 1e5,
            south=min(ys) / 1e5,
            north=max(ys) / 1e5,
        )
        chunks.append(
            dict(file=file, bbox=box, lods=[dict(file=file, level=0, bytes=len(raw))])
        )
    (OUT / "tracks.json").write_bytes(encode(dict(version=2, lods=[], chunks=chunks)))
    (OUT / "network.json").write_bytes(encode(dict(cities=cities, edges=edges)))


def main():
    cities, paths, durations = {}, {}, {}
    files, served = [], defaultdict(list)

    def include(feed, shard):
        if not shard["trains"]:
            return
        for stop in shard["stops"]:
            stop[0] = canonical(stop[0])
        for _, _, _, calls in shard["trains"]:
            for i in range(0, len(calls) - 3, 3):
                a, b = [shard["stops"][calls[n]][0] for n in (i, i + 3)]
                seconds = calls[i + 4] - calls[i + 2]
                if a != b and min(calls[i + 4], calls[i + 2]) >= 0 and seconds > 0:
                    durations[a, b] = min(
                        durations.get((a, b), 100000), max(1, round(seconds / 60))
                    )
        for city in sorted({s[0] for s in shard["stops"]}):
            served[city].append(len(files))
        payload = encode(shard)
        name = feed + "-" + hashlib.sha256(payload).hexdigest()[:16] + ".json"
        target = OUT / name
        if not target.exists() or target.read_bytes() != payload:
            target.write_bytes(payload)
        files.append(name)

    include("fr-cfc", corsica(sys.argv[1], cities, paths))
    for file in INDEX["files"]:
        if file.rsplit("-", 1)[0] not in BASE_FEEDS:
            data = (SCHEDULES / file).read_bytes()
            if not file.endswith(hashlib.sha256(data).hexdigest()[:16] + ".json"):
                raise ValueError(file)
            include(file.rsplit("-", 1)[0], json.loads(data))
    boot = json.loads((WEB / "boot.json").read_bytes())
    c = boot["cities"]
    aliases = dict(c["aliases"])
    # The operating graph also contains request stops and seasonal stops.
    # Retain their mapped hops for journey estimates. Only the dated GTFS
    # shards above are allowed to produce departure results.
    base = Path("dist-data/datasets")
    base_version = json.loads((base / "current.json").read_bytes())["dataset_version"]
    existing = set(
        json.loads((base / base_version / "boot.json").read_bytes())["cities"]["id"]
    )
    ids = [canonical(k) for k in c["id"]]
    e = boot["edges"]
    for i, j, minutes, direct in zip(e["from"], e["to"], e["min"], e["direct"]):
        a, b = ids[i], ids[j]
        if (
            direct == 1
            and minutes > 0
            and a != b
            and (a not in existing or b not in existing)
        ):
            durations.setdefault((a, b), minutes)
    for i, original in enumerate(c["id"]):
        city = canonical(original)
        if city == LONDON and original == LONDON:
            continue
        cities[city] = dict(
            city_id=city,
            display_name=c["name"][i],
            location=dict(lat=c["lat_e5"][i] / 1e5, lon=c["lon_e5"][i] / 1e5),
            population=c["pop"][i],
            interest_score=c["interest"][i],
            country_code=boot["countries"][c["country"][i]],
            aliases=aliases.get(i, []),
        )
    cities[LONDON]["aliases"].extend(["London St Pancras Int", "London St Pancras"])
    # Read one geometry tile at a time. Never synthesise a connection.
    manifest = json.loads((WEB / "edge-geometries.manifest.json").read_bytes())
    for chunk in manifest["chunks"]:
        tile = json.loads((WEB / chunk["file"]).read_bytes())
        ids = [canonical(k) for k in tile["cities"]]
        for row in tile["geometries"]:
            a, b = ids[row[0]], ids[row[1]]
            if (a, b) not in durations or (a, b) in paths or (b, a) in paths:
                continue
            y = x = 0
            points = []
            for i in range(3, len(row), 2):
                y += row[i]
                x += row[i + 1]
                points.append((y, x))
            if len(points) > 2:
                paths[a, b] = (tile["sources"][row[2]], pack_curve(points))
    edges, geometry = [], []
    for (a, b), minutes in sorted(durations.items()):
        if (a, b) not in paths and (b, a) not in paths:
            continue
        edges.append([a, b, minutes])
    for (a, b), (source, points) in paths.items():
        if (a, b) not in durations and (b, a) not in durations:
            continue
        geometry.append((a, b, source, points))
    active = {city for a, b, _ in edges for city in (a, b)}
    export_network([cities[k] for k in sorted(active)], edges, geometry)
    (OUT / "index.json").write_bytes(
        encode(dict(start=START.isoformat(), days=DAYS, files=files, cities=served))
    )
    print(
        len(active),
        "cities",
        len(edges),
        "directed edges",
        len(geometry),
        "shapes",
        len(files),
        "timetable files",
    )


if __name__ == "__main__":
    main()
