// SPDX-License-Identifier: AGPL-3.0-or-later
//! The terminal map (`docs/tui.md`): birdokulo's own tiles drawn into character cells on the CPU – areas, buildings
//! and wide roads in block characters from a raster of 2 × 4 dots per cell, thin lines in Braille, names as text – in
//! the colours of the engine's themes. Flat and north up.

pub mod ask;
pub mod cells;
pub mod colour;
mod glyphs;
pub mod image;
pub mod source;

use birdokulo_map::Theme;
use birdokulo_map_format::{lon_lat_to_world, world_to_lon_lat};
use std::hash::{Hash, Hasher};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub use cells::{Glyphs, Look, Marker, View};
pub use colour::ColourMode;
pub use source::{SourceError, TileSource};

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
    themes: Vec<Theme>,
    theme: usize,
    /// The centre in world coordinates (`0..1`).
    x: f64,
    y: f64,
    zoom: f64,
    /// Names on or off.
    pub names: bool,
    /// The block characters cells are drawn with.
    pub glyphs: Glyphs,
    /// Choose `glyphs` at start: the finest the terminal draws itself (`Glyphs::drawn_by`).
    pub glyphs_auto: bool,
    /// Blocks or text (`v` switches).
    pub look: Look,
    colour: ColourMode,
    aspect: f64,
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
        let (x, y, zoom) = match source.meta.as_ref().and_then(|m| m.bounds) {
            Some([lon0, lat0, lon1, lat1]) => {
                let (x, y) = lon_lat_to_world((lon0 + lon1) / 2.0, (lat0 + lat1) / 2.0);
                (x, y, 6.0)
            }
            None => (0.5, 0.5, 2.0),
        };
        MapView {
            source,
            themes,
            theme,
            x,
            y,
            zoom,
            names: true,
            glyphs: Glyphs::default(),
            glyphs_auto: false,
            look: Look::default(),
            colour,
            aspect: aspect.clamp(ASPECT.0, ASPECT.1),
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
        self.aspect
    }

    /// Sets how much higher a cell is than wide (from the terminal's cell size), within 1 to 4.
    pub fn set_aspect(&mut self, aspect: f64) {
        if aspect.is_finite() {
            self.aspect = aspect.clamp(ASPECT.0, ASPECT.1);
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
        self.zoom
    }

    /// The centre as latitude and longitude.
    pub fn centre(&self) -> (f64, f64) {
        let (lon, lat) = world_to_lon_lat(self.x, self.y);
        (lat, lon)
    }

    fn view(&self, area: Rect) -> View {
        View { x: self.x, y: self.y, zoom: self.zoom, cols: area.width, rows: area.height, aspect: self.aspect }
    }

    /// Centres the map on a point; zooms in to `zoom` if it shows less.
    pub fn centre_on(&mut self, lat: f64, lon: f64, zoom: f64) {
        (self.x, self.y) = lon_lat_to_world(lon, lat);
        self.zoom = self.zoom.max(zoom).min(self.max_zoom());
    }

    fn max_zoom(&self) -> f64 {
        f64::from(self.source.max_zoom()) + OVERZOOM
    }

    /// Moves the map by a part of its size (`0.25`: a quarter), right and down.
    pub fn pan(&mut self, right: f64, down: f64) {
        let view = self.view(self.area);
        let [x0, y0, x1, y1] = view.world_bounds();
        self.x = (self.x + right * (x1 - x0)).rem_euclid(1.0);
        self.y = (self.y + down * (y1 - y0)).clamp(0.0, 1.0);
    }

    /// Moves the map by whole cells, as a drag does.
    pub fn drag(&mut self, cols: i32, rows: i32) {
        let view = self.view(self.area);
        let (x, y) = view.to_world(
            f64::from(self.area.width) / 2.0 - f64::from(cols),
            f64::from(self.area.height) / 2.0 - f64::from(rows),
        );
        self.x = x.rem_euclid(1.0);
        self.y = y.clamp(0.0, 1.0);
    }

    /// Zooms in (positive) or out, keeping the point under a cell where it is (`None`: the centre).
    pub fn zoom_by(&mut self, steps: f64, around: Option<(u16, u16)>) {
        let zoom = (self.zoom + steps).clamp(0.0, self.max_zoom());
        let Some((col, row)) = around.and_then(|p| self.cell(p)) else {
            self.zoom = zoom;
            return;
        };
        let before = self.view(self.area).to_world(col + 0.5, row + 0.5);
        self.zoom = zoom;
        let after = self.view(self.area).to_world(col + 0.5, row + 0.5);
        self.x = (self.x + before.0 - after.0).rem_euclid(1.0);
        self.y = (self.y + before.1 - after.1).clamp(0.0, 1.0);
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
        let (x, y) = self.view(self.area).to_world(col + 0.5, row + 0.5);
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
        let view = self.view(area);
        let z = (self.zoom.floor() as u8).min(self.source.max_zoom());
        let ids = view.tiles(z);
        let tiles: Vec<_> = ids.into_iter().filter_map(|id| self.source.tile(id).map(|t| (id, t))).collect();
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
                (self.x.to_bits(), self.y.to_bits(), self.zoom.to_bits(), self.theme, area, per_cell).hash(&mut key);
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
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
