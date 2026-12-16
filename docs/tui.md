---
title: Terminal
nav_order: 6.5
---

# The terminal interface and its map

**Status: released with 0.2.5** (specified 2026-12-14, built 2026-12-16; additions for 0.2.6 and 0.3.0 marked so). `birdokulo tui` searches
as you type and shows the addresses near a point and near a result; with `--map` a map sits beside the results,
drawn from birdokulo's own tiles straight into the terminal's character cells, on the CPU, so it works in any
terminal and over SSH on a server without a GPU. Where a choice is still open it says **OPEN**; "Later" lists what
is not built.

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
- **Idle when idle:** drawn when something changes, no CPU while nobody types; frames follow one another only while
  the map flies to a selected result (0.3.0).

Not goals: 3D, terrain, buildings in height, rotation and tilt – the terminal map is flat, north up.

## Licence and place

The terminal map is part of `birdokulo-tui` and, like it, **AGPL-3.0-or-later** (decided 2026-12-14: the TUI is not
meant for embedding in other products). It is a module of that crate (`map/`), not a crate of its own; the part
that turns tiles into cells has no I/O and no terminal in it, so it can be tested alone and split out later should
something else need it.

`birdokulo-tui` keeps going through `birdokulo-service` for every search. Tiles are not addresses: reading them is
the TUI's own business, through `birdokulo-map-format` (`TileView`, `Tile::decode`, `Archive`).

