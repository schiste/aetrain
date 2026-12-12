"""Audit actual service masks in the current European timetable preview."""

import datetime
import json
from pathlib import Path

public = Path("data/build/europe-preview/public")
version = json.loads((public / "datasets/current.json").read_bytes())["dataset_version"]
root = public / "departures" / version
index = json.loads((root / "index.json").read_bytes())
start = datetime.date.fromisoformat(index["start"])
days = {}
for name in index["files"]:
    shard = json.loads((root / name).read_bytes())
    active = days.setdefault(name.rsplit("-", 1)[0], set())
    for mask in set(shard["services"]):
        active.update(i for i, bit in enumerate(mask) if bit == "1")
for feed, dates in sorted(days.items()):
    print(
        feed,
        start + datetime.timedelta(days=max(dates)) if dates else "empty",
        len(dates),
    )
