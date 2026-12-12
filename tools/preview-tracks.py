"""Extract only OSM railway shapes from Geofabrik using bounded HTTP ranges."""
import io
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path("data/build/europe-preview/tracks")
REGIONS = {
    "FR-COR": ["france/corse"],
    "DK": ["denmark"], "SE": ["sweden"], "PT": ["portugal"],
    "PL": ["poland/" + r for r in (
        "dolnoslaskie", "kujawsko-pomorskie", "lodzkie", "lubelskie", "lubuskie",
        "malopolskie", "mazowieckie", "opolskie", "podkarpackie", "podlaskie",
        "pomorskie", "slaskie", "swietokrzyskie", "warminsko-mazurskie",
        "wielkopolskie", "zachodniopomorskie")],
    "CZ": ["czech-republic/" + r for r in (
        "jihocesky", "jihomoravsky", "karlovarsky", "kralovehradecky", "liberecky",
        "moravskoslezky", "olomoucky", "pardubicky", "plzensky", "praha",
        "stredocesky", "ustecky", "vysocina", "zlinsky")], "HU": ["hungary"], "RO": ["romania"],
    "HR": ["croatia"], "SK": ["slovakia"], "SI": ["slovenia"],
    "UA": ["ukraine"], "LI": ["liechtenstein"], "MC": ["monaco"],
    "GB": ["united-kingdom/" + r for r in ("england", "scotland", "wales")],
    "RU": ["russia/" + r for r in ("central-fed-district", "kaliningrad",
          "north-caucasus-fed-district", "northwestern-fed-district",
          "south-fed-district", "volga-fed-district")],
    "AL": ["albania"], "BA": ["bosnia-herzegovina"], "BG": ["bulgaria"],
    "EE": ["estonia"], "GR": ["greece"], "LT": ["lithuania"], "LV": ["latvia"],
    "MD": ["moldova"], "ME": ["montenegro"], "MK": ["macedonia"],
    "RS": ["serbia"], "XK": ["kosovo"], "TR": ["turkey"], "IT": ["italy/" + r for r in ("nord-ovest", "centro", "isole", "nord-est", "sud")],
    "GE": ["georgia"], "AM": ["asia/armenia"], "AZ": ["asia/azerbaijan"],
    "BY": ["belarus"], "IE": ["ireland-and-northern-ireland"],
    "FR": ["france/nord-pas-de-calais", "france/picardie", "france/ile-de-france"],
    "BE": ["belgium"],
}


def fetch(url, byte_range, limit):
    return subprocess.check_output([
        "curl", "-fsSL", "--retry", "2", "--max-time", "180", "--range", byte_range,
        "--max-filesize", str(limit), "--write-out", "%{response_code} %{url_effective}",
        url
    ])


def read_range(url, span, limit):
    data = fetch(url, span, limit)
    pos = data.rfind(b"206 https://download.geofabrik.de/")
    if pos < 0:
        raise ValueError("Expected HTTP partial content from Geofabrik")
    return data[:pos], data[pos + 4:].decode()


def members(region, layer="railways"):
    path = region if region.startswith(("asia/", "russia/")) else "europe/" + region
    url = f"https://download.geofabrik.de/{path}/{region.split('/')[-1]}-latest-free.shp.zip"
    tail, pinned = read_range(url, "-65536", 65536)
    # A sparse temporary file lets zipfile validate offsets, ZIP64 and CRCs.
    end = tail.rindex(b"PK\x05\x06")
    size, offset = struct.unpack_from("<II", tail, end + 12)
    if offset == 0xffffffff:
        end = tail.rindex(b"PK\x06\x06")
        size, offset = struct.unpack_from("<QQ", tail, end + 40)
    with tempfile.TemporaryFile() as tmp:
        tmp.seek(offset + size - end)
        tmp.write(tail)
        tmp.flush()
        with zipfile.ZipFile(tmp) as archive:
            parts = {}
            for ext in ("dbf", "shp"):
                info = archive.getinfo(f"gis_osm_{layer}_free_1." + ext)
                start = info.header_offset
                length = info.compress_size + 1024
                if length > 128_000_000 or info.file_size > 512_000_000:
                    raise ValueError("Rail layer exceeds preview budget")
                data, _ = read_range(pinned, f"{start}-{start + length - 1}", length)
                tmp.seek(start)
                tmp.write(data)
                tmp.flush()
                parts[ext] = archive.read(info)
            print(pinned, flush=True)
            return parts, pinned


