// SPDX-License-Identifier: MIT
//! The look of a host layer: a small JSON object (the engine's own strict reader, `crate::json`), applied as a
//! change – keys left out keep their value. Colours by token come from a table ([`LayerStyle::colors`]), the
//! selected features from a set of ids; neither needs the data again.

use crate::json::{self, Value};
use crate::theme::{StyleError, parse_color};

/// A width or size in logical pixels: one value, or `[[zoom, px], …]` (exponential between stops, as in themes).
#[derive(Clone, Debug, PartialEq)]
pub enum Size {
    Fixed(f32),
    Stops(Vec<(f32, f32)>),
}

impl Size {
    pub fn at(&self, zoom: f32) -> f32 {
        match self {
            Size::Fixed(v) => *v,
            Size::Stops(s) => crate::style::interpolate(s, zoom),
        }
    }
}

/// Where a point's symbol sits on its point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Center,
    Bottom,
}

/// How clusters look and when points join them.
#[derive(Clone, Debug, PartialEq)]
pub struct ClusterStyle {
    /// Points closer than this (logical pixels) join a cluster.
    pub radius: f32,
    /// Above this zoom level points are never clustered.
    pub max_zoom: u8,
    /// A filled disc (false) or a ring (true).
    pub ring: bool,
    pub color: [u8; 4],
    pub text: [u8; 4],
    /// Diameter of a cluster of two (logical pixels); larger clusters grow with the logarithm of their count.
    pub size: f32,
}

/// Short texts at points ([`crate::Map::layer_set_labels`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LabelStyle {
    pub size: f32,
    pub color: [u8; 4],
    pub halo: [u8; 4],
    /// Placed before the map's own labels (they make room), or after them (they win).
    pub over: bool,
    pub min_zoom: f32,
}

/// The selected features' look.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectedStyle {
    pub color: [u8; 4],
    pub stroke: [u8; 4],
    /// Line width (lines, outlines) and radius (points), logical pixels.
    pub width: f32,
    pub radius: f32,
}

/// The look of a layer.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerStyle {
    pub visible: bool,
    pub min_zoom: f32,
    pub max_zoom: f32,
    /// Drawn over the map's labels (and over everything else) instead of below them.
    pub above_labels: bool,
    /// In 3D, hidden where hills (and buildings more than [`crate::layers::DEPTH_LIFT_METRES`] in front) stand
    /// between them and the camera; `false` draws them over everything of their stage, as before 0.2.6.
    pub depth_test: bool,
    /// Colour of features whose token has no entry in `colors`.
    pub color: [u8; 4],
    /// Token → colour.
    pub colors: Vec<[u8; 4]>,
    /// Polygons: opacity of the fill; rasters: of the image.
    pub opacity: f32,
    /// Lines: their width; points: the radius of their disc.
    pub width: Size,
    pub radius: Size,
    /// Outline of polygons and points.
    pub stroke: [u8; 4],
    pub stroke_width: f32,
    pub selected: SelectedStyle,
    /// Symbol of the layer's points (none: a disc), and per token.
    pub symbol: Option<u32>,
    pub symbols: Vec<Option<u32>>,
    pub anchor: Anchor,
    /// Scale of symbols (1: their own size).
    pub symbol_scale: f32,
    pub cluster: Option<ClusterStyle>,
    pub label: LabelStyle,
}

impl Default for LayerStyle {
    fn default() -> Self {
        LayerStyle {
            visible: true,
            min_zoom: 0.0,
            max_zoom: 24.0,
            above_labels: false,
            depth_test: true,
            color: [0x25, 0x63, 0xeb, 0xff],
            colors: Vec::new(),
            opacity: 1.0,
            width: Size::Fixed(2.0),
            radius: Size::Fixed(5.0),
            stroke: [0xff, 0xff, 0xff, 0xff],
            stroke_width: 1.0,
            selected: SelectedStyle {
                color: [0xf5, 0x9e, 0x0b, 0xff],
                stroke: [0x1f, 0x29, 0x37, 0xff],
                width: 4.0,
                radius: 7.0,
            },
            symbol: None,
            symbols: Vec::new(),
            anchor: Anchor::Center,
            symbol_scale: 1.0,
            cluster: None,
            label: LabelStyle {
                size: 12.0,
                color: [0x1f, 0x29, 0x37, 0xff],
                halo: [0xff, 0xff, 0xff, 0xd0],
                over: false,
                min_zoom: 0.0,
            },
        }
    }
}

