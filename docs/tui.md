---
title: Terminal
nav_order: 6.5
---

# The terminal interface and its map

**Status: planned, not implemented** (specification draft, 2026-12-14). Today `birdokulo tui` searches as you type,
shows the addresses near a point and near a result, with keyboard and mouse – but no map. This page specifies the
map it is to get: drawn from birdokulo's own tiles straight into the terminal's character cells, on the CPU, so it
works in any terminal and over SSH on a server without a GPU. Nothing here is built yet; where a choice is still
open it says **OPEN**.

The idea comes from [drawland](https://github.com/piLeoni/drawland) (MIT), whose `drawland term` draws maps from
OpenStreetMap in Braille dots, block characters and text cells. birdokulo takes the idea, not the code: its map
comes from its own tiles and index, offline, with its own themes.

## Goals

- **A map beside the search:** results, the point searched and the addresses near it shown where they are; moving
  and zooming with keyboard and mouse; a click on the map searches backwards from that point
  ([spec § 5.7](spec.md#57-reverse-geocoding)).
- **Offline:** the tiles of [the map](map.md) from a local archive (`.bmap`) or tile directory, the addresses from
  the index – no connection anywhere, as for the rest of birdokulo.
- **Any terminal:** only characters and colours (no graphics protocol); true colour where the terminal has it,
  256 or 16 colours or none where it has not. No GPU, no `wgpu` in the TUI.
- **The same look:** the colours of the built-in themes (cigno, korvo, amtlich) and of style files
  ([styles and themes](map.md#styles-and-themes)).
- **Idle when idle:** drawn when something changes, no animation loop, no CPU while nobody types.

Not goals: 3D, terrain, buildings in height, rotation and tilt – the terminal map is flat, north up.

## Licence and place

The terminal map is part of `birdokulo-tui` and, like it, **AGPL-3.0-or-later** (decided 2026-12-14: the TUI is not
meant for embedding in other products). It is a module of that crate (`map/`), not a crate of its own; the part
that turns tiles into cells has no I/O and no terminal in it, so it can be tested alone and split out later should
something else need it.

`birdokulo-tui` keeps going through `birdokulo-service` for every search. Tiles are not addresses: reading them is
the TUI's own business, through `birdokulo-map-format` (`TileView`, `Tile::decode`, `Archive`).

**Themes without the GPU:** the parser of styles and themes lives in `birdokulo-map` (`theme.rs`, `style.rs`), a
crate that depends on `wgpu`. Before the TUI can read themes, that parser moves to a crate without the GPU –
`birdokulo-map-format`, or a feature of `birdokulo-map` that leaves `wgpu` out (**OPEN**, decided when it is built).
The engine and the TUI then read the same style files with the same checks.

## Data

| Option | What |
|---|---|
| `--data <index>` | the addresses, as today |
| `--map <file or directory>` | a tile archive (`.bmap`) or a tile directory (`z/x/y.bmt` and `meta.json`) |

Without `--map` the TUI is what it is today, without a map. An archive is read at positions, a directory entry and
a tile at a time, like the tile server does (`Archive::from_start`, `lookup`, `add_directory`); `meta.json` gives
the bounds (no tiles are looked for outside), the highest zoom (above it the highest tiles are overzoomed, as in the
engine), the data's date and sources and the attribution.

A tile server as source (`--map https://…`) would be the TUI's first network connection: **OPEN** whether it comes,
and then only to an address the user gives.

## Drawing

### Cells and dots

The map is a grid of the terminal's cells. Each cell is drawn one of three ways:

| Cell | Resolution | Used for |
|---|---|---|
| upper half block `▀` with foreground and background colour | 1 × 2 per cell | areas (fills) |
| Braille pattern `U+2800…U+28FF`, one foreground colour on the area's colour as background | 2 × 4 dots per cell | lines |
| a character of a name, in the label colour | one character per cell | labels, symbols |

A cell has one foreground and one background colour, so the layers are merged per cell, in this order:

1. **Areas:** the background colour, then the fill classes in their order (land use first, water last, as the
   engine draws them). Each fill triangle is rasterised to the 1 × 2 grid by the centre of each half cell.
2. **Lines** over the areas: a cell crossed by a line becomes a Braille cell; its background is the colour of the
   area that covers most of it, its foreground the colour of the line class drawn last in it. Lines are drawn from
   their centre line – a line vertex is stored twice, extruded to either side (see the
   [tile format](map.md#tile-format-bmt-version-8)), so the centre is the middle of each pair – with Bresenham's
   algorithm on the dot grid. Where a road is wider than a cell at the current zoom it is drawn as an area of its
   own colour in half blocks instead (threshold by class and zoom: **OPEN**, set from the style's widths).
3. **Buildings** (only in z14 tiles, so from zoom 14 on) as footprints in their class colour, flat, after the areas and
   before the lines.
4. **Labels and symbols** last, as text (below).

A terminal cell is about twice as high as it is wide. The projection counts with a cell aspect of 1 : 2 by default;
`--cell-aspect` changes it; reading the cell size from the terminal (`CSI 16 t`) where it answers: **OPEN**.

### Labels

Names are text in cells, never drawn as dots. Point labels (places, stations, points of interest, house numbers,
water and area names) are placed by class first, then by rank (population for places), as in the engine; a label
takes the cells it covers plus one cell of space each side, and a label that would touch a placed one is left out.
The cells of a name keep the area's background (the theme's halo is not drawn: **OPEN** whether a halo colour as
background reads better). Street names are written along streets where a segment runs within ±20° of horizontal and
is long enough for the whole name; slanted and curved names are left out (**OPEN**: diagonal names a character per
row). House numbers from zoom 17 on (a proposal: **OPEN**).

Point symbols (station, school, hospital, …, the icon byte of a label) are one character each, only characters of
single width – no emoji, whose width terminals disagree on. The table of characters: **OPEN**.

### Colours

| Terminal | Colours |
|---|---|
| `COLORTERM` is `truecolor` or `24bit` | the theme's colours as they are |
| otherwise, 256 colours | the nearest of the 6 × 6 × 6 cube and the 24 greys |
| 16 colours | the nearest of the 16, areas reduced to background, water and forest (**OPEN**: which classes keep a colour) |
| `NO_COLOR` set, or `--color none` | no colours: areas left empty, lines in Braille, names as text |

`--color true|256|16|none` overrides the guess.

### Zoom and tiles

The view is a centre and a zoom level in steps of ½; the tile level is the zoom rounded down, at most the highest of
the set. Decoded tiles stay in a cache of a fixed size (**OPEN**: how much; the order of 20 MB), least recently used
out first. A frame is drawn only after a change (a key, the mouse, a resize, a search result). Target: a frame of a
200 × 60 terminal at zoom 14 in under 50 ms on the reference machine of the [measurements](map.md#measurements)
(**a target, not measured**).

## Interaction

The window is split: search and results on the left (today's interface), the map on the right. Below a width the
map is hidden (**OPEN**: about 100 columns).

| Key or mouse | Does |
|---|---|
| Tab | moves the focus between search and map |
| arrows, `h j k l` (map focused) | move the map by a quarter of its size |
| `+` / `-`, the wheel over the map | zoom in or out by ½ |
| drag on the map | moves it |
| click on the map | reverse geocoding at that point; the addresses near it fill the list |
| selecting a result | centres the map on it and marks it in the theme's search-marker colour |
| `t` | the next theme |
| `n` | names on or off |
| `m` | the map on or off |
| F2, F3, Esc | as today: the mouse, nearby, quit |

All results in the list are marked on the map, the selected one stronger. The line below the map shows the zoom, the
centre and the attribution.

## Attribution

The map's sources are named on screen whenever the map is: `© OpenStreetMap contributors, ODbL 1.0` and the further
sources of the set's `meta.json` ([attribution](map.md#attribution-and-metajson)), shortened to the width with the
full text on a key (**OPEN**: which key).

## Tests

The part that turns tiles into cells is tested without a terminal: synthetic tiles in, a grid of cells (character,
foreground, background) out, compared to text snapshots; the interface with ratatui's test backend, as now.

## Later

- **Pixels where the terminal shows images** (Kitty graphics protocol, iTerm2, Sixel): the map drawn by the engine
  without a window (`birdokulo-map`'s offscreen frame), names still as text over it. Needs a GPU or a software
  rasteriser ([when the GPU cannot draw](map.md#when-the-gpu-cannot-draw)) and brings `wgpu` in, so behind a cargo
  feature; the cell map stays the fallback.
- **The map on the command line:** a view written once to standard output as text with colour codes
  (`birdokulo map --lat … --lon … --zoom … -o -`), from the same module.
- **Box drawing** for roads (`─ │ ┼`) as another look, joined where roads cross.

## OPEN

- Where the style parser goes so the TUI can read themes without `wgpu`.
- Threshold for drawing roads as areas; characters for point symbols; colours in 16-colour terminals.
- Halo or no halo behind names; slanted street names.
- Cell size from the terminal; width below which the map is hidden; size of the tile cache.
- A tile server as source.