def lines(parts):
    dbf = parts["dbf"]
    count, header, width = struct.unpack_from("<IHH", dbf, 4)
    column = 1
    for i in range(32, header - 1, 32):
        if dbf[i:i+11].split(b"\0")[0].lower() == b"fclass":
            break
        column += dbf[i + 16]
    else:
        raise ValueError("Missing fclass")
    shp = io.BytesIO(parts["shp"])
    shp.seek(100)
    for row in range(count):
        _, words = struct.unpack(">II", shp.read(8))
        data = shp.read(words * 2)
        start = header + row * width
        if dbf[start] == 42 or dbf[start + column:start + column + dbf[i+16]].strip() not in (
            b"rail", b"narrow_gauge", b"rack"
        ):
            continue
        if struct.unpack_from("<I", data)[0] != 3:
            raise ValueError("Expected polyline")
        n, vertices = struct.unpack_from("<II", data, 36)
        indexes = (*struct.unpack_from(f"<{n}I", data, 44), vertices)
        points = list(struct.iter_unpack("<dd", data[44 + n * 4:]))
        for a, b in zip(indexes, indexes[1:]):
            yield points[a:b]


def infrastructure(code):
    """Make a compact path for the map without creating any passenger edges."""
    if code not in ("AL", "BY", "RU"):
        return
    output = ROOT.parent / "public" / "infrastructure"
    output.mkdir(parents=True, exist_ok=True)
    source = ROOT / (code + ".geojson")
    target = output / (code + ".json")
    if target.exists() and target.stat().st_mtime_ns >= max(source.stat().st_mtime_ns, Path(__file__).stat().st_mtime_ns):
        return
    paths = []
    with source.open() as stream:
        for record in stream:
            # One feature per line, as written by extract below.
            feature = record.partition('"coordinates":')[2]
            if not feature:
                continue
            points, _ = json.JSONDecoder().raw_decode(feature)
            if len(points) < 3 or min(p[0] for p in points) > 52:
                continue
            # Integer Web Mercator world coordinates, at roughly 1 m resolution.
            path = []
            for lon, lat in points:
                px = round((lon + 180) / 360 * 40_000_000)
                py = round((0.5 - math.asinh(math.tan(math.radians(lat))) / math.tau) * 40_000_000)
                if not path or (px, py) != path[-1]:
                    path.append((px, py))
            x, y = path[0]
            dx, dy = path[-1][0] - x, path[-1][1] - y
            if not any(dx * (b - y) != dy * (a - x) for a, b in path[1:-1]):
                continue
            # Relative commands keep low-order deltas small on the wire.
            paths.append(f"M{x} {y}l" + " ".join(
                f"{u-a} {v-b}" for (a, b), (u, v) in zip(path, path[1:])
            ))
    if not paths:
        raise ValueError("No track curves")
    target.write_text(json.dumps({"scale": 40_000_000, "path": "".join(paths)}))
    print(code, len(paths), "infrastructure curves", flush=True)


def extract(code):
    target = ROOT / (code + ".geojson")
    if target.exists():
        return
    urls = []
    with target.with_suffix(".tmp").open("w") as out:
        out.write('{"type":"FeatureCollection","features":[')
        count = 0
        for region in REGIONS[code]:
            parts, url = members(region)
            urls.append(url)
            for line in lines(parts):
                if count:
                    out.write(",\n")
                json.dump({"type": "Feature", "properties": {}, "geometry": {
                    "type": "LineString", "coordinates": line}}, out, separators=(",", ":"))
                count += 1
        if not count:
            raise ValueError("Empty railway layer")
        out.write('],"sources":' + json.dumps(urls) + '}')
    target.with_suffix(".tmp").replace(target)
    print(code, count, "track features", flush=True)


if __name__ == "__main__":
    ROOT.mkdir(parents=True, exist_ok=True)
    failed = []
    for code in sys.argv[1:] or REGIONS:
        try:
            extract(code)
            infrastructure(code)
        except Exception as error:
            print(code, error, flush=True)
            failed.append(code)
    if failed:
        sys.exit("Failed: " + ", ".join(failed))