impl Default for ClusterStyle {
    fn default() -> Self {
        ClusterStyle {
            radius: 50.0,
            max_zoom: 14,
            ring: false,
            color: [0x25, 0x63, 0xeb, 0xff],
            text: [0xff, 0xff, 0xff, 0xff],
            size: 26.0,
        }
    }
}

/// At most this many entries in a token table.
pub const MAX_TOKENS: usize = 65_536;
/// A style object is at most this long.
const MAX_LEN: usize = 1 << 20;

fn err<T>(path: &str, message: impl Into<String>) -> Result<T, StyleError> {
    Err(StyleError { path: path.to_string(), message: message.into() })
}

fn object<'a>(v: &'a Value, path: &str) -> Result<&'a [(String, Value)], StyleError> {
    match v {
        Value::Object(m) => Ok(m),
        other => err(path, format!("expected an object, found {}", other.kind())),
    }
}

fn number(v: &Value, path: &str, lo: f64, hi: f64) -> Result<f32, StyleError> {
    match v {
        Value::Number(n) if (lo..=hi).contains(n) => Ok(*n as f32),
        Value::Number(n) => err(path, format!("{n} is outside {lo}..{hi}")),
        other => err(path, format!("expected a number, found {}", other.kind())),
    }
}

fn boolean(v: &Value, path: &str) -> Result<bool, StyleError> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => err(path, format!("expected true or false, found {}", other.kind())),
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` → RGBA bytes.
pub fn color_bytes(s: &str) -> Option<[u8; 4]> {
    parse_color(s).map(|c| c.map(|v| (v * 255.0).round() as u8))
}

fn color(v: &Value, path: &str) -> Result<[u8; 4], StyleError> {
    match v {
        Value::String(s) => color_bytes(s)
            .map_or_else(|| err(path, format!("\"{s}\" is not a colour (#rgb, #rrggbb or #rrggbbaa)")), Ok),
        other => err(path, format!("expected a colour, found {}", other.kind())),
    }
}

fn size(v: &Value, path: &str) -> Result<Size, StyleError> {
    match v {
        Value::Number(_) => Ok(Size::Fixed(number(v, path, 0.0, 256.0)?)),
        Value::Array(items) => {
            if items.is_empty() || items.len() > 16 {
                return err(path, "1 to 16 stops");
            }
            let mut out: Vec<(f32, f32)> = Vec::new();
            for (i, item) in items.iter().enumerate() {
                let p = format!("{path}[{i}]");
                let Value::Array(pair) = item else { return err(&p, "expected [zoom, px]") };
                if pair.len() != 2 {
                    return err(&p, "expected [zoom, px]");
                }
                let z = number(&pair[0], &format!("{p}[0]"), 0.0, 24.0)?;
                let w = number(&pair[1], &format!("{p}[1]"), 0.0, 256.0)?;
                if out.last().is_some_and(|l| l.0 >= z) {
                    return err(&p, "zooms must increase from stop to stop");
                }
                out.push((z, w));
            }
            Ok(Size::Stops(out))
        }
        other => err(path, format!("expected a number or [[zoom, px], …], found {}", other.kind())),
    }
}

fn symbol(v: &Value, path: &str) -> Result<Option<u32>, StyleError> {
    match v {
        Value::Null => Ok(None),
        _ => Ok(Some(number(v, path, 0.0, u32::MAX as f64)? as u32)),
    }
}

fn unknown<T>(path: &str, key: &str, known: &str) -> Result<T, StyleError> {
    err(path, format!("unknown key \"{key}\" (known: {known})"))
}

impl LayerStyle {
    /// Applies a style object to this style (keys left out keep their value). Nothing changes on an error.
    pub fn apply_json(&mut self, text: &str) -> Result<(), StyleError> {
        if text.len() > MAX_LEN {
            return err("", "a layer style is at most 1 MiB");
        }
        let value = json::parse(text).map_err(|e| StyleError { path: String::new(), message: e.to_string() })?;
        let mut next = self.clone();
        next.apply(&value)?;
        *self = next;
        Ok(())
    }

    fn apply(&mut self, v: &Value) -> Result<(), StyleError> {
        for (key, v) in object(v, "")? {
            let p = key.as_str();
            match p {
                "visible" => self.visible = boolean(v, p)?,
                "min_zoom" => self.min_zoom = number(v, p, 0.0, 24.0)?,
                "max_zoom" => self.max_zoom = number(v, p, 0.0, 24.0)?,
                "above_labels" => self.above_labels = boolean(v, p)?,
                "depth_test" => self.depth_test = boolean(v, p)?,
                "color" => self.color = color(v, p)?,
                "colors" => {
                    let Value::Array(items) = v else { return err(p, "expected an array of colours") };
                    if items.len() > MAX_TOKENS {
                        return err(p, format!("at most {MAX_TOKENS} colours"));
                    }
                    self.colors = items
                        .iter()
                        .enumerate()
                        .map(|(i, c)| color(c, &format!("{p}[{i}]")))
                        .collect::<Result<_, _>>()?;
                }
                "opacity" => self.opacity = number(v, p, 0.0, 1.0)?,
                "width" => self.width = size(v, p)?,
                "radius" => self.radius = size(v, p)?,
                "stroke" => self.stroke = color(v, p)?,
                "stroke_width" => self.stroke_width = number(v, p, 0.0, 64.0)?,
                "selected" => {
                    for (k, v) in object(v, p)? {
                        let q = format!("{p}.{k}");
                        match k.as_str() {
                            "color" => self.selected.color = color(v, &q)?,
                            "stroke" => self.selected.stroke = color(v, &q)?,
                            "width" => self.selected.width = number(v, &q, 0.0, 256.0)?,
                            "radius" => self.selected.radius = number(v, &q, 0.0, 256.0)?,
                            _ => return unknown(p, k, "color, stroke, width, radius"),
                        }
                    }
                }
                "symbol" => self.symbol = symbol(v, p)?,
                "symbols" => {
                    let Value::Array(items) = v else { return err(p, "expected an array of symbol ids") };
                    if items.len() > MAX_TOKENS {
                        return err(p, format!("at most {MAX_TOKENS} symbols"));
                    }
                    self.symbols = items
                        .iter()
                        .enumerate()
                        .map(|(i, s)| symbol(s, &format!("{p}[{i}]")))
                        .collect::<Result<_, _>>()?;
                }
                "anchor" => {
                    self.anchor = match v {
                        Value::String(s) if s == "center" => Anchor::Center,
                        Value::String(s) if s == "bottom" => Anchor::Bottom,
                        _ => return err(p, "expected \"center\" or \"bottom\""),
                    }
                }
                "symbol_scale" => self.symbol_scale = number(v, p, 0.05, 16.0)?,
                "cluster" => {
                    if matches!(v, Value::Bool(false) | Value::Null) {
                        self.cluster = None;
                        continue;
                    }
                    let mut c = self.cluster.clone().unwrap_or_default();
                    if !matches!(v, Value::Bool(true)) {
                        for (k, v) in object(v, p)? {
                            let q = format!("{p}.{k}");
                            match k.as_str() {
                                "radius" => c.radius = number(v, &q, 1.0, 512.0)?,
                                "max_zoom" => c.max_zoom = number(v, &q, 0.0, 22.0)? as u8,
                                "shape" => {
                                    c.ring = match v {
                                        Value::String(s) if s == "disc" => false,
                                        Value::String(s) if s == "ring" => true,
                                        _ => return err(&q, "expected \"disc\" or \"ring\""),
                                    }
                                }
                                "color" => c.color = color(v, &q)?,
                                "text" => c.text = color(v, &q)?,
                                "size" => c.size = number(v, &q, 4.0, 256.0)?,
                                _ => return unknown(p, k, "radius, max_zoom, shape, color, text, size"),
                            }
                        }
                    }
                    self.cluster = Some(c);
                }
                "label" => {
                    for (k, v) in object(v, p)? {
                        let q = format!("{p}.{k}");
                        match k.as_str() {
                            "size" => self.label.size = number(v, &q, 4.0, 64.0)?,
                            "color" => self.label.color = color(v, &q)?,
                            "halo" => self.label.halo = color(v, &q)?,
                            "priority" => {
                                self.label.over = match v {
                                    Value::String(s) if s == "over" => true,
                                    Value::String(s) if s == "under" => false,
                                    _ => return err(&q, "expected \"over\" or \"under\""),
                                }
                            }
                            "min_zoom" => self.label.min_zoom = number(v, &q, 0.0, 24.0)?,
                            _ => return unknown(p, k, "size, color, halo, priority, min_zoom"),
                        }
                    }
                }
                _ => {
                    return unknown(
                        "",
                        p,
                        "visible, min_zoom, max_zoom, above_labels, depth_test, color, colors, opacity, width, radius, \
                         stroke, stroke_width, selected, symbol, symbols, anchor, symbol_scale, cluster, label",
                    );
                }
            }
        }
        Ok(())
    }

    /// Whether the layer is drawn at `zoom`.
    pub fn shown(&self, zoom: f64) -> bool {
        self.visible && self.min_zoom as f64 <= zoom && zoom < self.max_zoom as f64
    }

    /// A feature's colour by its token.
    pub fn token_color(&self, token: u32) -> [u8; 4] {
        self.colors.get(token as usize).copied().unwrap_or(self.color)
    }

    pub fn token_symbol(&self, token: u32) -> Option<u32> {
        self.symbols.get(token as usize).copied().flatten().or(self.symbol)
    }
}

/// `0xRRGGBBAA` → bytes.
pub fn rgba(c: u32) -> [u8; 4] {
    c.to_be_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_changes_and_refuses_mistakes() {
        let mut s = LayerStyle::default();
        s.apply_json(
            r##"{"color": "#f00", "colors": ["#00ff00", "#0000ff80"], "width": [[10, 1], [16, 4]],
                "cluster": {"radius": 40, "shape": "ring"}, "label": {"priority": "over"}, "anchor": "bottom"}"##,
        )
        .unwrap();
        assert_eq!(s.color, [255, 0, 0, 255]);
        assert_eq!(s.token_color(1), [0, 0, 255, 0x80]);
        assert_eq!(s.token_color(7), [255, 0, 0, 255]);
        assert!((s.width.at(13.0) - 2.0).abs() < 1e-4);
        assert!(s.cluster.as_ref().is_some_and(|c| c.ring && c.radius == 40.0 && c.max_zoom == 14));
        assert!(s.label.over && s.anchor == Anchor::Bottom);
        let before = s.clone();
        let e = s.apply_json(r##"{"opacity": 0.5, "colour": "#fff"}"##).unwrap_err();
        assert!(e.to_string().contains("unknown key \"colour\""), "{e}");
        assert_eq!(s, before);
        assert!(s.apply_json(r#"{"width": [[10, 1], [9, 4]]}"#).is_err());
        assert!(s.apply_json(r#"{"opacity": 2}"#).is_err());
        s.apply_json(r#"{"cluster": false}"#).unwrap();
        assert!(s.cluster.is_none());
        assert!(!LayerStyle { visible: true, min_zoom: 5.0, ..LayerStyle::default() }.shown(4.9));
        assert_eq!(rgba(0x11223344), [0x11, 0x22, 0x33, 0x44]);
    }
}
