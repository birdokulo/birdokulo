// SPDX-License-Identifier: AGPL-3.0-or-later
//! The terminal map (`docs/tui.md`): birdokulo's own tiles drawn into character cells on the CPU – areas, buildings
//! and wide roads in block characters from a raster of 2 × 4 dots per cell, thin lines in Braille, names as text – in
//! the colours of the engine's themes. Flat and north up. The camera, its flights and the tile cache are the
//! engine's (`birdokulo_map::MapState`, with cells as its pixels: `CELL_PIXELS` logical pixels across, higher than
//! wide by the cell aspect, the world wrapping round at 180°); so is the placement of names in cells.

pub mod ask;
pub mod cells;
pub mod colour;
mod glyphs;
pub mod image;
pub mod source;

use birdokulo_map::{CameraTarget, MapState, Theme};
use birdokulo_map_format::{lon_lat_to_world, world_to_lon_lat};
use std::hash::{Hash, Hasher};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub use cells::{CELL_PIXELS, Glyphs, Look, Marker, View};
pub use colour::ColourMode;
pub use source::{Decoded, SourceError, TileSource};

/// Zoom steps of keys and the wheel.
pub const ZOOM_STEP: f64 = 0.5;
/// The cell aspects the map takes: from square cells to cells four times as high as wide.
const ASPECT: (f64, f64) = (1.0, 4.0);
/// Zoom levels beyond the set's highest that the map still enlarges its tiles to.
const OVERZOOM: f64 = 5.0;

/// The map's state: its tiles, the theme, the view and what to show.
#[derive(Debug)]
pub struct MapView {
    source: TileSource,
    /// The engine's camera with its flights, and the decoded tiles.
    state: MapState<Decoded>,
    themes: Vec<Theme>,
    theme: usize,
    /// Names on or off.
    pub names: bool,
    /// The block characters cells are drawn with.
    pub glyphs: Glyphs,
    /// Choose `glyphs` at start: the finest the terminal draws itself (`Glyphs::drawn_by`).
    pub glyphs_auto: bool,
    /// Blocks or text (`v` switches).
    pub look: Look,
    colour: ColourMode,
    /// Take the cell aspect from the terminal at start (`set_aspect`), where it says its cell size; `--cell-aspect`
    /// not given.
    pub aspect_auto: bool,
    /// The terminal draws characters of ambiguous East Asian width two cells wide (asked at start).
    pub wide_ambiguous: bool,
    /// Where it was drawn last, for the mouse.
    pub area: Rect,
    /// The size of a cell in the terminal's pixels, where it shows images (`Look::Pixels`); `None` elsewhere.
    pub cell_pixels: Option<(u16, u16)>,
    /// The image to send after the frame and what is on the screen, by the protocol the terminal shows images by;
    /// `None` where it shows none.
    pub image: Option<image::Image>,
    /// The protocol asked for on the command line (`--pixels`); found at start where `None`.
    pub protocol: Option<image::Protocol>,
}

impl MapView {
    /// A map of a tile set in a theme (`cigno`, `korvo`, `amtlich`; the others follow with `t`), centred on the
    /// set's bounds.
    pub fn new(source: TileSource, theme: &str, colour: ColourMode, aspect: f64) -> MapView {
        let mut themes: Vec<Theme> = Theme::builtin_ids().filter_map(Theme::builtin).collect();
        let theme = themes.iter().position(|t| t.id() == theme).unwrap_or(0);
        if themes.is_empty() {
            themes.push(Theme::default());
        }
        let (lon, lat, zoom) = match source.meta.as_ref().and_then(|m| m.bounds) {
            Some([lon0, lat0, lon1, lat1]) => ((lon0 + lon1) / 2.0, (lat0 + lat1) / 2.0, 6.0),
            None => (0.0, 0.0, 2.0),
        };
        let mut state = MapState::new(1, 1, 1.0 / CELL_PIXELS, source.max_zoom());
        state.set_zoom_range(0.0, f64::from(source.max_zoom()) + OVERZOOM);
        state.set_2d(true);
        state.set_wrap(true);
        // Names in cells do not fade.
        state.set_label_fade(0.0);
        state.set_pixel_aspect(aspect.clamp(ASPECT.0, ASPECT.1));
        state.set_view(lon, lat, zoom);
        MapView {
            source,
            state,
            themes,
            theme,
            names: true,
            glyphs: Glyphs::default(),
            glyphs_auto: false,
            look: Look::default(),
            colour,
            aspect_auto: false,
            wide_ambiguous: false,
            area: Rect::default(),
            cell_pixels: None,
            image: None,
            protocol: None,
        }
    }

