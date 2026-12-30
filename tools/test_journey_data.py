"""Offline end-to-end test of `journey-data.py --release` on tiny feeds."""

import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("journey-data.py").resolve()
VERSION = "20270104-031700.000000"
FEED = {
    "agency.txt": "agency_id,agency_name,agency_url,agency_timezone\n"
    "A,Rail,https://example.com,Europe/Oslo\n",
    "calendar_dates.txt": "service_id,date,exception_type\nS,20270105,1\n",
    "routes.txt": "route_id,agency_id,route_short_name,route_type\nR,A,F1,100\n",
    "trips.txt": "route_id,service_id,trip_id\nR,S,T\n",
    "stop_times.txt": "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n"
    "T,08:00:00,08:00:00,1,1\nT,09:00:00,09:00:00,2,2\n",
}


def write_feed(path):
    with zipfile.ZipFile(path, "w") as archive:
        for name, body in FEED.items():
            archive.writestr(name, body)


def write_release(root, sources):
    """The part of a published dataset that the script reads."""
    web = root / "dist-data/datasets" / VERSION
    (web / "services").mkdir(parents=True)
    stops = [
        {
            "source_stop_id": stop,
            "city_id": "city-" + stop,
            "station_id": "station-" + stop,
            "display_name": "Stop " + stop,
        }
        for stop in ("1", "2")
    ]
    patterns = [
        {
            "mode": "rail",
            "replacement_bus": False,
            "source_id": source,
            "route_id": "R",
            "stops": stops,
        }
        for source in sources
    ]
    (web / "services/chunk-0.json").write_text(json.dumps(patterns))
    (web / "cities.json").write_text(
        json.dumps([{"city_id": s["city_id"], "country_code": "NO"} for s in stops])
    )
    records = [
        {
            "source_id": source,
            "local_path": str(path),
            "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        }
        for source, path in sources.items()
    ]
    (web / "attribution.json").write_text(json.dumps({"sources": records}))
    (web / "manifest.json").write_text("{}")
    pointer = {
        "dataset_version": VERSION,
        "base_path": f"datasets/{VERSION}/",
        "manifest_path": "manifest.json",
        "manifest_sha256": hashlib.sha256(b"{}").hexdigest(),
    }
    (root / "dist-data/datasets/current.json").write_text(json.dumps(pointer))


class JourneyDataTest(unittest.TestCase):
    def test_release_reads_gtfs_and_converted_netex_feeds(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            raw = root / "data/cache/raw"
            gtfs = raw / "se-test-gtfs/se-test-gtfs.zip"
            netex = raw / "no-test-netex/rb_norway.zip"
            gtfs.parent.mkdir(parents=True)
            netex.parent.mkdir(parents=True)
            write_feed(gtfs)
            netex.write_bytes(b"NeTEx delivery, not readable as GTFS")
            write_feed(netex.with_name("rb_norway.gtfs.zip"))
            # A conversion left over from another delivery must not be used.
            netex.with_name("another-delivery.gtfs.zip").write_bytes(b"stale")
            write_release(root, {"se-test-gtfs": gtfs, "no-test-netex": netex})

            env = {k: v for k, v in os.environ.items() if k != "CACHE_ROOT"}
            result = subprocess.run(
                [sys.executable, str(SCRIPT), "--release", "dist-data"],
                cwd=root,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)

            public = root / "data/build/release-schedules/public/departures" / VERSION
            index = json.loads((public / "index.json").read_bytes())
            self.assertEqual(
                sorted(name.rsplit("-", 1)[0] for name in index["files"]),
                ["no-test-netex", "se-test-gtfs"],
            )
            self.assertEqual(sorted(index["cities"]), ["city-1", "city-2"])


if __name__ == "__main__":
    unittest.main()
