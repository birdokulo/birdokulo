// SPDX-License-Identifier: AGPL-3.0-or-later
//! The terminal's colours (`docs/tui.md`, "Colours"): the theme's colours as they are where the terminal has true
//! colour, else the nearest of 256 or 16, or none.

use ratatui::style::Color;

use super::cells::Rgb;

/// How many colours the terminal shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourMode {
    True,
    Indexed256,
    Basic16,
    None,
}

impl ColourMode {
    /// From `--color`: `true`, `256`, `16`, `none`.
    pub fn parse(s: &str) -> Option<ColourMode> {
        match s {
            "true" | "truecolor" | "24bit" => Some(ColourMode::True),
            "256" => Some(ColourMode::Indexed256),
            "16" => Some(ColourMode::Basic16),
            "none" => Some(ColourMode::None),
            _ => None,
        }
    }

    /// The guess from the environment: `NO_COLOR` set – none; `COLORTERM` `truecolor` or `24bit` – true colour;
    /// `TERM` naming 256 colours – 256; else 16.
    pub fn guess(var: impl Fn(&str) -> Option<String>) -> ColourMode {
        if var("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return ColourMode::None;
        }
        if var("COLORTERM").is_some_and(|v| v == "truecolor" || v == "24bit") {
            return ColourMode::True;
        }
        if var("TERM").is_some_and(|v| v.contains("256")) {
            return ColourMode::Indexed256;
        }
        ColourMode::Basic16
    }

    /// A colour in this mode; `None` where no colour is shown.
    pub fn colour(self, c: Rgb) -> Option<Color> {
        match self {
            ColourMode::True => Some(Color::Rgb(c[0], c[1], c[2])),
            ColourMode::Indexed256 => Some(Color::Indexed(nearest_256(c))),
            ColourMode::Basic16 => Some(Color::Indexed(nearest(c, &BASIC))),
            ColourMode::None => None,
        }
    }
}

/// The 16 colours as xterm shows them by default.
const BASIC: [Rgb; 16] = [
    [0, 0, 0],
    [205, 0, 0],
    [0, 205, 0],
    [205, 205, 0],
    [0, 0, 238],
    [205, 0, 205],
    [0, 205, 205],
    [229, 229, 229],
    [127, 127, 127],
    [255, 0, 0],
    [0, 255, 0],
    [255, 255, 0],
    [92, 92, 255],
    [255, 0, 255],
    [0, 255, 255],
    [255, 255, 255],
];

fn distance(a: Rgb, b: Rgb) -> u32 {
    (0..3).map(|i| (i32::from(a[i]) - i32::from(b[i])).pow(2) as u32).sum()
}

fn nearest(c: Rgb, table: &[Rgb]) -> u8 {
    (0..table.len()).min_by_key(|&i| distance(c, table[i])).unwrap_or(0) as u8
}

/// The nearest of the 6 × 6 × 6 cube (16–231) and the 24 greys (232–255).
fn nearest_256(c: Rgb) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let level = |v: u8| (0..6).min_by_key(|&i| (i32::from(v) - i32::from(LEVELS[i])).abs()).unwrap_or(0);
    let (r, g, b) = (level(c[0]), level(c[1]), level(c[2]));
    let cube = [LEVELS[r], LEVELS[g], LEVELS[b]];
    let grey_step = ((u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2])) / 3).saturating_sub(8) / 10;
    let grey_step = grey_step.min(23) as u8;
    let grey = 8 + 10 * grey_step;
    if distance(c, [grey, grey, grey]) < distance(c, cube) {
        232 + grey_step
    } else {
        16 + 36 * r as u8 + 6 * g as u8 + b as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_from_the_environment_and_nearest_colours() {
        let env = |pairs: &'static [(&str, &str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        assert_eq!(ColourMode::guess(env(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")])), ColourMode::None);
        assert_eq!(ColourMode::guess(env(&[("COLORTERM", "24bit")])), ColourMode::True);
        assert_eq!(ColourMode::guess(env(&[("TERM", "xterm-256color")])), ColourMode::Indexed256);
        assert_eq!(ColourMode::guess(env(&[("TERM", "vt100")])), ColourMode::Basic16);
        assert_eq!(nearest_256([255, 0, 0]), 196);
        assert_eq!(nearest_256([128, 128, 128]), 244);
        assert_eq!(ColourMode::Basic16.colour([0, 0, 250]), Some(Color::Indexed(4)));
        assert_eq!(ColourMode::None.colour([1, 2, 3]), None);
        assert_eq!(ColourMode::parse("256"), Some(ColourMode::Indexed256));
    }
}