**Themes without the GPU** (decided 2026-12-16): `birdokulo-map` has a cargo feature `gpu`, on by default, that holds
the renderer and `wgpu`. The TUI uses the crate without it and reads the same themes and styles with the same checks
([map](map.md#architecture)). Since 0.2.6 the engine's camera state, tile cache and label placement live in
`MapState`, which needs no GPU either; the TUI keeps its decoded tiles in the engine's `TileCache`. Since 0.3.0 it
keeps a whole `MapState`: the engine's camera – with pixels higher than wide (`set_pixel_aspect`, the cell aspect)
and the world wrapping round at 180° (`set_wrap`), flat and north up (`set_2d`) – with its flights and its tile cache,
and the engine places the names in cells (`cell_labels`, [map](map.md#labels-in-cells)). The TUI keeps only what
draws: the raster, the characters and colours, the image.

## Data

| Option | What |
|---|---|
| `--data <index>` | the addresses, as today |
| `--map <file or directory>` | a tile archive (`.bmap`) or a tile directory (`z/x/y.bmt` and `meta.json`) |
| `--theme <id>` | the theme to start with: `cigno` (default), `korvo`, `amtlich` |
| `--color true\|256\|16\|none` | the colours (below); guessed when not given |
| `--glyphs auto\|quadrants\|sextants\|octants` | the block characters (below; default auto) |
| `--look blocks\|text\|pixels` | colour fields in block characters, patterns and box-drawing lines, or an image (below) |
| `--pixels auto\|kitty\|iterm2\|sixel` | how the image reaches the terminal (default: asked at start) |
| `--cell-aspect <n>` | how much higher a cell is than wide (default: from the terminal's cell size, else 2) |

```sh
birdokulo tui --data de.birdokulo --map de-base.bmap
```

Without `--map` the TUI is what it is today, without a map. An archive is read at positions, a directory entry and
a tile at a time, like the tile server does (`Archive::from_start`, `lookup`, `add_directory`); `meta.json` gives
the bounds (no tiles are looked for outside), the highest zoom (above it the highest tiles are overzoomed, as in the
engine), the data's date and sources and the attribution.

A tile server as source (`--map https://…`) would be the TUI's first network connection: **OPEN** whether it comes,
and then only to an address the user gives.

## Drawing

### Cells and dots

As in [drawland](https://github.com/piLeoni/drawland), the map is first drawn into a raster of **2 × 4 dots per
cell** and only then turned into characters. A dot counts as 4 logical pixels (a cell is 8 wide).

1. **Areas:** the background colour, then the fill classes in their order (land use first, water last, as the
   engine draws them), each triangle filled by the centre of each dot.
2. **Buildings** (only in z14 tiles, so from zoom 14 on) as footprints in their class colour, flat.
3. **Lines**, from their centre line (a line vertex is stored twice, extruded to either side – see the
   [tile format](map.md#tile-format-bmt-version-8) – so the centre is the middle of each pair), in class order, all
   casings first and then all lines, so crossings join as on the GPU map. A line as wide as the theme makes it at
   the zoom (with its casing at least 1.5 dots) is a band with round ends. A thinner one is one dot wide, mixed in by
   its width (a line of 1 pixel covers a quarter of a dot), in its colour or its casing's, whichever stands out more
   from what lies under it (a dot cannot show both: on a light map white roads with grey casings are drawn grey).
   Dashed lines (the theme's `dash`: railways, paths) are drawn in pieces, each segment of the tile starting with a
   dash; their casing stays solid, as on the GPU map.
4. **Each cell** then becomes one character with a foreground and a background colour: the background is the colour
   that covers most of its 8 dots; the foreground a line's colour if a line crosses the cell (so roads stay where
   three colours meet), else the next most common colour; each dot goes to the nearer of the two, and the pattern
   picks the block character:

| `--glyphs` | Characters | Resolution | Where they show |
|---|---|---|---|
| `quadrants` | `▘ ▝ ▀ ▖ ▌ ▞ ▛ …` | 2 × 2 | every font |
| `sextants` | `U+1FB00…U+1FB3B` (Unicode 13) | 2 × 3 | drawn by kitty (0.19), Ghostty, WezTerm, foot (1.7), iTerm2, Konsole, VTE (0.60), Rio, contour, Alacritty (0.13.2), Windows Terminal (1.25); elsewhere fonts with *Symbols for Legacy Computing* |
| `octants` | `U+1CD00…U+1CDE5` (Unicode 16) and the blocks Unicode has for the other patterns | 2 × 4, the full raster | drawn by kitty (0.40), Ghostty (1.1.1), foot (1.20), VTE (0.78), Rio |

   With fewer rows than the raster, a part is set where any of its dots is. `g` switches; the map's title names
   the set. Sextants and octants lie outside Unicode's Basic Multilingual Plane, and a terminal whose font lacks
   them may draw a fallback two cells wide, which breaks every line of the map. So at start the TUI writes one of
   each and asks where the cursor went (`CSI 6n`); what is not one cell wide, or gets no answer, is left out of `g`,
   and a map asked for in it starts in quadrants, saying so. A character one cell wide can still be drawn as an
   empty box where the font lacks it, which no answer shows; so `auto` (the default) takes only what the terminal
   draws itself, independent of its font: it asks the terminal's name and version (XTVERSION, `CSI > 0 q`) and
   takes the finest of the table that terminal draws (the versions in brackets; each terminal's source and
   changelog, checked 2026-12-16), quadrants where it does not say (tmux answers for itself; Alacritty and Windows
   Terminal do not answer). Answers crossterm does not read are read from the terminal directly, each question
   followed by one for the cursor, so reading never waits for an answer that does not come (Unix only); a terminal
   that does not answer the cursor at all is asked nothing further. Alacritty and Windows Terminal (0.2.6) are named
   by their environment instead – `ALACRITTY_WINDOW_ID` (which Alacritty sets for its shells on Unix, in its
   `alacritty_terminal/src/tty/unix`) and `WT_SESSION` –, not in tmux or screen, where a variable of the terminal
   outside may reach: their version is not in it, and a version older than the one that draws sextants itself takes
   them from the font, which may lack them; so `auto` keeps quadrants there and the start message suggests `g`.
   Whether a font lacks a character cannot be found out at all: a terminal reports where the cursor went, not what
   it drew, and no sequence asks it whether its font has a glyph. The table of characters is generated from the Unicode names (`scripts/block-glyphs.py`). Without
   colours (`--color none`) block characters show nothing, so areas stay empty and thin lines are Braille dots.
5. **Labels and symbols** last, as text (below), on the cell's background.

### The text look

`--look text` (or `v`) draws the map as characters instead, in the manner of drawland's text styles:

- **Areas** keep their colour as the cell's background, with a pattern on it in a darker shade (a lighter one on
  dark themes), tiled over the world so it stays in place while the map moves: water `~`, forest and parks `♣`,
  grass `,`, residential `·`, industrial `+`, pitches `#`, buildings `▒`. `♣`, `·` and `▒` are of ambiguous East
  Asian width (one cell in most terminals, two in those set to draw such characters as East Asian fonts do); at
  start the TUI writes `♣` and asks where the cursor went (`CSI 6n`), and where it is two cells wide the patterns
  take `^`, `.` and `%` instead and a note says so (0.2.6). The box-drawing lines are ambiguous too, as are the
  borders of every ratatui interface: such a terminal breaks those whatever the map does.
- **Lines** that run within 20° of level or upright are box drawing: a cell joins its neighbours north, east, south
  and west, and the highest-ranked line in it draws the cell – motorways and trunk roads double (`═ ║ ╬`),
  primary and secondary heavy (`━ ┃ ╋`), other roads, rivers and coasts light (`─ │ ┼`), paths dashed (`╌ ╎`),
  railways heavy dashed (`╍ ╏`), boundaries and the rest dotted (`┈ ┊`); dashes and dots are solid where they turn
  or meet. Lines that slant more are Braille dots. A line's colour is mixed in by its width, as in the block look.
- Names and markers as in the block look.

The characters are in the Basic Multilingual Plane; `♣` needs a font that has it (**OPEN** which lack it).

A terminal cell is about twice as high as it is wide. The projection takes the cell's height over its width from
the terminal's cell size (0.2.6) – from its size in pixels (`TIOCGWINSZ`), else asked (`CSI 16 t`, answered
`CSI 6 ; height ; width t`), else the text area's size in pixels asked (`CSI 14 t`, answered `CSI 4 ; height ;
width t`) divided by the cells –, within 1 to 4; where none says, 2. `--cell-aspect` sets it and asks nothing.
Reading the answers is tested on their text; **OPEN:** tried in a terminal without `TIOCGWINSZ` pixels. A cell
counts as 8 logical pixels wide, so a 256-pixel tile is 32 columns wide.

### Labels

Names are text in cells, never drawn as dots. Since 0.3.0 the engine places them (`birdokulo_map::cell_labels`, the
GPU map's labels – layers, classes, zoom levels, order – on a grid of cells, [map](map.md#labels-in-cells)); the TUI
writes them with their halo and symbols. They keep clear of the markers (0.3.0; before, a marker was drawn over a
name), and where the terminal draws characters of ambiguous East Asian width two cells wide, names count them so
(0.3.0). Nothing fades. Point labels (places, stations, points of interest, house numbers,
water and area names) are placed by class first, then by rank (population for places), as in the engine; a label
takes the cells it covers plus one cell of space each side – places and points below zoom 10 also a row above and
below and two cells each side, so the towns of a country do not crowd –, and a label that would touch a placed one is
left out.
The cells of a name get the theme's halo of its class over their background, at 70 % of the halo's opacity (0.2.6):
enough that a name reads over a road, a block edge or a pattern, little enough that the area under it still shows.
The same name within 3 rows and 16 columns of a placed one is left out (a district and its station, a street in two
tiles). Street names are written along the longest segment, once per tile, that is long enough for the whole name
and a cell each side: in a row where it runs within ±20° of level, else a character per column – a step down where
the street goes down; on streets steeper than a row per column a character per row, top to bottom. Where no straight
segment holds a name, it follows the street's curve (0.2.6): a character at each cell step along the line (the
larger of the steps across and down), centred on it, read left to right, each character in a cell next to the last
one's, never further left and, in the same column, never higher; a street that turns too sharply for that gets no
name. Names with wide characters stay level. Names and house numbers show from the zoom the theme and the tile give
them.

Point symbols (the icon of a label) are one character each, before the name, in the colour of the symbol's disc in
the theme: station `⇆`, halt and stop `◦`, school `✎`, hospital `✚`, pharmacy `℞`, town hall `⌂`, church `✝`,
other worship `❖`, museum `♜`, park `✿`, food `▪`, café `▫`, shop `⊡`, hotel `ℍ`, culture `♫`, attraction `✦`,
university `⚑`, sport `⊗`, police `✪` – all of neutral East Asian width (one cell in every terminal), no emoji.

### Colours

| Terminal | Colours |
|---|---|
| `COLORTERM` is `truecolor` or `24bit` | the theme's colours as they are |
| otherwise, 256 colours | the nearest of the 6 × 6 × 6 cube and the 24 greys |
| 16 colours | lines, names and markers the nearest of the 16 (as xterm shows them by default); areas reduced to four (0.2.6): the background white (black on dark themes), buildings light grey (dark grey), water cyan (blue), forests and parks green, every other area the background – its pattern stays in the text look |
| `NO_COLOR` set, or `--color none` | no colours: areas left empty, lines in Braille, names as text |

`--color true|256|16|none` overrides the guess.

### Zoom and tiles

The view is the engine's camera (0.3.0): a centre and a zoom level in steps of ½, a cell 8 logical pixels across and
the cell aspect times as high, the centre wrapping round at 180°; the tile level is the zoom rounded down, at most the
highest of the set. Decoded tiles stay in the engine's tile cache (`TileCache`, that of the map's `MapState`), at most
64 MB and 4096 tiles, least recently used out first; the tiles of the last two frames always stay. A frame is drawn
only after a change (a key, the mouse, a resize, a search result) or while the map flies to a selected result: the
engine's flight (`ease_to` with a duration from the distance – eased, or out and in again along the fly-to arc where
the result is far), a frame about every 33 ms until it ends or a key or the mouse comes first (0.3.0). A result
selected while the map is not on screen is jumped to.

Measured 2026-12-16 (Apple M1 Max, release build, the example `frame` of `birdokulo-tui`, the Germany base map of
0.2.3, 200 × 60 cells, theme cigno, one run each, the 2 × 4 raster; quadrants and octants take the same time;
"first" reads and decodes the tiles, "again" finds them in the cache):

| View | Tiles | First | Again |
|---|---|---|---|
| Weimar, zoom 14 | 35 of z14 | 55 ms | 27 ms |
| Berlin, zoom 12 | 35 of z12 | 65 ms | 44 ms |
| Germany, zoom 7 | 19 of z7 | 21 ms | 13 ms |

The target of under 50 ms for a 200 × 60 frame holds once the tiles are read; the first frame of a new place takes
longer.

### Pixels

`--look pixels` draws the map as an image in the terminal's own pixels: the same raster as the block look, but with
as many pixels per cell as the terminal has, on the CPU – no GPU, no new dependency (the PNG encoder of
`birdokulo-map`). Edges are smoothed: areas are drawn at twice the resolution and scaled down (no seams where two
triangles of an area meet), lines are mixed in by how much of each pixel they cover. A new image is sent only when
the view or the names and markers change, and the cells and the image go out as one update (synchronized output,
DEC mode 2026): text written into a cell can take the image from it, and without it a terminal showed blank cells
where names had been until the next image was there – black trails while dragging (seen in the maintainer's
terminal, gone with it, 2026-12-16).

| Protocol | How | Terminals (their documentation, checked 2026-12-16) |
|---|---|---|
| [Kitty graphics](https://sw.kovidgoyal.net/kitty/graphics-protocol/) | a PNG at `z=-1`, under the text: names and markers stay cells over it; each new image under the other of two ids, the old one deleted after it, so nothing flickers | Kitty, Ghostty, WezTerm, Rio, Warp; Konsole in part |
| Kitty in tmux | the same, passed through tmux (`set -g allow-passthrough on`) and shown by [Unicode placeholders](https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders): cells of U+10EEEE whose colour names the image and whose diacritics its row and column, text that tmux keeps in place | Kitty, Ghostty (placeholders); tmux 3.3 and later (passthrough) |
| [iTerm2 inline images](https://iterm2.com/documentation-images.html) | a PNG in the cells; names and markers written over it again after each image | iTerm2, WezTerm, Konsole, Rio |
| Sixel | up to 256 colours – the most frequent, every other pixel the nearest of them –, the background left transparent; names written over it again | foot, WezTerm, Windows Terminal, xterm, Konsole, iTerm2, contour; VS Code with images on |
| Sixel through tmux (0.2.6) | with `--pixels sixel` in a tmux that does not draw Sixel itself: the image passed through tmux (`set -g allow-passthrough on`; the sequence in `ESC Ptmux; … ESC \` with its escapes doubled), placed by a cursor move inside the passthrough to the pane's position, which tmux is asked for (`display-message -p '#{pane_left} #{pane_top} #{status} #{status-position}'`), the terminal's cursor saved and put back around it | the Sixel terminals above; tmux 3.3 and later (passthrough) |

At start each protocol in turn places a small image at the top left by a sequence that moves the cursor past it
where it is shown and is ignored where not, and the cursor is asked for: the first that moved it is used. In tmux
Kitty images pass through tmux unseen and its cursor is its own, so there only Sixel is asked for (tmux 3.4 and
later draws it itself where built with images), `--pixels kitty` sends Kitty images through tmux and `--pixels
sixel`, where tmux does not draw Sixel itself, sends Sixel through it. `--pixels kitty|iterm2|sixel` names the protocol (and tries only it); the title shows the one in use. The size of a cell comes
from the terminal's size in pixels (`TIOCGWINSZ`), else from asking the terminal (`CSI 16 t`, answered
`CSI 6 ; height ; width t`, else `CSI 14 t` divided by the cells, as for the cell aspect); in tmux, where both may be missing, 10 × 20 pixels for placeholders, which scale the
image to their cells anyway. Without either, `v` leaves pixels out and `--look pixels` falls back to blocks with
a note.

Measured with `frame … pixels` and `frame … sixel` (1000 × 800 pixels, M-series Mac): drawn in 95 to 145 ms,
150 to 250 ms with the PNG (450 to 950 kB) or Sixel (850 kB to 1.9 MB) – Berlin z12 and z16, Weimar z14. Smoothed
edges make the PNG about four times as large as without (110 to 270 kB).

Tested by the maintainer (2026-12-16): Kitty, iTerm2 and Sixel and the smoothed edges. **OPEN:** whether each
terminal draws `z=-1` under the text; Kitty images through tmux without `--pixels` (tmux does not pass the answer
on); the questions to the terminal on Windows. Sixel through tmux is tested on the bytes it writes, **not tried in a
terminal** (**OPEN**): whether the terminal outside places it right, with tmux's status line at the top and in
split panes; tmux does not know the image is there, so a redraw of the pane by tmux (switching windows, a resize)
takes it away until the next change of the view.

## Interaction

The window is split: search and results on the left (40 %), the map on the right with a line below it. A window
narrower than 100 columns but at least 32 rows high has the map below the search instead, which keeps 16 rows;
narrower and lower, the map is hidden.

| Key or mouse | Does |
|---|---|
| Tab | moves the focus between search and map |
| arrows, `h j k l` (map focused) | move the map by a quarter of its size |
| `+` / `-`, the wheel over the map | zoom in or out by ½ |
| drag on the map | moves it |
| click on the map | reverse geocoding at that point; the addresses near it fill the list |
| selecting a result | flies the map to it (0.3.0; before, it jumped) and marks it in the theme's search-marker colour |
| `t` | the next theme |
| `n` | names on or off |
| `a` | the full attribution in place of the map (0.2.6); the next key or click closes it |
| `g` | the next block characters: quadrants, sextants, octants |
| `v` | blocks, text, pixels (where the terminal shows images) |
| `m` (map focused), F4 | the map off; F4 also on again |
| F2, F3, Esc | as today: the mouse, nearby, quit |

All results in the list are marked on the map, the selected one stronger. The line below the map shows the zoom, the
centre and the attribution.

## Attribution

The map's sources are named on screen whenever the map is: `© OpenStreetMap contributors, ODbL 1.0` and the further
sources of the set's `meta.json` ([attribution](map.md#attribution-and-metajson)), cut at the width, after `[a]`.
`a` (the map focused) shows the full text in place of the map (0.2.6): every source with its licence and the address
of its terms, a line each, and the data's date where `meta.json` gives it; the next key or click closes it (and does
nothing else), and an image of `--look pixels` comes back after it.

## Tests

The part that turns tiles into cells (`crates/birdokulo-tui/src/map/cells.rs`) is tested without a terminal:
synthetic tiles in, a grid of cells (character, foreground, background) out; the interface with ratatui's test
backend – focus, zoom, a click on the map, hiding it. The example `frame` writes one frame with colour codes to
standard output and its time to standard error:

```sh
cargo run --release -p birdokulo-tui --example frame -- de-base.bmap 50.9795 11.3235 14 200 60
```

## Later

- **Pixels from the engine:** the GPU map's own frame (`birdokulo-map`'s offscreen frame, 3D, smoothed edges) in
  place of the CPU raster; brings `wgpu` in, so behind a cargo feature.
- **The map on the command line:** a view written once to standard output as text with colour codes
  (`birdokulo map --lat … --lon … --zoom … -o -`), from the same module.

## OPEN

- The world's copies beyond 180°: the centre wraps round (0.3.0), but the tiles east of 180° are not drawn west of
  the edge again (nor in the engine, `set_wrap`); the map ends there as before.
- Flights in `--look pixels`: each frame of a flight sends a new image – not measured how that looks over a slow
  connection.
- A tile server as source (`--map https://…`).
- The block characters in Alacritty and Windows Terminal: named by their environment, but not their version, so
  `auto` only suggests sextants there (above). Whether a font draws sextants or octants as empty boxes cannot be
  asked of a terminal at all.
- Not tried in a terminal (0.2.6; tested on their text and bytes only): the cell size from `CSI 14 t`, Sixel through
  tmux, the width check of `♣` in a terminal set to draw ambiguous characters wide, the hint in Alacritty and
  Windows Terminal, the halo and curved names on real tiles.
