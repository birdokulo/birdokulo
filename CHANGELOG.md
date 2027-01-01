# Changelog

What changed from release to release – newest first. A release (`.github/workflows/release.yml`) takes its notes from
its section here: a heading `## [x.y.z] – YYYY-MM-DD` with the version the code has (`scripts/release-version.py`).
Changes collect under `## [Unreleased]` until the release renames it. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), with the project's own parts; the page
[birdokulo.dev/changelog.html](https://birdokulo.dev/changelog.html) is made from this file.

How a section is written: a sentence or two on what the release brings, then the changes by part (`Map engine:`,
`Geocoder:`, `Map preparation:`, `Release:` …), breaking changes marked **Breaking** with what to do. Since 0.3.1
every section has a part **`For hosts:`** – what an app that embeds the map, or a server's operator, sees change even
where no interface breaks: a new option and its default, a default that changes (announced a minor release ahead,
[stability](https://birdokulo.dev/stability.html#rules-before-10)), behaviour that differs, data to rebuild. `Nothing changes for hosts.`
where nothing does. `scripts/release-version.py` refuses a release whose section lacks it.

## [Unreleased]

## [0.6.0] – 2027-01-01

A server that minds signals from the moment it is ready, and the kit of kernoid 0.13.3.

For hosts:

- **A server told to stop right after it said that it is ready** stops in order; before, SIGTERM or Ctrl-C in that moment ended it
  at once. SIGHUP in that moment loads the data again; before, it ended the server. Nothing to do.

Crates:

- `birdokulo_api::serve` listens for SIGTERM, Ctrl-C and SIGHUP before it calls `ready`, and returns an error where the
  system refuses that.
- **Breaking** for programs that build on `birdokulo_api::WEB_APP`: its type is that of `kernoid-embed` 0.13. Name
  `kernoid-embed = "0.13.3"` in `Cargo.toml`; nothing in the code changes.
- They need the kit of kernoid 0.13.3 (`kernoid-codec`, `kernoid-embed`, `kernoid-runtime`), the web app `@kernoid/sdk` 0.13.3.
- js-yaml 4.3.3 for [GHSA-2xrw-5p2q-h55j](https://github.com/advisories/GHSA-2xrw-5p2q-h55j): only a tool of the web app's
  build has it, nothing that is given out.

## [0.5.0] – 2026-12-28

The licences of everything others made come along with each program, package and image, and kernoid's kit takes the place
of a dozen packages from outside.

For hosts:

- **The licences of what others made** are in every program: `birdokulo licenses` and `birdokulo-map-prep licenses` print
  them, the archives have them as `licenses.txt`, the images in `/usr/share/doc/<program>/licenses.txt` (before:
  `THIRD_PARTY_LICENSES.txt`), the web app at `/licenses.txt`. An app built with the Flutter package shows those of the map
  engine in Flutter's own list (`showLicensePage`) without doing anything. The release's files keep their names.
- **Tiles are compressed by other code** (deflate as before): a set built again has other bytes, about the same size and the
  same content. The format stays 8; engines read old and new sets alike.
- **The web app is answered with an `ETag`**, so a browser that has it is told so (304); a file under `/assets/` that is not
  there is 404, no longer the page.
- Routes, answers and commands stay as they are, but for the new `licenses`. Help and error messages of the command line are worded differently.
- **The API's description is MIT** (`api/openapi.json`, `info.license`): every client may generate code from it.

Crates:

- **Breaking** for programs that build on the crate: **`birdokulo-http` is now `birdokulo-api`**, as the HTTP interface
  is called in every falkOSS project. Name `birdokulo-api` in `Cargo.toml` and `birdokulo_api` in the code; nothing in
  it changed. The published versions of `birdokulo-http` stay on crates.io.
- **The crates name open ranges** of what they depend on (`"1.0.228"`, not `"=1.0.228"`), so that other programs can
  build them in. The programs are built with the versions of `Cargo.lock`, as before.
- They need the kit of kernoid 0.12. `birdokulo_api::WEB_APP` has the files of the web app (`kernoid_embed::Folder`).
- The command line and its errors are `kernoid-runtime`'s, no longer clap's and anyhow's: the same commands, options,
  defaults and exit codes.
- `birdokulo-map-format` has `triangulate`: polygons with holes into triangles, by the method of
  [earcut](https://github.com/mapbox/earcut). The engine and the map preparation use it in place of `earcutr`; tiles and
  pictures stay the same. `pollster` gave way to a few lines of the engine's own.
- **Breaking** for programs that build on the crate: `birdokulo-sources` reads `.osm.pbf` files itself
  (`birdokulo_sources::pbf`), so `OsmError` holds a `pbf::Error` in place of `osmpbf`'s.
- `birdokulo-map-format` is **MIT AND ISC**: `triangulate` follows earcut, which is ISC. Its notice is in the crate and
  in the `THIRD_PARTY_LICENSES` of what is built with it; keep it in programs that build on the crate.

Geocoder and map preparation:

- Reading an OpenStreetMap extract takes about a third less time; what is made from it stays the same, byte for byte.
- zlib, deflate and CRC-32 are `kernoid-codec`'s, no longer `miniz_oxide`'s and `flate2`'s – for tiles, PNG, `.osm.pbf` and
  the ZIP files of LoD2 models. Measured with a synthetic town of 196,000 buildings on an M1 Max: tiles 0.7 % smaller, PNG
  0.7 % larger; building the tiles takes 6 % longer, unpacking a tile 14 % (in a browser's WebAssembly 34 %: 1.0 ms instead
  of 0.7 ms for one of 170 KB).

Fixed:

- `birdokulo-map-prep build` stops with an error that names the file, and exit code 1, when an OpenStreetMap extract is
  cut off or a block of it cannot be read. It used to leave such blocks out and build a map with holes.

Documentation:

- **The text of the documentation is CC BY 4.0**, free to move into other texts.
- The changelog is `CHANGELOG.md` in the repository's root; its page stays
  [birdokulo.dev/changelog.html](https://birdokulo.dev/changelog.html).

Release:

- A release before 1.0 is marked as a pre-release on GitHub. It stops before anything is published if crates.io does not
  know a crate, or if nobody is named to approve it.
- The advisories for the locked dependencies are checked every day.
- Programs and libraries for macOS and iOS do not name the home directory of the Mac that built them.

## [0.4.1] – 2026-12-23

Kilometres on most motorways, and two known wrong answers put right.

For hosts:

- **Build the geo file again for the kilometres** (`birdokulo geo`): its layout stays 1, 0.4.0's files keep working, and
  0.4.0 reads a new one. Index files stay as they are.
- **A kilometre that does not exist or is not known gives no answer** (`A7 km 500` – the count jumps from 367 to 524),
  where the search went on and found an address that only looked alike.
- **The geo file's format does not change before 2027-04-01**, as the index's and the tiles'
  ([stability](https://birdokulo.dev/stability.html#how-long-the-file-formats-stay-valid)).

Geocoder:

- **Motorway kilometres where no marker stands:** measured along the road between markers up to 80 km apart and up to
  20 km beyond the last. 70 % of Germany's motorways have a kilometre, 41 % before; 99 % within 0.1 km where checked
  against markers left out ([spec § 7.4](https://birdokulo.dev/spec.html#74-the-geo-file)). Still `interpolated`.
- **"Rostok" is Rostock**, not a monument with that word in its name: a rare word one typing error from a town of 10,000
  addresses.
- **"Feldberg Schwarzwald" is the mountain**; "Feldberg (Schwarzwald)" and "Feldberg" stay the municipality.

## [0.4.0] – 2026-12-22

Any point in Germany says where it lies – postcode, municipality, county, state, protected areas –, whether a building
stands there or not; peaks, lakes, counties, postcodes, coordinates, crossings and motorway kilometres are found; one's
own objects are searched with the rest; thousands of questions go in one call.

For hosts:

- **Everything new needs a new file or a new build, nothing old does:** the areas come from a geo file (`birdokulo geo`,
  `--geo`; [building the data](https://birdokulo.dev/build-data.html#the-geo-file)) beside the index; index files of 0.2.1 to 0.3.1 stay valid
  (layout 3). Without `--geo` answers stay as they were – but for coordinates typed into the search (next point).
- **New values of `quality`:** `area`, `crossing` and `kilometre` (only with a geo file) and `point`: a coordinate as
  query of `/api/v1/search` was answered with nothing, now with that point and the addresses nearest to it. A client
  that switches over `quality` needs a default.
- **With a geo file, a reverse search never comes back empty inside Germany:** with no address within the radius,
  `/api/v1/reverse`, Photon's `/reverse` and Nominatim's `/nominatim/reverse` answer with the area the point lies in
  (quality `area`, `distance` 0). A client that read "empty" as "no address here" checks the quality.
- **New fields** in every result: `county`, `county_key`, `postcode_from_area`, `bbox`, `properties`; `geo` and
  `objects` in `/api/v1/data`; `county` in Photon's and Nominatim's forms, `extent` in Photon's.
- **The command line's `search` and `reverse`** print the same fields as the API.
- **Nature in the index:** build the OpenStreetMap part again with this version to find peaks, lakes, islands and woods.

Geocoder:

- **`GET /api/v1/locate`** and `birdokulo locate`: areas, nearest address, street and objects of a point;
  `include=areas` is the quick question ([spec § 5.8](https://birdokulo.dev/spec.html#58-what-lies-at-a-point)).
- **The building's address:** with a geo file built with `--buildings`, a point in a building gets that building's
  address, not the nearest one.
- **`POST /api/v1/batch`** and `birdokulo batch`: up to 10,000 texts and points in one call.
- **Queries that are no address:** coordinates (decimal, degrees, UTM), crossings, motorway kilometres, counties, states,
  postcodes, national parks ([spec § 5.9](https://birdokulo.dev/spec.html#59-queries-that-are-no-address)).
- **Nature:** peaks, waters, islands, woods and named spots among the named places
  ([spec § 5.6](https://birdokulo.dev/spec.html#56-named-places)).
- **Missing postcodes** of houses and named places come from the postcode areas, marked `postcode_from_area`.
- **Objects of one's own** from GeoJSON, `--objects` ([spec § 7.5](https://birdokulo.dev/spec.html#75-objects-of-ones-own)).

SDKs and web app:

- `locate` and `batch` in `@birdokulo/sdk` and `birdokulo_sdk`, with the new fields and qualities; the web app shows
  what lies at a point, and reads coordinates in every form the server does.

Fixed:

- **Street names that are also former names of many streets** ("Bahnhofstraße", the former name of 135) took 2.6 times the
  work with an index that holds former names (0.3.1); now 1.2 times. The answers are the same.

Quality:

- A test set with known answers, asked in CI ([quality](https://birdokulo.dev/quality.html)).

Data:

- **Berlin test data published:** [`testdata-berlin-2026-12`](https://github.com/birdokulo/birdokulo/releases/tag/testdata-berlin-2026-12)
  – index and 2D base map of Berlin under the ODbL 1.0, built with 0.3.1 ([building the data](https://birdokulo.dev/build-data.html#test-data-berlin)).

Release:

- **The same geo file on every platform:** macOS and Linux write the same bytes from the same extract.
- **One approval per release:** the job `approve` (environment `release`) waits once every build is done; crates.io,
  npm, the draft release, the container images and pub.dev follow it without approvals of their own. npm's staged
  version still goes public with a maintainer's 2FA on npmjs.com.

## [0.3.1] – 2026-12-18

Pins in 2D drawn again over buildings, a signal that the camera stands still, stations without the other points of
interest, a WASM module half the size, raster images in one's own themes, every German place answer with its state,
town typos beside a name, former street names – and monthly drafts of the map tiles.

For hosts:

- **Host layers are not depth-tested in 2D** (fix): in 2D (`set_2d`), with flat footprints and with the terrain off,
  points, lines, polygons and rasters are drawn over the ground and the building footprints again, whatever their
  style's `depth_test` says. From 0.2.6 to 0.3.0 they were tested there too, so pins over a footprint were hidden or
  cut at high zoom. In 3D nothing changes.
- **Whether the camera stands still:** `is_moving` (C ABI `birdokulo_map_is_moving`, WASM `is_moving`, TypeScript
  `isMoving()`, Flutter `MapEngine.isMoving`) is true while a flight or a fling moves the camera and false while
  only labels fade. `is_animating` is unchanged: still true while labels fade, so keep drawing while it is. Your own
  gestures are yours to know; the view revision counts every move.
- **Stations without the other points of interest:** label mask bit 32 (`LABELS_STATIONS`) shows railway stations
  and halts alone. A station shows where bit 8 or bit 32 is set, so your masks without 32 show what they showed
  before; for stations without points of interest set 32 and leave out 8. The default mask is now 63 (all; before 31,
  the same labels) – `set_label_mask` returns 63 where it returned 31.
- **Android zero-copy without the fixed Kotlin class:** `birdokulo_map_android_window_from_surface(env, surface)`
  and `birdokulo_map_android_release_window(window)` do what the JNI functions of `org.birdokulo.sdk.BirdokuloNative`
  do, as plain C functions: call them from your own JNI code with any class name (or through FFI with a `JNIEnv`)
  and pass the window to `birdokulo_map_new_for_surface` / `_set_surface` as kind 4. The JNI functions stay.
- **A WASM module half the size:** 3.4 MB instead of 6.5 MB (1.26 MB instead of 2.28 MB with gzip): without the
  names of its functions and with the label font stripped to what the engine reads. Labels look the same. The
  native libraries lose the 1.27 MB of the font too. Measurements in docs/map.md, "Size of the WASM module".
- **C ABI 1.6:** the functions above are new; a host written for 1.5 runs unchanged. The Flutter package
  now needs a library with 1.6.
- **Render time on a CPU, measured:** on lavapipe restricted to two CPUs (a Linux VM on Apple cores, Berlin from the
  base map of Germany) a metatile of four tiles took about 0.2–0.5 s at 256 px, 0.35–0.7 s at `@2x` – 50–120 ms per
  tile; the server peaked at 0.92 GB. `scripts/raster-bench.sh` measures a host of one's own; CI runs it on two CPUs
  of a GitHub runner (numbers OPEN until it runs). Details: Operation, "Raster images without a GPU".
- Styles given with `--style` are read once – restart the server to change one.
- **`meta.json` of a tile set** names the program and options it was built with: `"generator"` (`name`,
  `version`), `"built"` (UTC) and `"args"` (the effective options, file names without directories). Hosts that read
  `meta.json` need do nothing; the fields are for operators.
- **Beside each index file** `birdokulo index` writes `<index>.meta.json` (program, layout, options, the sources'
  dates, sizes, and what `birdokulo build` recorded in `<intermediate>.meta.json`). Move it with the index when you
  swap files; the server does not read it.
- **Index files:** the state of place answers and town typos work with existing index files of 0.3.0 – no rebuild.
  Former street names need the OpenStreetMap
  data built again (`birdokulo build` and `birdokulo index`); the index layout stays 3. A server of 0.3.0 reading
  such a file answers the former names as named places of category `old_name`.

For API users:

- New field `former_name` in every result of `/api/v1/search`, `/search/structured` and `/reverse`: the former
  street name the query used, else `null` (always `null` for `/reverse`). `state` and `country` are now set for place answers that had `null`
  before; ranking changes only for queries with a typing error in the place.

Map engine:

- **Depth test only in 3D** (see "For hosts"): one rule for points, clusters, lines, polygons, rasters and host
  labels; a headless test draws a point over a footprint in 2D.

Map preparation:

- **Raster images in one's own themes:** `serve --raster --style <file.json>` (or `<name>=<file.json>`, repeatable)
  draws raster tiles and `static` images with styles of one's own – the same JSON an app gives the engine's
  `add_style` – as `theme=<name>` next to cigno, korvo and amtlich. Each file is checked at start by the engine's
  style library (an `id`, `extends` a built-in theme or a style given before); an error stops the server.

Geocoder:

- **Every place answer in Germany has a state** a place whose addresses lie in several municipalities –
  OpenStreetMap gives addresses of neighbouring municipalities the postal place (`addr:city=Kassel`), or has streets
  of the city without a municipality key – lost its municipality key and with it `state` and `country` ("Kassel":
  `state: null`). It now has the `state` and `country` of the key with the most addresses, and `municipality_key`
  stays `null` where the keys differ. Germany (index of 0.3.0): place answers without a state for 842 place names,
  244 of 1,163 before, 2 now (Hallein and Riehen, across the border). `null` remains only where no address of a place
  has a key (docs: [API](https://birdokulo.dev/api.html)).
- **A typing error in the place beside a street or a name** "Kassl Rathaus" is the town hall of Kassel, no
  longer "Rathaus Kastl". Among answers whose place was typed with an error, those in a place less than a tenth the
  size of the biggest one at the same distance count the error twice (spec § 5.4). Germany (index of 0.3.0, new
  `scripts/measure.py towns`): the first answer in the place meant for 626 of 686 named places (0.3.0: 619);
  addresses (1,853 of 1,884) and streets (1,850 of 1,886) unchanged; the typo measurement of places alone unchanged
  (345, 301, 366 of 378); 4,584 queries without an error in the place give the same first answer as 0.3.0.
- **Former street names** "Trammplatz 2, Hannover" finds Platz der Menschenrechte 2 – OpenStreetMap's
  `old_name` on a street's ways, kept as a named place of category `old_name` in the intermediate format and the
  index (layout 3, unchanged). The answer is today's address with the new field `former_name`, 0.05 below the same
  address asked for by today's name (spec § 5.3).

Data:

- **Map tiles every month:** the workflow *Map data* runs on the 4th of each month into a draft release
  `map-YYYY-MM` that a maintainer publishes; a run finding the month's release stops before building. The notes and
  [building the data](https://birdokulo.dev/build-data.html#published-tile-sets) state that published tile sets are under the ODbL 1.0.
- **Build metadata** (above) in both preparation programs; the workflow *Data* attaches each index file's
  `.meta.json`.
- **Building the data** has a fixed, reproducible guide for the index (pinned release, exact commands, sources and
  their checksums, expected outputs), what a build records, the label language of Germany (local names such as
  "Cottbus - Chóśebuz" without `--lang`, German with `--lang de`), and the Berlin test data with
  `scripts/build-testdata.sh` (a box cut with osmium, the 2D base and one index, ODbL notice, `SHA256SUMS`).

Release:

- **"For hosts"** in every release's notes, checked by `scripts/release-version.py`; until 1.0 new visible behaviour
  of the map engine comes as an option first and becomes the default in a later minor release
  ([stability](https://birdokulo.dev/stability.html#rules-before-10)). How long tile format 8 and index layout 3 stay valid: not
  changed before 2027-04-01, a change announced a minor release ahead, the previous tile format served and built
  for 6 months after it ([stability](https://birdokulo.dev/stability.html#how-long-the-file-formats-stay-valid)); a rough plan to 1.0
  (OPEN: maintainer).

## [0.3.0] – 2026-12-17

The terminal map on the engine's camera and labels, host lines and polygons draped on the terrain, clusters on the
GPU, and the base map of Germany in under 3 GB on Linux – its tiles byte for byte those of 0.2.6.

Terminal interface:

- **The engine's camera:** the terminal map keeps the engine's `MapState` – its camera with cells as pixels (higher
  than wide by the cell aspect, the world wrapping round at 180°), its tile cache and its flights. Selecting a result
  flies the map there (eased, or out and in again where it is far) instead of jumping.
- **The engine places the names:** the same labels as the GPU map's, in cells; the frames came out the same. Names
  now keep clear of the markers, and count characters of ambiguous width as two cells where the terminal draws them
  so.

Map engine:

- **Pixels higher than wide:** `Camera::pixel_aspect` and `MapState::set_pixel_aspect`; screen coordinates count
  such pixels and the ground comes out undistorted. The GPU map keeps square pixels; its pictures are unchanged.
- **World wrap:** `Camera::wrap` and `MapState::set_wrap` – the centre goes round the world at 180°, flights take the
  shorter way across it.
- **Labels in cells:** `cell_labels::place` and `MapState::place_cell_labels` place the map's labels on a grid of
  character cells, GPU-free, without fading ([map](https://birdokulo.dev/map.html#labels-in-cells)).
- **Breaking (Rust API):** `Camera` has the fields `pixel_aspect` and `wrap`; `format::LabelView` is the same type
  as `format::Label`. The C ABI and WASM are unchanged.
- **Host lines and polygons draped on the terrain:** in 3D they are cut along the terrain's grid where the ground
  departs from a straight edge or a flat triangle by more than 2 m, so a long edge over a hill follows the ground
  instead of running through it; 2D is unchanged. See [Host layers](https://birdokulo.dev/map.html#host-layers), "Draped on the terrain".
- **Clusters on the GPU:** the points and clusters of a level a layer clusters at live in buffers of their own, the
  counts as glyphs, projected in the vertex shader as unclustered points since 0.2.6; only points with labels are
  still projected on the CPU (their labels collide with the map's there).
- **Host labels and the marker fade** in and out as the map's labels do (`set_label_fade`, the same duration and
  step); the first frame and jumps show them at once, so snapshots are unchanged. The C ABI stays 1.5.

Map preparation:

- **The base of Germany in under 3 GB on Linux:** `birdokulo-map-prep build` keeps the points of lines, areas and
  label lines in a temporary file in `--out` (`points.tmp`, 1.0 GB for Germany, removed at the end; a leftover one is
  removed by the next build) and reads them back by position, so only a 24-byte header per feature stays in memory.
  The node lists of member ways, joined lines and named lines and areas share buffers instead of one allocation per
  way; house numbers on ways are delta-coded in blocks, and a house number takes 16 bytes instead of 24; the batches
  of node ids reuse one buffer. Germany with buildings (`--buildings --building-bands 16 --water`): peak RSS 2.8 GB on
  Linux (3.2 GB with the nine neighbours' context); on macOS peak footprint 4.2 GB (0.2.6: 5.3 GB), with the nine neighbours' context 4.9 GB (0.2.6: 5.6 GB) –
  [map: memory of the preparation, 0.3.0](https://birdokulo.dev/map.html#memory-of-the-preparation-030-2026-12-16).
- The tiles are unchanged: byte for byte those of 0.2.6, with and without the neighbours' context.

Release:

- **Raster image:** the base of `birdokulo-map-prep`'s image is pulled from `mirror.gcr.io` (the same digest as on
  Docker Hub, which refused the runners' pulls when 0.2.6 was released – so 0.2.6 has no raster image); this release
  has one again.
- **Reference pictures:** the six views of the headless drawing check are checked in (`tests/fixtures/map/reference/`,
  from two CI runs that drew the same bytes); CI now compares each run with them instead of only drawing.
- CI checks the C ABI's software context on lavapipe (`BIRDOKULO_REQUIRE_SOFTWARE=1`): there a fallback adapter must
  be found, not skipped.

## [0.2.6] – 2026-12-16

The base map of Germany in under 6 GB, host layers hidden by hills, labels that fade, the map's state without
wgpu, and the terminal map asks the terminal for what it needs.

Terminal interface:

- **Cell aspect from the terminal:** without `--cell-aspect` the map takes the cell's height over its width from the
  terminal's cell size (`TIOCGWINSZ`, else `CSI 16 t`, else `CSI 14 t` divided by the cells); the cell size of
  `--look pixels` takes the last fallback too. A terminal that does not answer the cursor is asked nothing further.
- **Sixel through tmux:** `--pixels sixel` in a tmux that does not draw Sixel itself passes the image through tmux
  (`set -g allow-passthrough on`), placed at the pane's position.
- **Names:** the theme's halo behind them; street names follow curves where no straight segment holds them.
- **16 colours:** areas reduced to background, buildings, water and forest in colours of the 16.
- **Ambiguous width:** where the terminal draws `♣` two cells wide, the text look's patterns take `^ . %` for
  `♣ · ▒`, and a note says why borders break.
- **`a`:** the map's full attribution – every source with licence and link, the data's date.
- Alacritty and Windows Terminal, which do not answer XTVERSION, are named by their environment; the start message
  suggests sextants (`g`), `auto` keeps quadrants since their version is unknown.

- **The engine's tile cache:** decoded tiles stay in `birdokulo_map::TileCache` – the same cache and eviction as the
  GPU map's (64 MB, at most 4096 tiles, least recently used out first); frames are unchanged. Camera and names stay
  the terminal's own (**OPEN**, see [TUI](https://birdokulo.dev/tui.html)).

See [TUI](https://birdokulo.dev/tui.html); what was not tried in a terminal is marked **OPEN** there.

Map engine:

- **Host layers test depth in 3D:** hills hide points, lines, polygons and raster layers of the host behind them
  (and buildings more than 60 m in front of a point); a cluster's count goes with its disc, a host label is left out
  where its point is hidden. `"depth_test": false` in a layer's style draws it as before; 2D is unchanged. See
  [Host layers](https://birdokulo.dev/map.html#host-layers), "Depth".
- **Points projected on the GPU:** points of a layer that are not clustered at the current zoom live in buffers of
  their own and are projected in the vertex shader – 50 000 points cost about a third of the CPU time per frame they
  did (measured with the `layers` example; numbers in [Host layers](https://birdokulo.dev/map.html#host-layers)).
- **Labels fade** in and out across frames (200 ms by default, `set_label_fade`; 0: as before). Jumps and the
  first frame show labels at once, so snapshots and raster tiles are unchanged. C ABI **1.5**:
  `birdokulo_map_set_label_fade`, `_label_fade`; WASM, the TypeScript SDK (`labelFade`, `setLabelFade`) and the
  Flutter package (`setLabelFade`) have them too.
- The headless check in CI draws the 3D view in korvo and amtlich too (six views).
- **`MapState`: the map without wgpu.** Camera state and animations, tile selection, the tile cache (`TileCache`,
  generic over `CachedTile`) and label placement with fading moved out of `Map` into `MapState`, which builds without
  the feature `gpu`; `Map` owns one and adds only what draws. `Map`'s API, the C ABI (still 1.5) and WASM are
  unchanged; the snapshot views are byte-identical. See [Architecture](https://birdokulo.dev/map.html#architecture).
- The SwapChainPanel host program (Windows, XAML island) makes its C++/WinRT projection from the SDK's union
  metadata, which holds the XAML hosting classes – it did not compile before (OPEN until the next CI run).

Map preparation:

- **The base of Germany in 5.3 GB:** `build --buildings --building-bands 16 --water` peaks at 5.3 GB footprint,
  6.1 GB RSS (0.2.5: 7.6–8.5 GB, 8.5–8.8 GB); with the nine neighbours as `--context` 5.6 / 6.6 GB (9.2 / 9.3 GB) –
  so it should fit a machine with 8 GB (not tried on one: **OPEN**). Node ids, node positions and the points of
  lines, areas and label lines are kept delta-coded; lines are joined before the node pass; the extract is read in
  chunks of blocks, in the order of the file. See [build the data](https://birdokulo.dev/build-data.html#2d-base) and
  [map](https://birdokulo.dev/map.html#memory-of-the-preparation-026-2026-12-16).
- **Deterministic:** the same extract gives the same tiles, byte for byte (the line joining varied by a few hundred
  lines between runs before).
- `--strips` applies to every zoom level (it halved level by level, which made z11 and z12 the peak).

Geocoder:

- **Official data first, whatever the order of the files:** with OpenStreetMap given before the official house
  coordinates, an official address whose district OpenStreetMap lacked started a second street; Germany with Berlin,
  NRW and Hessen held 551,061 addresses twice. Every order of `--data` files now gives the same index file, byte for
  byte – rebuild indexes made with OpenStreetMap first.

Release:

- `release.yml` accepts an npm version already staged by an earlier run of the same tag.

## [0.2.5] – 2026-12-16

A map in the terminal, a map engine that builds without a GPU, and Thüringen's official data back.

Terminal interface:

- **A map beside the results:** `birdokulo tui --map <tiles>` draws birdokulo's own tiles on the CPU, in the themes
  cigno, korvo and amtlich (`--theme`, `t`), in true colour, 256 or 16 colours or none (`--color`). Results are
  marked on it and a selected one centred; Tab focuses it (arrows or `hjkl` move, `+`/`-` and the wheel zoom, drag
  moves), a click searches the addresses near that point, F4 hides it; in a window narrower than 100 columns it sits
  below the results (from 32 rows) or is hidden. The attribution of the tile set is shown below it. See
  [TUI](https://birdokulo.dev/tui.html).
- **Three looks** (`--look`, `v`):
  - *blocks*: everything into a raster of 2 × 4 dots per cell – areas, buildings, roads as wide as the theme makes
    them with their casings, dashed railways and paths – and each cell becomes the block character for its two
    colours: quadrants, sextants or octants (`--glyphs`, `g`). By default the finest the terminal draws itself,
    independent of its font, by its name and version (XTVERSION), and only where it draws them one cell wide.
  - *text*: a drawn map in characters – patterns on the areas (`~` water, `♣` forest, `▒` buildings) and
    box-drawing roads, double, heavy, light and dashed by class.
  - *pixels*: an image in the terminal's own pixels with smoothed edges, by the Kitty graphics protocol (also
    through tmux, by Unicode placeholders), iTerm2's inline images or Sixel (also in tmux) – found at start or named
    with `--pixels`; the cell size from the terminal (`TIOCGWINSZ`, else `CSI 16 t`). Cells and image go out as one
    synchronized update.
- Names as text over every look: point symbols before names (one cell wide characters, in the theme's symbol
  colours), street names slanted along their street, fewer names at low zoom.

Map engine:

- **`birdokulo-map`: feature `gpu`** (on by default). Without it (`default-features = false`) the crate builds without
  wgpu and keeps what needs no GPU: themes and styles, the camera's arithmetic, text and PNG – for hosts that draw on
  their own, first the terminal interface. Nothing changes for the C ABI (1.4), WASM and the SDKs.

Data:

- Thüringen's house coordinates (624,958 addresses, "© GDI-Th, CC BY 4.0 (Daten geändert)") and LoD2 buildings are
  back: the Geoportal Thüringen serves its downloads again (2026-12-14). Index and tiles built before keep working;
  a rebuild adds Thüringen.

Docs:

- The documentation lives at [birdokulo.dev](https://birdokulo.dev).
- Sources: official addresses in Europe (neighbours, the rest of the EU, the rest of Europe), and the data licences
  assessed against the ODbL for published index files, per state.
- Building the data: the base of Germany with all nine neighbours as context, measured; the size of Thüringen's LoD2.

## [0.2.4] – 2026-12-14

A misspelled place is the place, symbol colours in themes, Android hosts without the Flutter package, and the
neighbouring countries in the build guide.

Geocoder:

- A place typed with one typing error comes first again: "Potsdm" is Potsdam, not Potsdam Hauptbahnhof. With one
  error the exact order holds – a street typed exactly (0.75), the place (0.74, was 0.70), a named place (at most
  0.73), a street (0.70); a named place pays 0.05 for an error in its whole name and 0.15 for one in a word of a
  longer name. Germany, the 200 largest places misspelled twice each (378 queries, `scripts/measure.py typos`): the
  place first in free text 345 times (0.2.3: 4), with `complete=true` 301 (289), structured 366 (unchanged). Of 4,098
  other queries 7 changed their first answer (spec § 5.4). The index is unchanged – no rebuild needed.

Map engine (C ABI 1.4, unchanged):

- Themes set the colours of the point symbols (stations, points of interest): a new key `symbols` with `groups`
  (`all`, `transport`, `health`, …) and `icons` (one per symbol), each with `background` and `color` (a colour or zoom
  stops) and `halo`. What a style leaves out keeps the old colours, so existing styles draw as before.
  `Theme::symbol(icon, zoom)`.
- korvo: lighter, muted symbol colours with the symbol in the ground colour (the dark discs sank into the night
  ground); amtlich: muted symbol colours of our own choosing (basemap.de has no point symbols); cigno unchanged.
- Android: the JNI functions `windowFromSurface` and `releaseWindow` of `org.birdokulo.sdk.BirdokuloNative` are
  public, versioned with the C ABI: a host without `birdokulo_sdk` declares the class and turns a `Surface` into the
  `ANativeWindow` for kind 4 (`docs/map.md`, "Android without the Flutter package"). A host of this kind outside
  Flutter has not been run (OPEN).

Docs:

- Building the data: the nine neighbouring countries of Germany for `--context` with sizes, download, an optional
  band cut with osmium and the command (time and memory OPEN); `--lang de` for German labels explained.

## [0.2.3] – 2026-12-14

A server that stays small, the right stadium, maps without a copy on every Flutter platform, and a guide to building
the data yourself.

The project publishes no index files or tile sets for now: you build them from the sources, with the new guide
"Building the data" (`docs/build-data.md`) – exact sources, commands, time and memory. Ready index files will follow once
their licence is settled.

Geocoder:

- Typing errors are found by a walk that builds and keeps nothing (no cached automata). A server for Germany stays at
  0.39 GB after 100,000 to 300,000 queries with `--memory disk` (0.2.2: 0.86–1.1 GB) and at 1.27 GB with
  `--memory full` (0.2.2: 1.6–2.1 GB); answers are unchanged (0 of 3,217 test queries differ), search as you type
  is faster.
- Named places: a name together with its own place counts as a whole match ("Olympiastadion" gives the stadium in
  Berlin before the station); stadiums rank before stations; `railway:station_category` raises importance
  ("Hauptbahnhof" alone gives Berlin Hauptbahnhof); `landuse=recreation_ground` is read ("Tempelhofer Feld"); a
  relation and its own outer way are one place. Build the intermediate format and the index again to get these.
- Photon-shaped endpoints: `/status`, and Photon's wording for a missing `q` and a bad `bbox`.
- Nominatim-shaped endpoints: `/nominatim/status`, `limit` up to 50, `place_rank` in every format, Nominatim's
  message for `q` together with structured parameters.
- CI runs the index store's tests on Windows, including a new index file renamed over an open one.

Map engine (C ABI 1.4):

- Flutter without a copy: on iOS and macOS `MapView` draws into IOSurfaces that Flutter shows as a texture (macOS,
  1600 × 1200: 5.2–5.7 ms per frame instead of 11.3–11.5 ms); on Android into a `SurfaceProducer`'s surface through
  the package's new Kotlin plugin. Both fall back to RGBA; `zeroCopy: false` keeps it. C ABI:
  `birdokulo_map_new_for_iosurfaces`, `_set_iosurfaces`, `_present_iosurface`, and `birdokulo_map_set_surface`,
  which gives a surface map a new surface (or none) keeping its tiles and settings.
- Flutter: `MapView`'s view calls (`showView`, `showPlace`, `fitBounds`, orientation, terrain, labels) made before
  its engine exists are kept and applied when it is made – on Android, iOS and macOS the engine waits for the
  plugin's surface.
- The XCFramework's module map links IOSurface.
- Drawing without a GPU: `birdokulo_map_adapter_type` and `_context_adapter_type` say whether the adapter is a
  software rasteriser, `birdokulo_map_context_new_software` makes a context on one; WASM and TypeScript
  `adapterType()`, Flutter `MapEngine.adapterType`.
- On the web several maps share one WebGL 2 context (`WebContext.create_webgl()`, TypeScript `shareDevice` without
  WebGPU): 20 maps all draw instead of the browser dropping the oldest four, at about half the GPU memory. Maps of a
  context share one shadow map; a lost WebGL context is reported as a lost device.
- Styles: `color` and `casing` take stops by zoom; `"italic": true` slants labels.
- Theme **amtlich** redrawn after the colours of basemap.de's web vector map (`bm_web_col`) – sources in
  `docs/map.md`.
- `examples/hosts/`: a XAML SwapChainPanel host for Windows (OPEN: not yet compiled); the Linux GL and Android
  emulator jobs, which passed, may no longer fail unnoticed.

Map data:

- `birdokulo-map-prep` streams LoD2 documents: Germany's 3D add-on peaks at 1.8 GB instead of 16.8 GB, with the same
  output. `--buildings-bbox` now limits LoD2 models too.
- Less memory while reading the extract (Germany 7.3 GB instead of 8.8 GB); the Germany base peaks at 8.0–8.5 GB, or
  7.7 GB with `--building-bands 32` (0.2.2: 8.8 GB).
- Raster tiles are drawn as 2 × 2 metatiles, so labels across inner edges are whole.
- Linux programs of `birdokulo-map-prep` built against glibc (2.35 or newer) with raster images, and a container image
  `ghcr.io/birdokulo/birdokulo-map-prep` with Mesa lavapipe.
- Corrupted ZIP entries in LoD2 downloads are reported (size and CRC checked while streaming).
- The workflows *Data* and *Map data* run by hand only; Geofabrik's new address for Germany.

Breaking:

- The Flutter package needs a native library with C ABI 1.4; on iOS, macOS and Android it is now a plugin.

## [0.2.2] – 2026-12-13

A quarter of the memory, the right place for a name, and the map split into a base and a 3D add-on.

Geocoder:

- Index files are read on demand: everything but the houses stays in memory, a street's houses are read from the
  file when needed (positional reads, no `unsafe`), cached by the operating system. Germany: 287 MB after the start
  instead of 1.18 GB, 0.8–1.2 GB under load instead of 1.6–2.1 GB, start in about 0.4 s; answers are the same.
  `--memory disk|full` (default `disk`; `full` reads the file whole as before).
- A reload on SIGHUP no longer needs twice the index: Germany peaks at 660 MB instead of 2.44 GB. Replace an index
  file by renaming a new one over it, never by writing into it – the server keeps it open.
- Named places of the same name rank by prominence – category weight and importance from OpenStreetMap (Wikidata,
  Wikipedia, area): "Hauptbahnhof Leipzig" gives the station, "Fernsehturm" the one in Berlin.
- OpenStreetMap relations (multipolygon, site, public_transport) are read as named places, multipolygons also as
  addresses.
- Endpoints shaped like Nominatim's: `/nominatim/search` and `/nominatim/reverse` (json, jsonv2, geojson).
- The Photon-shaped endpoints use Photon's defaults (15 results; reverse 1 within 1 km), clamp limits, and answer
  errors as 400 `{"message"}`.
- Reverse geocoding in the terminal interface (type "lat, lon", or F3) and the web app ("nearby", "near me").
- A place's answer groups its streets without reading their houses; completing a named place's name no longer scans
  quadratically.
- `docs/data.md`: how far OpenStreetMap's address points lie from the official ones (16 million addresses: median
  4.0 m, 95 % within 10.4 m).

Map engine (C ABI 1.3):

- Split maps: a 2D base map and a 3D add-on (terrain, buildings) that the engine lays over it –
  `birdokulo_map_addon_*`, WASM `addon_*`, TypeScript `addAddon`/`removeAddon`, Flutter `addonArchivePaths`.
- `birdokulo_map_present_read` reads back the frame a surface map presented; Flutter `MapEngine.presentRead()`.
- Surface maps draw in 8-bit BGRA or RGBA where the surface offers it; a surface map without a context passes the
  host's display to wgpu (OpenGL/EGL on Linux and Android) and honours `WGPU_BACKEND`.
- The header declares its functions `extern "C"` for C++ hosts.
- `examples/hosts/`: host programs that embed the engine without an SDK and check a frame, for every surface kind
  but SwapChainPanel – macOS and the iOS simulator tested here; Linux (Wayland, Xlib, XCB), Windows (HWND,
  DirectComposition) and Android run in the new CI workflow *Map engine, hosts* without a GPU.

Map data:

- `--water`: the sea from osmdata.openstreetmap.de's water polygons, so Germany's own extract gets its sea.
- `--addon-of <base>` builds a 3D add-on for a base map; `meta.json` names its `"layer"` (`base`, `3d`, `full`);
  tile format 8 is unchanged.
- The preparation needs less memory: Germany's base map peaks at 8.8 GB instead of 13.9 GB (`--strips` builds a zoom
  level in strips).
- `serve --raster` is checked on Mesa lavapipe in CI, and built into the macOS and Windows programs (not the static
  Linux ones, which cannot load a GPU driver).
- The workflow *Map data* builds base and add-on, by hand only.

Project:

- The container image is attested again (Docker's credentials for the attestation; missing in 0.2.1).

Breaking:

- The Flutter package needs a native library with C ABI 1.3.
- The intermediate format has a twelfth column, `importance`; index files of 0.2.1 are read, but rank named places by
  category only – build them again.

## [0.2.1] – 2026-12-12

birdokulo can stand in for a hosted geocoder and map stack: reverse geocoding and named places, and a map engine
that draws an app's own data, embedded without an SDK.

Geocoder:

- Reverse geocoding: `GET /api/v1/reverse?lat=…&lon=…&limit=…&radius=…` and `birdokulo reverse --data … LAT LON` give
  the addresses nearest to a point, nearest first, each with its `distance` in metres (Germany: median 0.87 ms).
- Named places from OpenStreetMap – shops, sights, offices, stations (category set in spec § 5.6) – are found by name,
  with or without a place, with typing errors and as you type; results have quality `name`, `name` and `category`.
  Germany: 1.77 million, index file +17 %.
- Places rank right: a place typed in full comes before what it completes to ("Hamm" before Bochum's district
  Hamme), its own name before a district of that name. A start of the name gives the place first for 1,060 of 1,248
  starts of Germany's 200 largest places, instead of 243.
- A house number block (`7-9`) is machine-readable: `range` with `from`, `to` and `step`.
- Endpoints shaped like Photon's: `GET /api` and `GET /reverse` answer GeoJSON with Photon's property names; the
  differences are in `docs/api.md`.
- Data change without downtime: on SIGHUP (`systemctl reload`) `serve` loads its files again while the old data
  answers, then swaps; a failed load keeps the old data and says why. Both are in memory for a moment.
- `/api/v1/data` names each state's `kind` (`official` or `osm`); `docs/data.md` says per state what is delivered and
  why.
- Memory over a million mixed queries on 4 threads (Germany with named places): 1.6–1.9 GB, no growth.
- Both SDKs: `reverse()`; hits carry `range`, `name`, `category` and `distance`.

Map engine (C ABI 1.2):

- Host layers: an app's own points, lines and polygons with holes from flat arrays, drawn under buildings, under
  labels or over everything, in an order the app sets; styles per layer (colours by token, selection, widths by zoom,
  opacity, visibility, zoom range); clustering with count, expansion zoom and leaves; symbols (RGBA images or shapes);
  labels of host points in the label collision; hit testing at any pitch (`pick`); raster layers of XYZ tiles the
  app supplies; `layer_move_point` for a dragged point; `metres_per_pixel()`. 25,000 polygons and 50,000 clustered
  points draw in about 6 ms per frame on an M1 Max.
- Drawing into a surface the host owns (`birdokulo_map_new_for_surface`, `_present`): CAMetalLayer, NSView, UIView,
  ANativeWindow, HWND, Wayland, Xlib, XCB, SwapChainPanel, IDCompositionVisual – tested on macOS, the others compile
  (OPEN); the RGBA path stays.
- Several maps on one GPU device: `birdokulo_map_context_new`/`_new_in`; on the web `WebContext` and the TypeScript
  option `shareDevice` (WebGL 2 cannot share).
- Gestures and flights in the engine: `rotate_tilt_around`, inertia with `fling`, `ease_to` and
  `fit_bounds_animated` (eased or along a fly-to arc), `cancel_animation`, `is_animating`, `tick`; formulas in
  `docs/map.md`, "Gestures without an SDK".
- Cache and memory limits (`set_limits`), a memory report and `trim_memory(level)`; screenshots as PNG encoded in the
  engine.
- Dashed lines per line class; amtlich draws dashed boundaries and black-and-white railways. Labels hidden behind
  buildings and hills are left out when the map is tilted.
- The WASM module is a public interface of its own (`abi_version()`), and a release asset: `birdokulo_map_wasm_bg.wasm`,
  `birdokulo_map_wasm.js` and its types (`docs/map.md`, "Using the WASM module directly").
- `BirdokuloMap.xcframework.zip`: static libraries for iOS and macOS with header and module map.
- Native libraries for macOS x64, Android x64 and armv7, Windows arm64 too; every 64-bit Android library is checked
  for 16 KB pages.

Map data and serving:

- Road numbers (A 100, B 1) along motorways and federal roads.
- The sea as a water area from the coastline, for box-cut extracts; for Germany's own extract it is left out with a
  warning, as its coast is cut where it cannot be closed (OPEN: neighbouring extracts or water polygons).
- `--context <pbf>`: neighbouring extracts at low zoom levels; `--utilities` (power lines, pipelines) and
  `--overlay <geojson>:<class>` (e.g. parcels) as line classes of their own.
- `birdokulo-map-prep serve`: tile sets by format under `/v<format>/`, archives swapped by rename without downtime,
  ETags and `--max-age`; with the feature `raster`, PNG raster tiles and static images rendered by the engine.
- The preparation needs about 4 GB less memory (Germany without LoD2: 13.5 GB instead of 17.1 GB).

Project:

- An official container image, `ghcr.io/birdokulo/birdokulo:<version>` (amd64, arm64; static binary, non-root), its
  digest in the release notes (`docs/operation.md`).
- Build provenance attestations for every release asset and the image – `gh attestation verify`.
- Third-party licences of every compiled crate at each release and in the SDK packages.
- CI runs the documented systemd unit (start, health, search, reload, stop) and draws fixed views without a GPU
  (Mesa lavapipe).
- The workflow *Map data* builds Germany's 2D base map as a monthly release `map-YYYY-MM` in parts under 2 GiB – its
  first run is OPEN.

Breaking – data is built again for 0.2.1:

- Only index layout 3 is read: index files of 0.2.0 are built again with `birdokulo index`. The intermediate format
  has two new columns, `name` and `category`.
- Tiles written with `--utilities` or `--overlay` need 0.2.1; without them, tiles stay readable by 0.2.0.
- The Flutter package needs a native library with C ABI 1.2.

## [0.2.0] – 2026-12-12

The geocoder can replace a hosted one, and the map can be built into apps of others.

Geocoder:

- Search as you type: `complete=true` completes the start of a street or place, and after a house number the start
  of a postcode (spec § 5.5). The web app and the terminal interface use it.
- A structured search, `/api/v1/search/structured`: street, house number, postcode and place as fields.
- `lat`/`lon` rank the closer of equally good answers first – the Bismarckstraße near you –, `bbox` keeps answers
  inside a box.
- Results name the municipality's official key (`municipality_key`), the state (`DE-BE`) and the country (`DE`).
- `/api/v1/health` for a proxy or service manager, `/api/v1/data` with the version, the files, each source's date,
  attribution and addresses, and what the data covers per state.
- `serve --listen` (another address than 127.0.0.1), `--no-web` (the API alone), `--threads` (default: the
  processors, at most 4); it stops on SIGTERM too.
- Less memory: under 1.7 GB for Germany after some thousand queries, instead of 2.1 GB – why it grows at all is
  explained in spec § 9.
- The index file has layout 2, with the municipality key and the date of each source's data
  (`birdokulo index --date osm=YYYY-MM-DD`).
- Both SDKs' `Geocoder` follow: `complete`, a point and a box, `searchStructured`, `health()`, `data()`, the new
  fields.

Map:

- Project and unproject many points at once (logical pixels, at the ground's height; NaN behind the camera), with a
  view revision that grows with every change of the view – `viewchange` in the TypeScript SDK, `onViewChange` and
  `viewChanges` in Flutter.
- `fitBounds` (with padding, at any pitch and bearing) and a zoom range of one's own (0 to 22; default 2 to 19).
- A 2D mode – footprints, flat terrain, north up; the SDKs leave out turning and tilting.
- Errors as values – no adapter, limits too small, no device, device lost, frame: C ABI codes with
  `birdokulo_map_error`, `BirdokuloMapError` in WASM, `MapError` in the TypeScript SDK and in Flutter.
- C ABI 1.1 with `birdokulo_map_abi_version()`; the header is the public interface. Releases carry it beside the
  native libraries, and `SHA256SUMS` covers every asset (`docs/map.md`, "Using the C ABI directly").
- The attribution as data – every source with id, licence and link (`sources()` in every binding).
- `meta.json` from `birdokulo-map-prep` names the data's date and its sources as objects; the engine reads them
  (`dataDate`, `metaSources`). `birdokulo-map-prep build --lang de` labels with `name:de` where there is one.
- Styles may extend styles of one's own (`addStyle`) and name a light and dark pair (`setAppearance`); cigno and
  korvo are one.
- The TypeScript SDK runs under a strict Content Security Policy (`script-src 'self' 'wasm-unsafe-eval'`), with a
  test page checked in CI.

Project:

- `docs/operation.md`: listening for others behind a reverse proxy, a service unit, changing data, memory,
  logs. `docs/stability.md`: what is public, the rules before 1.0 (no backward compatibility yet), the release
  rhythm.
- Licences decided: what other apps embed – the map crates and both SDKs – is MIT, everything else
  AGPL-3.0-or-later.
- The data workflow writes the date of each source's data into its index file and the release notes.

Breaking – data is built again for 0.2:

- Only index layout 2 is read: index files of 0.1 (and `.falgis` files) are refused – run `birdokulo index` again.
  The intermediate format needs its `area` column.
- Only tile format 8 with the magic `BMT1`/`BMA1` is read: tile sets from before the rename (`FGT1`/`FGA1`) and
  `meta.json` files with sources as texts are prepared again with `birdokulo-map-prep`.
- Flutter: `MapView.onError` now gets a `MapError` for the map itself; tile errors moved to `onTileError`.
- `MapEngine.create` (Flutter) throws `MapError` and refuses a native library of another ABI major or an older minor.

## [0.1.2] – 2026-12-12

- `birdo` – Esperanto for bird – the short alias of `birdokulo`: `cargo install birdokulo` installs both.
- The SDKs search: `Geocoder` in `birdokulo_sdk` (Flutter) and `@birdokulo/sdk` (web), the client of a birdokulo
  geocoder – typed results, the server's message on errors. The examples use it.
- Ready-to-run programs at every release: `birdokulo` (with `birdo`) and `birdokulo-map-prep` for macOS arm64,
  Windows x64 and Linux x64/arm64 (static, musl), with `SHA256SUMS`; `cargo binstall` finds them.
- The Flutter example runs on iOS and Android too (safe area, settings via `--dart-define`); CI builds an Android APK
  and an iOS simulator app. The build hook links Android with the NDK's clang.
- `birdokulo-map-prep serve` builds on Windows.

## [0.1.1] – 2026-12-12

The SDKs, released: the map for Flutter and for the web.

- Flutter: `birdokulo_sdk` on pub.dev. Its build hook brings the map engine along – the native library from this
  release (macOS and iOS arm64, Android arm64, Windows x64, Linux x64 and arm64), checked by SHA-256; inside the
  repository it builds it with cargo.
- Web: `@birdokulo/sdk` on npm, with the WASM core beside its JavaScript and types.
- The release builds the native library for every platform and attaches it; CI builds it on every change of the map.

## [0.1.0] – 2026-12-12

The first release – early, not stable yet: geocoding from official house coordinates and OpenStreetMap, and a map of
its own, drawn on the GPU.

- Geocoding: `birdokulo build` (official house coordinates HK-DE, Shapefile, GML; OpenStreetMap extracts),
  `index`, `search`, `tui` (keyboard and mouse), `serve` (HTTP API under `/api/v1`, described in OpenAPI, and the web
  app). House numbers with blocks and lists, German spellings, results with their quality.
- The map: `birdokulo-map-prep` prepares, packs (`.bmap`) and serves tiles from OpenStreetMap, LoD2 buildings and
  terrain; `birdokulo-map` draws them with wgpu; themes cigno, korvo and amtlich.
- On crates.io: `birdokulo` and `birdokulo-map-prep` to install, the libraries they are built from. The Flutter package
  `birdokulo_sdk` and the TypeScript SDK `@birdokulo/sdk` are not published yet.