    /// How much higher a cell is than wide, as the projection counts it.
    pub fn aspect(&self) -> f64 {
        self.state.pixel_aspect()
    }

    /// Sets how much higher a cell is than wide (from the terminal's cell size), within 1 to 4.
    pub fn set_aspect(&mut self, aspect: f64) {
        if aspect.is_finite() {
            self.state.set_pixel_aspect(aspect.clamp(ASPECT.0, ASPECT.1));
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.themes[self.theme]
    }

    /// The next theme.
    pub fn next_theme(&mut self) {
        self.theme = (self.theme + 1) % self.themes.len();
    }

    pub fn zoom(&self) -> f64 {
        self.state.view().2
    }

    /// The centre as latitude and longitude.
    pub fn centre(&self) -> (f64, f64) {
        let (lon, lat, _) = self.state.view();
        (lat, lon)
    }

    /// Centres the map on a point at once; zooms in to `zoom` if it shows less.
    pub fn centre_on(&mut self, lat: f64, lon: f64, zoom: f64) {
        self.state.set_view(lon, lat, self.zoom().max(zoom));
    }

    /// Moves the map to a point as the engine's flights do – eased, or zoomed out and in again on the way where it
    /// is far –; zooms in to `zoom` if it shows less. At once while the map is not on the screen.
    pub fn fly_to(&mut self, lat: f64, lon: f64, zoom: f64) {
        if self.area.width == 0 || self.area.height == 0 {
            return self.centre_on(lat, lon, zoom);
        }
        let target = CameraTarget { lon, lat, zoom: self.zoom().max(zoom), pitch: 0.0, bearing: 0.0 };
        self.state.ease_to(target, -1.0);
    }

    /// Whether a flight is on: the map wants frames until it ends ([`MapView::animate`]).
    pub fn is_animating(&self) -> bool {
        self.state.is_animating()
    }

    /// Advances a flight to the clock `now_ms` (any monotonic milliseconds); returns whether it goes on.
    pub fn animate(&mut self, now_ms: f64) -> bool {
        self.state.advance_to(now_ms)
    }

    /// Moves the map by a part of its size (`0.25`: a quarter), right and down.
    pub fn pan(&mut self, right: f64, down: f64) {
        let c = self.state.camera();
        let (w, h) = (f64::from(c.width) * CELL_PIXELS, f64::from(c.height) * CELL_PIXELS);
        self.state.pan(-right * w, -down * h);
    }

    /// Moves the map by whole cells, as a drag does.
    pub fn drag(&mut self, cols: i32, rows: i32) {
        self.state.pan(f64::from(cols) * CELL_PIXELS, f64::from(rows) * CELL_PIXELS);
    }

    /// Zooms in (positive) or out, keeping the point under a cell where it is (`None`: the centre).
    pub fn zoom_by(&mut self, steps: f64, around: Option<(u16, u16)>) {
        let c = self.state.camera();
        let (col, row) = around
            .and_then(|p| self.cell(p))
            .map_or((f64::from(c.width) / 2.0, f64::from(c.height) / 2.0), |(col, row)| (col + 0.5, row + 0.5));
        self.state.zoom_around(steps, col * CELL_PIXELS, row * CELL_PIXELS);
    }

    /// A screen position as a cell of the map, if it is on it.
    fn cell(&self, (column, row): (u16, u16)) -> Option<(f64, f64)> {
        let a = self.area;
        (column >= a.x && row >= a.y && column < a.x + a.width && row < a.y + a.height)
            .then(|| (f64::from(column - a.x), f64::from(row - a.y)))
    }

    /// The point under a screen position, as latitude and longitude, if it is on the map.
    pub fn point_at(&self, at: (u16, u16)) -> Option<(f64, f64)> {
        let (col, row) = self.cell(at)?;
        let (x, y) = self.state.camera().to_world(col + 0.5, row + 0.5)?;
        let (lon, lat) = world_to_lon_lat(x.rem_euclid(1.0), y.clamp(0.0, 1.0));
        Some((lat, lon))
    }

    /// The attribution line of the set.
    pub fn attribution(&self) -> String {
        self.source.attribution()
    }

    /// The full attribution of the set, a line each (`a`).
    pub fn attribution_lines(&self) -> Vec<String> {
        self.source.attribution_lines()
    }

    /// Draws the map into `area` of the buffer, with markers at points (latitude, longitude, whether selected).
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, markers: &[(f64, f64, bool)]) {
        self.area = area;
        if area.width == 0 || area.height == 0 {
            return;
        }
        let c = self.state.camera();
        if (c.width, c.height) != (u32::from(area.width), u32::from(area.height)) {
            self.state.resize(u32::from(area.width), u32::from(area.height), 1.0 / CELL_PIXELS);
        }
        self.state.begin_frame();
        let view = View::from_camera(&self.state.camera());
        let z = (view.zoom.floor() as u8).min(self.source.max_zoom());
        let clock = self.state.frame();
        let tiles: Vec<_> = view
            .tiles(z)
            .into_iter()
            .filter_map(|id| self.source.tile(self.state.tiles_mut(), clock, id).map(|t| (id, t)))
            .collect();
        let refs: Vec<_> = tiles.iter().map(|(id, t)| (*id, t.as_ref())).collect();
        let markers: Vec<Marker> = markers
            .iter()
            .map(|&(lat, lon, strong)| {
                let (x, y) = lon_lat_to_world(lon, lat);
                Marker { x, y, strong }
            })
            .collect();
        let options = cells::Options {
            names: self.names,
            glyphs: self.glyphs,
            braille: self.colour == ColourMode::None,
            look: self.look,
            few_colours: self.colour == ColourMode::Basic16,
            wide_ambiguous: self.wide_ambiguous,
        };
        let theme = &self.themes[self.theme];
        let pixels = self.cell_pixels.filter(|_| self.look == Look::Pixels && self.image.is_some());
        let grid = match (pixels, self.image.as_mut()) {
            (Some(per_cell), Some(image)) => {
                let overlay = cells::overlay(&refs, theme, &view, options, &markers);
                // A new image only when the view or the names and markers changed: sending one costs more than a
                // frame of cells. The names count too, since text written into a cell can take the image from it
                // (iTerm2 and Sixel always; WezTerm's Kitty images, it seems), and the next image puts it back.
                let mut key = std::hash::DefaultHasher::new();
                (view.x.to_bits(), view.y.to_bits(), view.zoom.to_bits(), self.theme, area, per_cell).hash(&mut key);
                overlay.hash(&mut key);
                let key = key.finish();
                if !image.shows(key) {
                    let (w, h, px) = cells::pixels(&refs, theme, &view, per_cell);
                    image.set(key, area, (w as usize, h as usize), px, overlay.clone());
                }
                overlay
            }
            (_, image) => {
                if let Some(image) = image {
                    image.hide();
                }
                cells::draw(&refs, theme, &view, options, &markers)
            }
        };
        for (at, cell) in grid.iter().enumerate() {
            let (col, row) = ((at % usize::from(area.width)) as u16, (at / usize::from(area.width)) as u16);
            let Some(target) = buf.cell_mut((area.x + col, area.y + row)) else { continue };
            if cell.ch == cells::SEE_THROUGH {
                target.reset();
                // Kitty in tmux: a placeholder that shows the image's part there; elsewhere left blank in the
                // terminal's default colours, so the image under the text shows.
                if let Some((symbol, [r, g, b])) = self.image.as_ref().and_then(|i| i.placeholder(col, row)) {
                    target.set_symbol(&symbol).set_fg(ratatui::style::Color::Rgb(r, g, b));
                }
                continue;
            }
            match (self.colour.colour(cell.fg), self.colour.colour(cell.bg)) {
                (Some(fg), Some(bg)) => {
                    target.set_char(cell.ch).set_fg(fg).set_bg(bg);
                }
                // No colours: areas left empty, lines and names as they are.
                _ => {
                    target.set_char(if cells::is_block(cell.ch) { ' ' } else { cell.ch });
                }
            }
        }
        self.state.drawn();
    }
}

