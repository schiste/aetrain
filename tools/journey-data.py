"""Build the local journey index from the same feeds and identities as the map."""

import csv
import datetime as dt
import hashlib
import io
import json
import os
import sys
import zipfile
from collections import defaultdict
from pathlib import Path

RELEASE = sys.argv[1:2] == ["--release"]
if RELEASE:
    # Keep departure files in a separate immutable prefix. Never change the rail pointer.
    ROOT = Path(sys.argv[2])
    BASE = Path("data/build/release-schedules")
    pointer = json.loads((ROOT / "datasets/current.json").read_bytes())
    VERSION = pointer["dataset_version"]
    WEB = ROOT / pointer["base_path"]
    manifest = WEB / pointer["manifest_path"]
    if hashlib.sha256(manifest.read_bytes()).hexdigest() != pointer["manifest_sha256"]:
        raise ValueError("Invalid rail manifest")
    digests = {
        s["source_id"]: s
        for s in json.loads((WEB / "attribution.json").read_bytes())["sources"]
    }
    RAW = Path(os.environ.get("CACHE_ROOT") or "data/cache") / "raw"
else:
    BASE = Path("data/build/europe-preview")
    WEB = Path("data/build/stage1/europe-preview/local/runtime/web-debug")
    VERSION = json.loads((BASE / "public/datasets/current.json").read_bytes())[
        "dataset_version"
    ]
OUT = BASE / "journeys" / VERSION
OUT.mkdir(exist_ok=True, parents=True)


def map_stops():
    """Only railway routes and feed stop IDs mapped by the normalizer are eligible."""
    stops = defaultdict(dict)
    routes = defaultdict(set)
    for path in sorted((WEB / "services").glob("chunk-*.json")):
        for pattern in json.loads(path.read_bytes()):
            if pattern["mode"] != "rail" or pattern["replacement_bus"]:
                continue
            src = pattern["source_id"]
            routes[src].add(pattern["route_id"])
            for row in pattern["stops"]:
                if not row.get("city_id") or not row.get("station_id"):
                    continue
                key = row["source_stop_id"]
                pair = [row["city_id"], row["station_id"], row["display_name"]]
                if key in stops[src] and stops[src][key][:2] != pair[:2]:
                    raise ValueError(f"Ambiguous stop in {src}: {key}")
                stops[src][key] = pair
    for src in routes:
        (OUT / (src + ".json")).write_text(
            json.dumps([sorted(routes[src]), stops[src]], ensure_ascii=False)
        )
        print(src, len(routes[src]), len(stops[src]), flush=True)


# Keep the service day before the first local departure and allow for
# overnight arrivals. The horizon is tied to the dataset, not build time.
START = dt.date.fromisoformat(VERSION[:8]) - dt.timedelta(days=2)
DAYS = 96
DATES = [(START + dt.timedelta(days=i)).strftime("%Y%m%d") for i in range(DAYS)]
TIMES = {
    "GB": "London",
    "IE": "Dublin",
    "PT": "Lisbon",
    "FI": "Helsinki",
    "EE": "Tallinn",
    "LT": "Vilnius",
    "LV": "Riga",
    "GR": "Athens",
    "RO": "Bucharest",
    "BG": "Sofia",
    "MD": "Chisinau",
    "UA": "Kyiv",
    "TR": "Istanbul",
    "BY": "Minsk",
    "RU": "Moscow",
    "GE": "Asia/Tbilisi",
    "AM": "Asia/Yerevan",
    "AZ": "Asia/Baku",
}
PUBLIC = BASE / "public" / "departures" / VERSION


def rows(z, file):
    name = next(
        (p for p in z.namelist() if p.lower().split("/")[-1] == file + ".txt"), None
    )
    if name:
        with z.open(name) as stream:
            reader = csv.reader(
                io.TextIOWrapper(stream, encoding="utf-8-sig", newline="")
            )
            # Renfe exports fixed-width padded identifiers in part of this feed.
            if Path(z.filename).name == "es-renfe-cercanias-gtfs.zip":
                for row in reader:
                    yield [field.strip() for field in row]
            else:
                yield from reader


def records(z, name):
    lines = rows(z, name)
    header = [s.strip() for s in next(lines, [])]
    for line in lines:
        if line:
            yield dict(zip(header, line))


