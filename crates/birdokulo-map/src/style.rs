// SPDX-License-Identifier: MIT
//! The style table the shaders read, computed from a [`Theme`] for the current zoom, and the order in which labels
//! are placed. What things look like is data: see [`crate::theme`].

use birdokulo_map_format::{Class, Icon};

use crate::theme::Theme;

pub const SLOTS: usize = 64;

pub(crate) fn interpolate(stops: &[(f32, f32)], zoom: f32) -> f32 {
    let Some(first) = stops.first() else { return 0.0 };
    if zoom <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let ((z0, v0), (z1, v1)) = (w[0], w[1]);
        if zoom <= z1 {
            let t = (zoom - z0) / (z1 - z0);
            // Exponential between stops (widths grow with the scale), linear when one end is zero.
            return if v0 > 0.0 && v1 > 0.0 { v0 * (v1 / v0).powf(t) } else { v0 + (v1 - v0) * t };
        }
    }
    stops.last().map_or(0.0, |s| s.1)
}

/// The style table the shaders index by class: fill colour, casing colour, and widths (physical pixels: `x` the
/// line, `y` the line with its casing, `z` and `w` a dash and the gap after it, 0 for a solid line); plus the background the frame is cleared with and the mix of data colours
/// into building colours (neither in the uploaded table).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct StyleTable {
    pub color: [[f32; 4]; SLOTS],
    pub casing: [[f32; 4]; SLOTS],
    pub width: [[f32; 4]; SLOTS],
    pub background: [f32; 4],
    /// 0 = buildings in theme colours only, 1 = in the colours mapped in the data (the shader's `globals.params.x`).
    pub data_colour_mix: f32,
    /// Strength of the hillshade (the shader's `globals.params.z`).
    pub hillshade: f32,
    /// Building outlines: colour (rgb) and strength (a).
    pub edges: [f32; 4],
    /// Darkness of building shadows.
    pub shadows: f32,
    /// Lit windows: colour (rgb) and share (a).
    pub windows: [f32; 4],
    /// Terrain exaggeration (`globals.params.y`; the map's, not the theme's: set after [`StyleTable::at`]).
    pub exaggeration: f32,
}

impl StyleTable {
    /// The table for `zoom`: classes the theme hides there get no colour and no width.
    pub fn at(theme: &Theme, zoom: f32, pixel_ratio: f32) -> StyleTable {
        let mut t = StyleTable {
            color: [[0.0; 4]; SLOTS],
            casing: [[0.0; 4]; SLOTS],
            width: [[0.0; 4]; SLOTS],
            background: theme.background(),
            data_colour_mix: theme.data_colours(),
            hillshade: theme.hillshade(),
            edges: {
                let ([r, g, b, _], a) = theme.edges();
                [r, g, b, a]
            },
            shadows: theme.shadows(),
            windows: {
                let ([r, g, b, _], a) = theme.windows();
                [r, g, b, a]
            },
            exaggeration: 1.0,
        };
        for class in Class::ALL {
            let i = class as usize;
            let look = theme.look(class);
            if !look.shown(zoom) {
                continue;
            }
            t.color[i] = look.color_at(zoom);
            t.casing[i] = look.casing_at(zoom);
            let w = interpolate(&look.width, zoom) * pixel_ratio;
            let extra = interpolate(&look.casing_width, zoom) * pixel_ratio;
            // Dashes (physical pixels at the centre of the screen), stretched with the zoom between integer levels so
            // that they stay put on the ground while zooming and jump back at each level.
            let stretch = (zoom - zoom.floor()).exp2();
            let [on, off] = look.dash.map(|d| d * pixel_ratio * stretch);
            t.width[i] = [w, if extra > 0.0 { w + 2.0 * extra } else { 0.0 }, on, off];
        }
        t
    }

    pub fn as_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(SLOTS * 48);
        for table in [&self.color, &self.casing, &self.width] {
            for v in table.iter() {
                for f in v {
                    out.extend_from_slice(&f.to_le_bytes());
                }
            }
        }
        out
    }
}

