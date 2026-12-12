# Test data

`musterstadt.csv` is **synthetic**: invented places, postcodes and coordinates in the intermediate format
(spec § 7.2), made for the tests. It is not real address data and says nothing about any real place.

`map/musterstadt.osm` is **synthetic** too: an invented town in OSM XML (a park, a forest, a lake, a river, roads, a
railway, buildings with heights, a place and a cafe) for the headless drawing check (`scripts/render-fixtures.sh`,
job `snapshot` in `map.yml`). `map/reference/` holds the pictures that check compares with, once they are checked in
(docs/map.md, "Headless drawing in CI").