def calendars(z):
    masks = defaultdict(int)
    index = {date: i for i, date in enumerate(DATES)}
    weekdays = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ]
    for row in records(z, "calendar"):
        active = [row[d] == "1" for d in weekdays]
        masks[row["service_id"]] = sum(
            1 << i
            for i, date in enumerate(DATES)
            if row["start_date"] <= date <= row["end_date"]
            and active[(START.weekday() + i) % 7]
        )
    for row in records(z, "calendar_dates"):
        i = index.get(row["date"])
        if i is not None:
            if row["exception_type"] == "1":
                masks[row["service_id"]] |= 1 << i
            elif row["exception_type"] == "2":
                masks[row["service_id"]] &= ~(1 << i)
    return {k: f"{v:0{DAYS}b}"[::-1] for k, v in masks.items() if v}


def seconds(value):
    if not value:
        return -1
    h, m, s = value.split(":")
    return int(h) * 3600 + int(m) * 60 + int(s)


def write_json(path, data):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")))
    tmp.replace(path)


def build(src, countries):
    source = next(
        base / src
        for base in ([RAW] if RELEASE else [BASE / "cache/raw", Path("data/cache/raw")])
        if (base / src).is_dir()
    )
    if RELEASE:
        record = digests[src]
        original = source / Path(record["local_path"]).name
        with original.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != record["sha256"]:
                raise ValueError("Mismatched rail source: " + src)
        # The pipeline converts NeTEx feeds into a GTFS file beside the original.
        archive = original
        if src.endswith("-netex"):
            archive = original.with_suffix(".gtfs.zip")
    elif src.endswith("-netex"):
        archive = max(source.glob("*.gtfs.zip"), key=os.path.getmtime)
    else:
        archive = source / (src + ".zip")
    cache = OUT / (src + ".index")
    mapping = OUT / (src + ".json")
    stamp = [os.stat(p).st_mtime_ns for p in [archive, mapping, __file__]]
    if cache.exists():
        previous = json.loads(cache.read_bytes())
        if previous["stamp"] == stamp and all(
            (PUBLIC / p).exists() for p in previous["files"]
        ):
            return previous["files"]
    allowed, places = json.loads(mapping.read_bytes())
    allowed = set(allowed)
    files = {}
    with zipfile.ZipFile(archive) as z:
        cal = calendars(z)
        agencies = {r.get("agency_id", ""): r for r in records(z, "agency")}
        routes = {}
        for r in records(z, "routes"):
            if r["route_id"] not in allowed:
                continue
            agency = agencies.get(r.get("agency_id", "")) or next(
                iter(agencies.values()), {}
            )
            if agency.get("agency_timezone"):
                routes[r["route_id"]] = [
                    agency["agency_timezone"],
                    agency["agency_name"],
                    agency.get("agency_fare_url") or agency.get("agency_url", ""),
                    r.get("route_short_name", ""),
                ]
        excluded = {r["trip_id"] for r in records(z, "frequencies")}
        trips = {}
        for row in records(z, "trips"):
            tid, rid, sid = row["trip_id"], row["route_id"], row["service_id"]
            if rid in routes and sid in cal and tid not in excluded:
                trips[tid] = (
                    rid,
                    cal[sid],
                    row.get("trip_short_name") or routes[rid][3],
                    [],
                )
        lines = rows(z, "stop_times")
        header = [s.strip() for s in next(lines)]
        trip, stop, seq, arr, dep = [
            header.index(k)
            for k in (
                "trip_id",
                "stop_id",
                "stop_sequence",
                "arrival_time",
                "departure_time",
            )
        ]
        pickup, drop = [
            header.index(k) if k in header else -1
            for k in ("pickup_type", "drop_off_type")
        ]
        for line in lines:
            if not line or line[trip] not in trips or line[stop] not in places:
                continue
            arrival = (
                -1 if drop >= 0 and line[drop] not in ("", "0") else seconds(line[arr])
            )
            departure = (
                -1
                if pickup >= 0 and line[pickup] not in ("", "0")
                else seconds(line[dep])
            )
            if arrival >= 0 or departure >= 0:
                trips[line[trip]][3].append(
                    (int(line[seq]), line[stop], arrival, departure)
                )
        fares = {
            r["fare_id"]: [r["price"], r["currency_type"]]
            for r in records(z, "fare_attributes")
        }
        zones = (
            {r["stop_id"]: r.get("zone_id", "") for r in records(z, "stops")}
            if fares
            else {}
        )
        rules = [
            [
                r.get("route_id", ""),
                r["origin_id"],
                r["destination_id"],
                *fares[r["fare_id"]],
            ]
            for r in records(z, "fare_rules")
            if r.get("origin_id")
            and r.get("destination_id")
            and not r.get("contains_id")
            and r["fare_id"] in fares
        ]
    # Group by route so a city query loads only relevant shards.
    group = []
    calls = 0

    def flush():
        if not group:
            return
        stops, ids, masks, lines, trains, cities = [], {}, {}, {}, [], set()
        for route, mask, number, times in group:
            flat = []
            for _, key, arrival, departure in times:
                if key not in ids:
                    ids[key] = len(stops)
                    city, station, name = places[key]
                    tz = TIMES.get(countries[city], "Paris")
                    stops.append(
                        [
                            city,
                            station,
                            name,
                            tz if "/" in tz else "Europe/" + tz,
                            zones.get(key, ""),
                        ]
                    )
                    cities.add(city)
                flat.extend([ids[key], arrival, departure])
            trains.append(
                [
                    lines.setdefault(route, len(lines)),
                    masks.setdefault(mask, len(masks)),
                    number,
                    flat,
                ]
            )
        body = {
            "stops": stops,
            "services": list(masks),
            "lines": [[r, *routes[r]] for r in lines],
            "trains": trains,
            "fares": rules,
        }
        payload = json.dumps(body, separators=(",", ":"), ensure_ascii=False).encode()
        file = src + "-" + hashlib.sha256(payload).hexdigest()[:16] + ".json"
        (PUBLIC / file).write_bytes(payload)
        files[file] = sorted(cities)
        group.clear()

    for item in sorted(trips.values(), key=lambda t: t[0]):
        times = item[3]
        if len(times) < 2:
            continue
        times.sort()
        group.append(item)
        calls += len(times)
        if calls >= 20000:
            flush()
            calls = 0
    flush()
    write_json(cache, {"stamp": stamp, "files": files})
    return files


