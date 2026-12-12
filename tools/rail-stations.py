"""Extract named OSM train stations from Geofabrik transport point layers."""

import io
import json
import runpy
import struct
import sys
from pathlib import Path

tracks = runpy.run_path("tools/preview-tracks.py")
out = Path("data/build/europe-preview/osm-stations")
out.mkdir(parents=True, exist_ok=True)


def stations(region):
    data, _ = tracks["members"](region, "transport")
    dbf = data["dbf"]
    count, header, width = struct.unpack_from("<IHH", dbf, 4)
    cols = {}
    offset = 1
    for i in range(32, header - 1, 32):
        key = dbf[i : i + 11].partition(b"\0")[0].decode().lower()
        cols[key] = slice(offset, offset + dbf[i + 16])
        offset += dbf[i + 16]
    shp = io.BytesIO(data["shp"])
    shp.seek(100)
    for i in range(count):
        _, length = struct.unpack(">II", shp.read(8))
        point = shp.read(length * 2)
        row = dbf[header + i * width : header + (i + 1) * width]
        if row[0] == 42 or row[cols["fclass"]].strip() not in (
            b"railway_station",
            b"railway_halt",
        ):
            continue
        name = row[cols["name"]].strip().decode(errors="replace")
        if name:
            _, lon, lat = struct.unpack("<Idd", point)
            yield name, round(lon, 5), round(lat, 5)


failed = []
for code in (
    sys.argv[1:]
    or "GB IT EE LT HU DK GR SI HR BG SK PT RS BA MD ME MK UA XK TR CZ".split()
):
    target = out / (code + ".json")
    if target.exists():
        continue
    try:
        rows = sorted(
            {s for region in tracks["REGIONS"][code] for s in stations(region)}
        )
        if not rows:
            raise ValueError("No stations")
        target.write_text(json.dumps(rows, ensure_ascii=False, separators=(",", ":")))
        print(code, len(rows), flush=True)
    except Exception as error:
        print(code, error, flush=True)
        failed.append(code)

if failed:
    raise SystemExit("Failed station layers: " + ", ".join(failed))

all_stations = {p.stem: json.loads(p.read_bytes()) for p in sorted(out.glob("*.json"))}
target = Path("apps/web/public/rail-atlas/stations.json")
target.write_text(json.dumps(all_stations, ensure_ascii=False, separators=(",", ":")))
print(sum(map(len, all_stations.values())), "mapped stations")
