# Reference data

Small, vendored datasets the pipeline reads at build time. They are checked in
so builds need no network and are reproducible.

## `europe-countries.geojson`

Country boundaries used to decide which country a coordinate is in
(`packages/rust/aetrain-normalize/src/country.rs`, which embeds this file with
`include_str!`).

| | |
|---|---|
| Source | Natural Earth, "Admin 0 - Countries", scale 1:10m |
| Version | `v5.1.2` (https://github.com/nvkelso/natural-earth-vector) |
| Input file | `geojson/ne_10m_admin_0_countries.geojson` |
| Licence | Public domain (https://www.naturalearthdata.com/about/terms-of-use/) |
| Codes | ISO 3166-1 alpha-2 from `ISO_A2_EH` (Kosovo is `XK`, Northern Cyprus is folded into `CY`) |
| Coverage | EU/EFTA, UK, IE, IS, Western Balkans, Kosovo, UA, MD, BY, RU, TR, CY, MT, GE, AM, AZ, microstates (56 features) |
| Size | about 650 KB |

Regenerate (stdlib Python, deterministic; downloads the pinned release when
`--input` is omitted):

```sh
curl -sSL -o /tmp/ne_10m_admin_0_countries.geojson \
  https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_10m_admin_0_countries.geojson
python3 -I tools/build-country-boundaries.py \
  --input /tmp/ne_10m_admin_0_countries.geojson \
  --output data/reference/europe-countries.geojson \
  --web-output apps/web/src/data/landmass.json
```

The web projection uses a coarser 0.045 degree tolerance and keeps each country’s largest polygon plus islands of at least 0.01 square degrees.

Processing (`tools/build-country-boundaries.py`): keep the listed countries;
clip every ring to the window lon -32..52, lat 26..72 (drops overseas
territories and the Asian bulk of Russia/Turkey); simplify with
Douglas-Peucker at 0.006 degrees (about 650 m) except rings smaller than
0.05 degrees (Vatican, Monaco), which are kept whole; drop rings under
0.0001 square degrees unless a country would be left empty; round to 3
decimals (5 for tiny rings). Output is one `MultiPolygon` feature per country
with `properties.cc`.

Accuracy: borders are accurate to roughly 1 km, which is why the pipeline
treats a point within 2 km of a polygon as that country (coasts) and keeps
the feed's country when the feed's country lies within 3 km of a point the
geometry puts across the border. Monaco and Liechtenstein use the containing polygon even near a border. This is a country-assignment aid, not a
survey-grade boundary.