def publish():
    cities, files = defaultdict(list), []
    for path in sorted(OUT.glob("*.index")):
        for name, ids in json.loads(path.read_bytes())["files"].items():
            if not (PUBLIC / name).is_file():
                continue
            for city in ids:
                cities[city].append(len(files))
            files.append(name)
    write_json(
        PUBLIC / "index.json",
        {"start": START.isoformat(), "days": DAYS, "files": files, "cities": cities},
    )


if __name__ == "__main__":
    if sys.argv[1:] == ["map"]:
        map_stops()
    else:
        PUBLIC.mkdir(parents=True, exist_ok=True)
        if not any(OUT.glob("*.json")):
            map_stops()
        codes = {
            c["city_id"]: c["country_code"]
            for c in json.loads((WEB / "cities.json").read_bytes())
        }
        sources = ([] if RELEASE else sys.argv[1:]) or sorted(
            (p.stem for p in OUT.glob("*.json")),
            key=lambda src: (
                src not in ("gb-eurostar-gtfs", "sncf-fr-gtfs", "gb-transit-gtfs"),
                src in ("de-delfi-gtfs", "ch-gtfs", "nl-ovapi-gtfs", "se-mdb-gtfs"),
                src,
            ),
        )
        for src in sources:
            print("Building", src, flush=True)
            count = len(build(src, codes))
            print(count, "shards", flush=True)
            publish()
        if RELEASE:
            artifacts = []
            index = json.loads((PUBLIC / "index.json").read_bytes())
            if not index["files"]:
                raise ValueError("Empty departures dataset")
            for name in [*index["files"], "index.json"]:
                raw = (PUBLIC / name).read_bytes()
                artifacts.append(
                    {
                        "path": name,
                        "size": len(raw),
                        "sha256": hashlib.sha256(raw).hexdigest(),
                        "content_type": "application/json",
                    }
                )
            write_json(
                PUBLIC / "manifest.json",
                {
                    "dataset_version": VERSION,
                    "artifacts": artifacts,
                    "artifact_count": len(artifacts),
                    "total_bytes": sum(a["size"] for a in artifacts),
                },
            )
            staging = BASE / "public/datasets"
            staging.mkdir(exist_ok=True)
            write_json(
                staging / "current.json",
                {
                    "dataset_version": VERSION,
                    "base_path": f"departures/{VERSION}/",
                    "manifest_path": "manifest.json",
                    "manifest_sha256": hashlib.sha256(
                        (PUBLIC / "manifest.json").read_bytes()
                    ).hexdigest(),
                },
            )