/// Order in which labels are placed (lower first): cities before the names of states, so big cities are never
/// crowded out; then stations, villages, rivers and streets before points of interest, house numbers last. Within
/// a class, by population or rank.
pub fn label_priority(class: Class) -> u8 {
    match class {
        Class::City => 0,
        Class::State => 1,
        Class::Town => 2,
        Class::Station => 3,
        Class::Village => 4,
        Class::Suburb => 5,
        Class::WaterwayName => 6,
        Class::RoadName => 7,
        Class::Hamlet => 8,
        Class::WaterName => 9,
        Class::Poi => 10,
        Class::AreaName => 11,
        Class::HouseNumber => 12,
        _ => 13,
    }
}

/// How a label is drawn: size in logical pixels, text and halo colour, whether in capitals with spacing, whether
/// slanted.
#[derive(Clone, Copy, Debug)]
pub struct LabelLook {
    pub size: f32,
    pub color: [u8; 4],
    pub halo: [u8; 4],
    pub caps: bool,
    pub italic: bool,
}

/// How a point-of-interest symbol is drawn: size in logical pixels, background colour, the colour of the symbol on
/// it, and the halo around the background (`None`: the halo of the name's label class). The colours come from the
/// theme ([`Theme::symbol`], keys `symbols.groups` and `symbols.icons`, since 0.2.4); a theme that sets none keeps
/// [`default_symbol_background`] and a white symbol. The name next to it takes the theme's look of its class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconLook {
    pub size: f32,
    pub background: [u8; 4],
    pub symbol: [u8; 4],
    pub halo: Option<[u8; 4]>,
}

/// The size of a symbol in logical pixels (not part of themes).
pub fn icon_size(icon: Icon) -> f32 {
    match icon {
        Icon::Station => 16.0,
        Icon::Hospital | Icon::TownHall => 14.0,
        Icon::Halt | Icon::School | Icon::Museum | Icon::Park | Icon::Culture | Icon::Attraction | Icon::University => {
            13.0
        }
        Icon::None => 0.0,
        _ => 12.0,
    }
}

/// The background colour of a symbol when the theme sets none (`0xRRGGBB`; the colours before 0.2.4, kept by cigno):
/// transport blue, food and drink orange, shopping amber, stays indigo, culture and sights pink, education brown,
/// health red, nature and sport green, police dark blue.
pub fn default_symbol_background(icon: Icon) -> u32 {
    match icon {
        Icon::Station => 0x1f3a5f,
        Icon::Halt => 0x3b5f8a,
        Icon::Stop => 0x4f7f3f,
        Icon::School => 0xb27a2e,
        Icon::Hospital => 0xc8403c,
        Icon::Pharmacy => 0x3f9a5a,
        Icon::TownHall => 0x6f5d7e,
        Icon::Church | Icon::Worship => 0x6d6a74,
        Icon::Museum => 0xc2457a,
        Icon::Park => 0x5f9a4c,
        Icon::Food => 0xe5793a,
        Icon::Cafe => 0xc8823e,
        Icon::Shop => 0xd99a1b,
        Icon::Hotel => 0x6b5fc4,
        Icon::Culture => 0xc2457a,
        Icon::Attraction => 0xa8508f,
        Icon::University => 0x9a6a33,
        Icon::Sport => 0x2f9a7a,
        Icon::Police => 0x3d5a99,
        Icon::None => 0x000000,
    }
}

/// How a symbol is drawn with the built-in colours (as before themes could set them).
pub fn icon_look(icon: Icon) -> IconLook {
    let hex = default_symbol_background(icon);
    IconLook {
        size: icon_size(icon),
        background: [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 0xff],
        symbol: [0xff; 4],
        halo: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_grow_with_zoom() {
        let theme = Theme::default();
        let a = StyleTable::at(&theme, 8.0, 1.0).width[Class::Motorway as usize][0];
        let b = StyleTable::at(&theme, 14.0, 1.0).width[Class::Motorway as usize][0];
        assert!((a - 1.6).abs() < 1e-5 && (b - 7.0).abs() < 1e-5);
        assert_eq!(StyleTable::at(&theme, 9.0, 1.0).width[Class::Motorway as usize][1], 0.0);
        assert!(StyleTable::at(&theme, 14.0, 2.0).width[Class::Motorway as usize][1] > 14.0);
        assert_eq!(StyleTable::at(&theme, 10.0, 1.0).as_bytes().len(), 3 * 64 * 16);
    }
}
