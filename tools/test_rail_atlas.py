"""Small offline regression fixture for the station-based railway filter."""

import json
import runpy
import tempfile
import unittest
from pathlib import Path

atlas = runpy.run_path(str(Path(__file__).with_name("rail-atlas.py")))


class RailAtlasTest(unittest.TestCase):
    def test_station_corridor(self):
        ways = [
            [(0, 0), (0.01, 0.01), (0.02, 0)],
            [(0.02, 0), (0.04, 0)],
            [(0.04, 0), (0.05, 0.01), (0.06, 0)],
            [(0.02, 0), (0.03, -0.02), (0.04, -0.03)],
            [(1, 1), (2, 1), (1, 2), (1, 1)],
        ]
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "tracks"
            source.write_text(
                "".join(
                    json.dumps({"coordinates": w}, separators=(",", ":")) + "\n"
                    for w in ways + [ways[0]]
                )
            )
            keep, _ = atlas["railway_components"](source, [("A", 0, 0), ("B", 0.06, 0)])
            self.assertEqual(keep, {0, 1, 2})
            self.assertEqual(atlas["simplify"](ways[1], 0), "")
            self.assertTrue(atlas["simplify"](ways[0], 130))


if __name__ == "__main__":
    unittest.main()
