"""Refresh the compact sightseeing catalogue. Only factual identifiers and locations are stored."""

import json
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import urlencode

themes = {}
for row in Path("tools/journey-sights.txt").read_text().splitlines():
    theme, *titles = row.split("|")
    for title in titles:
        themes[title] = theme
output = Path("apps/web/src/journey/places.json")
results = (
    {p["qid"]: p for p in json.loads(output.read_text())}
    if "--enrich" in sys.argv
    else {}
)
if results:
    themes.clear()
for i in range(0, len(themes), 25):
    batch = list(themes)[i : i + 25]
    url = "https://en.wikipedia.org/w/api.php?" + urlencode(
        {
            "action": "query",
            "prop": "coordinates|pageprops|pageimages",
            "ppprop": "wikibase_item|disambiguation",
            "piprop": "name",
            "pilimit": 50,
            "colimit": 50,
            "redirects": 1,
            "format": "json",
            "formatversion": 2,
            "titles": "|".join(batch),
        }
    )
    data = subprocess.check_output(
        [
            "curl",
            "-fsSL",
            "--retry",
            "3",
            "--max-time",
            "50",
            "-A",
            "AetrainRailPlanner/0.1 (https://aetrain.pages.dev)",
            url,
        ]
    )
    query = json.loads(data)["query"]
    mapping = dict(themes)
    for change in query.get("normalized", []) + query.get("redirects", []):
        mapping[change["to"]] = mapping[change["from"]]
    for page in query["pages"]:
        props = page.get("pageprops", {})
        if (
            "disambiguation" in props
            or not page.get("coordinates")
            or not props.get("wikibase_item")
        ):
            print("Skipped", page["title"])
            continue
        coords = page["coordinates"][0]
        results[props["wikibase_item"]] = {
            "title": page["title"],
            "theme": mapping[page["title"]],
            "lat": round(coords["lat"], 5),
            "lon": round(coords["lon"], 5),
            "page": page["pageid"],
            "image": page.get("pageimage", ""),
            "qid": props["wikibase_item"],
        }
    print(len(results), flush=True)
    time.sleep(1)
# Count Wikipedia editions only. Sister projects have separate site identifiers.
special = {
    "abstractwiki",
    "commonswiki",
    "incubatorwiki",
    "mediawikiwiki",
    "metawiki",
    "sourceswiki",
    "specieswiki",
    "wikidatawiki",
    "wikimaniawiki",
    "foundationwiki",
}
for i in range(0, len(results), 25):
    ids = list(results)[i : i + 25]
    url = "https://www.wikidata.org/w/api.php?" + urlencode(
        {
            "action": "wbgetentities",
            "ids": "|".join(ids),
            "props": "sitelinks",
            "format": "json",
        }
    )
    entities = json.loads(
        subprocess.check_output(
            [
                "curl",
                "-fsSL",
                "--retry",
                "3",
                "--max-time",
                "50",
                "-A",
                "AetrainRailPlanner/0.1 (https://aetrain.pages.dev)",
                url,
            ]
        )
    )["entities"]
    for qid, entity in entities.items():
        links = entity["sitelinks"]
        results[qid]["editions"] = sum(
            k.endswith("wiki") and k not in special for k in links
        )
        results[qid]["commons"] = links.get("commonswiki", {}).get("title", "")
    print("Enriched", i + len(ids), flush=True)
    time.sleep(1)
output.write_text(
    json.dumps(list(results.values()), ensure_ascii=False, indent=2) + "\n"
)
