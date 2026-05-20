# Bundled reference data

## Mexican administrative boundaries (geometry)

| File | Source | Scale | License |
|---|---|---|---|
| `mx-admin0.geojson` | [Natural Earth — 10m Admin 0 (countries)](https://www.naturalearthdata.com/downloads/10m-cultural-vectors/10m-admin-0-countries/) | 1:10,000,000 | Public domain (CC0) — see <https://www.naturalearthdata.com/about/terms-of-use/> |
| `mx-admin1.geojson` | [Natural Earth — 10m Admin 1 (states / provinces)](https://www.naturalearthdata.com/downloads/10m-cultural-vectors/10m-admin-1-states-provinces/) | 1:10,000,000 | Public domain (CC0) |

Both files were filtered from the global Natural Earth GeoJSON to the Mexican
features only (`adm0_a3 == "MEX"`), stripped of unused properties, and
committed verbatim. No simplification beyond Natural Earth's native 1:10m
generalization. Used by the `app migrate distribution` ETL to attach geometry
properties (`geometryGeojson`, `centroid`, `bbox_*`) to the ISO 3166 `:Area`
nodes (DES-002 Distribution concern).

Notes on the source:
- Natural Earth labels Mexico City with the **legacy** ISO code `MX-DIF`;
  the ETL normalizes it to the modern `MX-CMX` (post-2016 renaming) at load.
- One stray feature with ISO code `MX-X01~` is junk in the source and is
  skipped (same discipline as the `"M"` token in `_specie.Distribution`).
