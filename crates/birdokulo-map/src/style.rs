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

/// How a point-of-interest symbol is drawn: size in logical pixels, background colour, and the colour of the symbol
/// on it. Colours by category, the same in every theme (OPEN: symbol colours in themes): transport blue, food and
/// drink orange, shopping amber, stays indigo, culture and sights pink, education brown, health red, nature and
/// sport green; the name next to it takes the theme's look of its class.
#[derive(Clone, Copy, Debug)]
pub struct IconLook {
    pub size: f32,
    pub background: [u8; 4],
    pub symbol: [u8; 4],
}

pub fn icon_look(icon: Icon) -> IconLook {
    let (size, background) = match icon {
        Icon::Station => (16.0, 0x1f3a5f),
        Icon::Halt => (13.0, 0x3b5f8a),
        Icon::Stop => (12.0, 0x4f7f3f),
        Icon::School => (13.0, 0xb27a2e),
        Icon::Hospital => (14.0, 0xc8403c),
        Icon::Pharmacy => (12.0, 0x3f9a5a),
        Icon::TownHall => (14.0, 0x6f5d7e),
        Icon::Church | Icon::Worship => (12.0, 0x6d6a74),
        Icon::Museum => (13.0, 0xc2457a),
        Icon::Park => (13.0, 0x5f9a4c),
        Icon::Food => (12.0, 0xe5793a),
        Icon::Cafe => (12.0, 0xc8823e),
        Icon::Shop => (12.0, 0xd99a1b),
        Icon::Hotel => (12.0, 0x6b5fc4),
        Icon::Culture => (13.0, 0xc2457a),
        Icon::Attraction => (13.0, 0xa8508f),
        Icon::University => (13.0, 0x9a6a33),
        Icon::Sport => (12.0, 0x2f9a7a),
        Icon::Police => (12.0, 0x3d5a99),
        Icon::None => (0.0, 0x000000),
    };
    let rgba = |hex: u32| [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 0xff];
    IconLook { size, background: rgba(background), symbol: [0xff, 0xff, 0xff, 0xff] }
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
