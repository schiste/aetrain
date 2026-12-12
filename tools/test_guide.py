"""Small offline checks for the scheduled Wikidata import and publication metadata."""

import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import guide

CSV = """item,coord,name,links,article
http://www.wikidata.org/entity/Q42,Point(-2.2 51.1),"City, Museum",6,https://en.wikipedia.org/wiki/City_Museum
http://www.wikidata.org/entity/Q42,Point(-2.2 51.1),Duplicate,6,
http://www.wikidata.org/entity/Q11,Point(90.0 0.1),Outside,5,
"""


class GuideTest(unittest.TestCase):
    def test_import(self):
        self.assertEqual(
            guide.parse(CSV), [[42, 51.1, -2.2, "City, Museum", 6, "City Museum"]]
        )
        for bad in ("<html>Bad gateway", CSV.splitlines()[0], CSV + "broken\n"):
            with self.assertRaises(ValueError):
                guide.parse(bad)

    def test_bad_refresh_keeps_previous_category(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "guide.json"
            original = {"Q2977": guide.parse(CSV)}
            guide.write(out, original)
            with (
                patch.multiple(
                    guide, OUT=out, CACHE=root, TYPES={"Q2977": "Architecture"}
                ),
                patch.object(guide, "download", return_value="broken"),
                patch.object(guide.time, "sleep"),
            ):
                guide.refresh()
                self.assertEqual(json.loads(out.read_bytes()), original)
                guide.refresh(offline=True)
                self.assertEqual(json.loads(out.read_bytes()), original)

    def test_versioned_guide_verifies_and_replaces(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data = root / "datasets/test"
            data.mkdir(parents=True)
            manifest = data / "manifest.json"
            pointer = data.parent / "current.json"
            guide.write(manifest, {"dataset_version": "test", "artifacts": []})
            guide.write(
                pointer,
                {
                    "dataset_version": "test",
                    "base_path": "datasets/test/",
                    "manifest_path": "manifest.json",
                    "manifest_sha256": hashlib.sha256(
                        manifest.read_bytes()
                    ).hexdigest(),
                },
            )
            for _ in range(2):
                guide.attach(root, {"Q2977": guide.parse(CSV)})
                current = json.loads(pointer.read_bytes())
                self.assertTrue(current["journey_guide"])
                self.assertEqual(
                    current["manifest_sha256"],
                    hashlib.sha256(manifest.read_bytes()).hexdigest(),
                )
                meta = json.loads(manifest.read_bytes())
                [row] = meta["artifacts"]
                raw = (data / row["path"]).read_bytes()
                self.assertEqual(meta["total_bytes"], len(raw))
                self.assertEqual(row["sha256"], hashlib.sha256(raw).hexdigest())
            manifest.write_text("{}")
            with self.assertRaises(ValueError):
                guide.attach(root, {})


if __name__ == "__main__":
    unittest.main()