#[cfg(test)]
mod tests {
    use birdokulo_map_format::{Tile, TileId};

    use super::*;

    fn map() -> (MapView, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "birdokulo-tui-map-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let id = TileId::new(0, 0, 0);
        std::fs::create_dir_all(dir.join("0/0")).unwrap();
        std::fs::write(dir.join(id.path()), Tile::default().encode(id)).unwrap();
        let source = TileSource::open(&dir).unwrap();
        (MapView::new(source, "korvo", ColourMode::True, 2.0), dir)
    }

    #[test]
    fn moves_zooms_and_finds_points() {
        let (mut map, dir) = map();
        assert_eq!(map.theme().id(), "korvo");
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 20));
        map.render(Rect::new(10, 2, 20, 10), &mut buf, &[(0.0, 0.0, true)]);
        assert_eq!(map.zoom(), 2.0);
        // The centre cell shows the point at the centre; zooming around it keeps it there.
        let (lat, lon) = map.point_at((20, 7)).unwrap();
        map.zoom_by(ZOOM_STEP, Some((20, 7)));
        let (lat2, lon2) = map.point_at((20, 7)).unwrap();
        assert!((lat - lat2).abs() < 1e-6 && (lon - lon2).abs() < 1e-6, "{lat},{lon} vs {lat2},{lon2}");
        assert_eq!(map.zoom(), 2.5);
        assert!(map.point_at((5, 5)).is_none(), "off the map");
        let before = map.centre();
        map.pan(0.25, 0.0);
        assert!(map.centre().1 > before.1, "east");
        map.drag(-4, 0);
        map.centre_on(52.52, 13.40, 12.0);
        let (lat, lon) = map.centre();
        assert!((lat - 52.52).abs() < 1e-9 && (lon - 13.40).abs() < 1e-9);
        assert_eq!(map.zoom(), 12.0);
        map.next_theme();
        assert_ne!(map.theme().id(), "korvo");
        // The cell aspect from the terminal's cell size, kept within bounds.
        map.set_aspect(17.0 / 8.0);
        assert_eq!(map.aspect(), 2.125);
        map.set_aspect(10.0);
        assert_eq!(map.aspect(), 4.0);
        map.set_aspect(f64::NAN);
        assert_eq!(map.aspect(), 4.0);
        // The engine's flight to a point once the map is on the screen, frame by frame on the clock.
        map.set_aspect(2.0);
        map.fly_to(50.98, 11.33, 14.0);
        assert!(map.is_animating());
        let mut t = 0.0;
        while map.animate(t) {
            t += 33.0;
            assert!(t < 10_000.0);
        }
        let (lat, lon) = map.centre();
        assert!((lat - 50.98).abs() < 1e-9 && (lon - 11.33).abs() < 1e-9 && map.zoom() == 14.0);
        // Round the world at 180°.
        map.centre_on(0.0, 179.9, 0.0);
        map.zoom_by(-12.0, None);
        assert_eq!(map.zoom(), 2.0);
        map.pan(0.5, 0.0);
        let lon = map.centre().1;
        assert!(lon < -150.0 && lon > -155.0, "28° east of 179.9°: {lon}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
