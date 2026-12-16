// SPDX-License-Identifier: MIT
//! Themes: the whole look of the map as data (JSON, format in `docs/map.md`, "Styles and themes"). A theme names
//! for every feature class its colour, casing, widths by zoom, visibility and zoom range, for labels their size,
//! colour, halo and capitals, for the symbols of points of interest their colours, plus the background and the marker. A theme may `extend` a built-in one or a style
//! added before ([`Library`]) and change only some entries – single classes, or whole groups (all roads, all labels,
//! …). A theme may name a light and a dark member of its pair (`pair`); [`Map::set_appearance`] switches between them.
//!
//! Styles are untrusted input: [`Theme::from_json`] never panics and reports the first problem with its place
//! (`classes.motorway.width[2]: zooms must increase`). Built in: `cigno`, `korvo`, `amtlich`.

use std::fmt;

use birdokulo_map_format::{Class, Icon};

#[cfg(feature = "gpu")]
use crate::Map;
use crate::json::{self, Value};
use crate::style::{self, IconLook, LabelLook, SLOTS};

/// The version of the style format this engine reads (`"birdokulo_style": 1`).
pub const FORMAT_VERSION: f64 = 1.0;
/// Styles longer than this are refused.
pub const MAX_LEN: usize = 256 * 1024;
const MAX_STOPS: usize = 16;
const MAX_ZOOM: f32 = 24.0;
const MAX_WIDTH: f32 = 256.0;
const MAX_EXTENDS: usize = 4;

/// The built-in themes: id, display name, JSON (also in `crates/birdokulo-map/themes/`).
pub const BUILTIN: [(&str, &str, &str); 3] = [
    ("cigno", "cigno", include_str!("../themes/cigno.json")),
    ("korvo", "korvo", include_str!("../themes/korvo.json")),
    ("amtlich", "amtlich", include_str!("../themes/amtlich.json")),
];

/// What kind of feature a class is; decides which properties apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fill,
    Building,
    Line,
    Label,
}

impl Kind {
    pub fn of(class: Class) -> Kind {
        match class as u8 {
            0..8 => Kind::Fill,
            8..16 => Kind::Building,
            16..48 => Kind::Line,
            _ => Kind::Label,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Fill => "fills",
            Kind::Building => "buildings",
            Kind::Line => "lines",
            Kind::Label => "labels",
        }
    }

    /// The properties a class of this kind (or a group of them) may set.
    fn properties(self) -> &'static [&'static str] {
        match self {
            Kind::Fill | Kind::Building => &["color", "visible", "min_zoom", "max_zoom"],
            Kind::Line => &["color", "casing", "width", "casing_width", "dash", "visible", "min_zoom", "max_zoom"],
            Kind::Label => &["color", "halo", "size", "caps", "italic", "visible", "min_zoom", "max_zoom"],
        }
    }
}

/// The name of a class in styles. No wildcard: a new class must be named here.
pub fn class_name(class: Class) -> &'static str {
    match class {
        Class::Residential => "residential",
        Class::Industrial => "industrial",
        Class::Grass => "grass",
        Class::Park => "park",
        Class::Forest => "forest",
        Class::Pitch => "pitch",
        Class::Pedestrian => "pedestrian",
        Class::Water => "water",
        Class::Building => "building",
        Class::BuildingResidential => "building_residential",
        Class::BuildingCommercial => "building_commercial",
        Class::BuildingIndustrial => "building_industrial",
        Class::BuildingPublic => "building_public",
        Class::BuildingReligious => "building_religious",
        Class::BuildingTransport => "building_transport",
        Class::BuildingOutbuilding => "building_outbuilding",
        Class::Stream => "stream",
        Class::Canal => "canal",
        Class::River => "river",
        Class::Coastline => "coastline",
        Class::BoundaryState => "boundary_state",
        Class::BoundaryCountry => "boundary_country",
        Class::Rail => "rail",
        Class::Path => "path",
        Class::Service => "service",
        Class::Minor => "minor",
        Class::Tertiary => "tertiary",
        Class::Secondary => "secondary",
        Class::Primary => "primary",
        Class::Trunk => "trunk",
        Class::Motorway => "motorway",
        Class::PowerLine => "power_line",
        Class::PowerMinorLine => "power_minor_line",
        Class::Pipeline => "pipeline",
        Class::Parcel => "parcel",
        Class::OverlayLine => "overlay",
        Class::State => "state",
        Class::City => "city",
        Class::Town => "town",
        Class::Village => "village",
        Class::Suburb => "suburb",
        Class::Hamlet => "hamlet",
        Class::Station => "station",
        Class::Poi => "poi",
        Class::HouseNumber => "house_number",
        Class::WaterName => "water_name",
        Class::AreaName => "area_name",
        Class::RoadName => "road_name",
        Class::WaterwayName => "waterway_name",
    }
}

/// Groups of classes a theme can style at once, applied before single classes.
const GROUPS: [&str; 6] = ["fills", "buildings", "lines", "roads", "water", "labels"];

fn group_members(group: &str) -> Vec<Class> {
    Class::ALL
        .into_iter()
        .filter(|c| match group {
            "roads" => (Class::Minor as u8..=Class::Motorway as u8).contains(&(*c as u8)),
            "water" => matches!(c, Class::Stream | Class::Canal | Class::River),
            _ => Kind::of(*c).name() == group,
        })
        .collect()
}

/// The name of a symbol in styles (`symbols.icons`); `None` has none.
pub fn icon_name(icon: Icon) -> Option<&'static str> {
    Some(match icon {
        Icon::None => return None,
        Icon::Station => "station",
        Icon::Halt => "halt",
        Icon::Stop => "stop",
        Icon::School => "school",
        Icon::Hospital => "hospital",
        Icon::Pharmacy => "pharmacy",
        Icon::TownHall => "town_hall",
        Icon::Church => "church",
        Icon::Worship => "worship",
        Icon::Museum => "museum",
        Icon::Park => "park",
        Icon::Food => "food",
        Icon::Cafe => "cafe",
        Icon::Shop => "shop",
        Icon::Hotel => "hotel",
        Icon::Culture => "culture",
        Icon::Attraction => "attraction",
        Icon::University => "university",
        Icon::Sport => "sport",
        Icon::Police => "police",
    })
}

/// Groups of symbols a theme can colour at once (`symbols.groups`), applied before single symbols, in this order.
pub const SYMBOL_GROUPS: [&str; 11] = [
    "all",
    "transport",
    "food_and_drink",
    "shopping",
    "stays",
    "culture_and_sights",
    "education",
    "health",
    "nature_and_sport",
    "public_services",
    "places_of_worship",
];

/// The symbols of a group (see [`SYMBOL_GROUPS`]).
pub fn symbol_group_members(group: &str) -> Vec<Icon> {
    Icon::ALL
        .into_iter()
        .filter(|i| match group {
            "all" => *i != Icon::None,
            "transport" => matches!(i, Icon::Station | Icon::Halt | Icon::Stop),
            "food_and_drink" => matches!(i, Icon::Food | Icon::Cafe),
            "shopping" => matches!(i, Icon::Shop),
            "stays" => matches!(i, Icon::Hotel),
            "culture_and_sights" => matches!(i, Icon::Museum | Icon::Culture | Icon::Attraction),
            "education" => matches!(i, Icon::School | Icon::University),
            "health" => matches!(i, Icon::Hospital | Icon::Pharmacy),
            "nature_and_sport" => matches!(i, Icon::Park | Icon::Sport),
            "public_services" => matches!(i, Icon::TownHall | Icon::Police),
            "places_of_worship" => matches!(i, Icon::Church | Icon::Worship),
            _ => false,
        })
        .collect()
}

const SYMBOL_PROPERTIES: [&str; 3] = ["background", "color", "halo"];

/// The resolved colours of one symbol (since 0.2.4).
#[derive(Clone, Debug, PartialEq)]
pub struct SymbolLook {
    /// The disc or square behind the symbol; with stops, the colour of the first stop.
    pub background: [f32; 4],
    pub background_stops: ColorStops,
    /// The symbol drawn on it (white unless the theme says otherwise).
    pub color: [f32; 4],
    pub color_stops: ColorStops,
    /// The halo around the background; `None`: the halo of the name's label class (as before 0.2.4).
    pub halo: Option<[f32; 4]>,
}

impl SymbolLook {
    /// The built-in colours of a symbol (before 0.2.4 the same in every theme).
    pub fn builtin(icon: Icon) -> SymbolLook {
        let hex = style::default_symbol_background(icon);
        let channel = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.0;
        SymbolLook {
            background: [channel(16), channel(8), channel(0), 1.0],
            background_stops: Vec::new(),
            color: [1.0; 4],
            color_stops: Vec::new(),
            halo: None,
        }
    }
}

/// `(zoom, colour)` stops: sRGB, straight alpha, `0..1`.
pub type ColorStops = Vec<(f32, [f32; 4])>;

/// The resolved look of one class. Not every field applies to every kind (see [`Kind`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// sRGB, straight alpha, `0..1`; with colour stops, the colour of the first stop.
    pub color: [f32; 4],
    /// `(zoom, colour)` stops (since 0.2.3), interpolated linearly in sRGB, constant outside; empty: `color` at
    /// every zoom.
    pub color_stops: ColorStops,
    pub casing: [f32; 4],
    /// Stops for the casing, as for `color_stops`.
    pub casing_stops: ColorStops,
    /// `(zoom, logical pixels)` stops, interpolated exponentially.
    pub width: Vec<(f32, f32)>,
    /// Casing beyond the line on each side, same stops.
    pub casing_width: Vec<(f32, f32)>,
    /// Lines: a dash and the gap after it in logical pixels (at integer zoom levels), `[0, 0]` solid. Only the
    /// line is dashed; its casing stays solid (so a white dashed line on a dark casing draws a railway).
    pub dash: [f32; 2],
    pub visible: bool,
    /// Shown while `min_zoom <= zoom < max_zoom`.
    pub min_zoom: f32,
    pub max_zoom: f32,
    /// Labels: size in logical pixels, halo colour, capitals with spacing.
    pub size: f32,
    pub halo: [f32; 4],
    pub caps: bool,
    /// Labels: slanted (an oblique drawn from the upright face; since 0.2.3).
    pub italic: bool,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            color: [0.0, 0.0, 0.0, 1.0],
            color_stops: Vec::new(),
            casing: [0.0, 0.0, 0.0, 1.0],
            casing_stops: Vec::new(),
            width: Vec::new(),
            casing_width: Vec::new(),
            dash: [0.0, 0.0],
            visible: true,
            min_zoom: 0.0,
            max_zoom: MAX_ZOOM,
            size: 12.0,
            halo: [1.0, 1.0, 1.0, 0.9],
            caps: false,
            italic: false,
        }
    }
}

impl Look {
    /// Whether the class is drawn at this zoom.
    pub fn shown(&self, zoom: f32) -> bool {
        self.visible && zoom >= self.min_zoom && zoom < self.max_zoom
    }

    /// The colour at this zoom.
    pub fn color_at(&self, zoom: f32) -> [f32; 4] {
        color_at(&self.color_stops, self.color, zoom)
    }

    /// The casing colour at this zoom.
    pub fn casing_at(&self, zoom: f32) -> [f32; 4] {
        color_at(&self.casing_stops, self.casing, zoom)
    }
}

/// A colour from `(zoom, colour)` stops: linear between stops, constant outside; `fixed` without stops.
fn color_at(stops: &[(f32, [f32; 4])], fixed: [f32; 4], zoom: f32) -> [f32; 4] {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return fixed };
    if zoom <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let ((z0, c0), (z1, c1)) = (w[0], w[1]);
        if zoom <= z1 {
            let t = (zoom - z0) / (z1 - z0);
            return std::array::from_fn(|i| c0[i] + (c1[i] - c0[i]) * t);
        }
    }
    last.1
}

/// A complete, valid theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    id: String,
    name: String,
    background: [f32; 4],
    marker: [f32; 4],
    marker_halo: [f32; 4],
    /// How much buildings show the colours mapped in the data (`building:colour`) instead of
    /// the theme's: 0 = theme colours only, 1 = data colours as mapped.
    data_colours: f32,
    /// Building outlines (eaves, corners, ridges): their colour and how far they take it on (0 = none).
    edges: f32,
    edge_color: [f32; 4],
    /// How dark the shadows of buildings are (0 = none, 1 = black).
    shadows: f32,
    /// Lit windows on the walls (a night look): their colour and how many of them are lit (0 = none).
    windows: f32,
    window_color: [f32; 4],
    /// How strongly slopes facing away from the light (north-west) darken the ground: 0 = not at all.
    hillshade: f32,
    looks: Vec<Look>,
    /// Colours of the point symbols, by [`Icon`] (since 0.2.4).
    symbols: Vec<SymbolLook>,
    /// The ids of the light and the dark member of this theme's pair (not inherited through `extends`).
    pair: Option<(String, String)>,
}

impl Default for Theme {
    fn default() -> Theme {
        Theme::builtin("cigno").expect("the built-in themes are valid (tested)")
    }
}

/// Why a style was refused: where (a path like `classes.motorway.width[2]`, or a line and column for syntax
/// errors) and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleError {
    pub path: String,
    pub message: String,
}

impl fmt::Display for StyleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() { f.write_str(&self.message) } else { write!(f, "{}: {}", self.path, self.message) }
    }
}

impl std::error::Error for StyleError {}

fn err<T>(path: &str, message: impl Into<String>) -> Result<T, StyleError> {
    Err(StyleError { path: path.to_owned(), message: message.into() })
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() { key.to_owned() } else { format!("{path}.{key}") }
}

fn number(v: &Value, path: &str, lo: f32, hi: f32) -> Result<f32, StyleError> {
    match v {
        Value::Number(n) if (lo as f64..=hi as f64).contains(n) => Ok(*n as f32),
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

fn string<'a>(v: &'a Value, path: &str) -> Result<&'a str, StyleError> {
    match v {
        Value::String(s) => Ok(s),
        other => err(path, format!("expected a string, found {}", other.kind())),
    }
}

fn object<'a>(v: &'a Value, path: &str) -> Result<&'a [(String, Value)], StyleError> {
    match v {
        Value::Object(m) => Ok(m),
        other => err(path, format!("expected an object, found {}", other.kind())),
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` → sRGB `0..1`.
pub fn parse_color(s: &str) -> Option<[f32; 4]> {
    let hex = s.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nibble = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok();
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let rgba: [u8; 4] = match hex.len() {
        3 => [nibble(0)? * 17, nibble(1)? * 17, nibble(2)? * 17, 255],
        6 => [byte(0)?, byte(2)?, byte(4)?, 255],
        8 => [byte(0)?, byte(2)?, byte(4)?, byte(6)?],
        _ => return None,
    };
    Some(rgba.map(|c| c as f32 / 255.0))
}

fn color(v: &Value, path: &str) -> Result<[f32; 4], StyleError> {
    let s = string(v, path)?;
    parse_color(s).map_or_else(|| err(path, format!("\"{s}\" is not a colour (#rgb, #rrggbb or #rrggbbaa)")), Ok)
}

/// A colour, or `[[zoom, colour], …]` stops (zooms strictly increasing): the colour (the first stop's) and the stops
/// (empty for a single colour).
fn paint(v: &Value, path: &str) -> Result<([f32; 4], ColorStops), StyleError> {
    let Value::Array(items) = v else { return Ok((color(v, path)?, Vec::new())) };
    if items.is_empty() {
        return err(path, "expected a colour or [[zoom, colour], …] with at least one stop");
    }
    if items.len() > MAX_STOPS {
        return err(path, format!("at most {MAX_STOPS} stops"));
    }
    let mut out: Vec<(f32, [f32; 4])> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let p = format!("{path}[{i}]");
        let pair = match item {
            Value::Array(pair) if pair.len() == 2 => pair,
            _ => return err(&p, "expected [zoom, colour]"),
        };
        let zoom = number(&pair[0], &format!("{p}[0]"), 0.0, MAX_ZOOM)?;
        let c = color(&pair[1], &format!("{p}[1]"))?;
        if out.last().is_some_and(|(z, _)| zoom <= *z) {
            return err(&p, "zooms must increase from stop to stop");
        }
        out.push((zoom, c));
    }
    Ok((out[0].1, out))
}

fn stops(v: &Value, path: &str) -> Result<Vec<(f32, f32)>, StyleError> {
    let Value::Array(items) = v else { return err(path, format!("expected [[zoom, width], …], found {}", v.kind())) };
    if items.len() > MAX_STOPS {
        return err(path, format!("at most {MAX_STOPS} stops"));
    }
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let p = format!("{path}[{i}]");
        let pair = match item {
            Value::Array(pair) if pair.len() == 2 => pair,
            _ => return err(&p, "expected [zoom, width]"),
        };
        let zoom = number(&pair[0], &format!("{p}[0]"), 0.0, MAX_ZOOM)?;
        let width = number(&pair[1], &format!("{p}[1]"), 0.0, MAX_WIDTH)?;
        if out.last().is_some_and(|(z, _)| zoom <= *z) {
            return err(&p, "zooms must increase from stop to stop");
        }
        out.push((zoom, width));
    }
    Ok(out)
}

/// A dash pattern: `[dash, gap]` in logical pixels (each 0–256; both above 0 for dashes, `[0, 0]` or `[]` solid).
fn dash(v: &Value, path: &str) -> Result<[f32; 2], StyleError> {
    let Value::Array(items) = v else { return err(path, format!("expected [dash, gap], found {}", v.kind())) };
    match items.as_slice() {
        [] => Ok([0.0, 0.0]),
        [on, off] => {
            let on = number(on, &format!("{path}[0]"), 0.0, MAX_WIDTH)?;
            let off = number(off, &format!("{path}[1]"), 0.0, MAX_WIDTH)?;
            if (on > 0.0) != (off > 0.0) {
                return err(path, "dash and gap must both be above 0 (or both 0: solid)");
            }
            Ok([on, off])
        }
        _ => err(path, "expected [dash, gap]"),
    }
}

/// Applies one class or group entry to the looks of `classes` (all of kind `kind`).
fn apply(looks: &mut [Look], classes: &[Class], kind: Kind, entry: &Value, path: &str) -> Result<(), StyleError> {
    for (key, v) in object(entry, path)? {
        let p = join(path, key);
        if !kind.properties().contains(&key.as_str()) {
            let what = if [
                "color",
                "casing",
                "width",
                "casing_width",
                "dash",
                "halo",
                "size",
                "caps",
                "italic",
                "visible",
                "min_zoom",
                "max_zoom",
            ]
            .contains(&key.as_str())
            {
                format!("does not apply to {}", kind.name())
            } else {
                "unknown property".to_owned()
            };
            return err(&p, format!("{what} (allowed: {})", kind.properties().join(", ")));
        }
        for class in classes {
            let look = &mut looks[*class as usize];
            match key.as_str() {
                "color" => (look.color, look.color_stops) = paint(v, &p)?,
                "casing" => (look.casing, look.casing_stops) = paint(v, &p)?,
                "halo" => look.halo = color(v, &p)?,
                "width" => look.width = stops(v, &p)?,
                "casing_width" => look.casing_width = stops(v, &p)?,
                "dash" => look.dash = dash(v, &p)?,
                "visible" => look.visible = boolean(v, &p)?,
                "min_zoom" => look.min_zoom = number(v, &p, 0.0, MAX_ZOOM)?,
                "max_zoom" => look.max_zoom = number(v, &p, 0.0, MAX_ZOOM)?,
                "size" => look.size = number(v, &p, 4.0, 64.0)?,
                "caps" => look.caps = boolean(v, &p)?,
                "italic" => look.italic = boolean(v, &p)?,
                _ => unreachable!("checked against Kind::properties"),
            }
        }
    }
    Ok(())
}

/// Applies one `symbols.groups` or `symbols.icons` entry to the looks of `icons`.
fn apply_symbol(symbols: &mut [SymbolLook], icons: &[Icon], entry: &Value, path: &str) -> Result<(), StyleError> {
    for (key, v) in object(entry, path)? {
        let p = join(path, key);
        for icon in icons {
            let s = &mut symbols[*icon as usize];
            match key.as_str() {
                "background" => (s.background, s.background_stops) = paint(v, &p)?,
                "color" => (s.color, s.color_stops) = paint(v, &p)?,
                "halo" => s.halo = Some(color(v, &p)?),
                _ => return err(&p, format!("unknown property (allowed: {})", SYMBOL_PROPERTIES.join(", "))),
            }
        }
    }
    Ok(())
}

impl Theme {
    /// A built-in theme by id (`cigno`, `korvo`, `amtlich`).
    pub fn builtin(id: &str) -> Option<Theme> {
        Self::builtin_json(id)
            .map(|json| Self::parse(json, 0, &Library::default()).expect("the built-in themes are valid (tested)"))
    }

    /// The JSON of a built-in theme – a starting point for one's own.
    pub fn builtin_json(id: &str) -> Option<&'static str> {
        BUILTIN.iter().find(|(i, _, _)| *i == id).map(|(_, _, json)| *json)
    }

    /// Ids of the built-in themes.
    pub fn builtin_ids() -> impl Iterator<Item = &'static str> {
        BUILTIN.iter().map(|(id, _, _)| *id)
    }

    /// Reads a style (untrusted): checks syntax, every key and value, and the result as a whole. `extends` may name
    /// a built-in theme only; [`Library::parse`] also resolves styles added before.
    pub fn from_json(text: &str) -> Result<Theme, StyleError> {
        Self::parse(text, 0, &Library::default())
    }

    fn parse(text: &str, depth: usize, library: &Library) -> Result<Theme, StyleError> {
        if text.len() > MAX_LEN {
            return err("", format!("style longer than {} KiB", MAX_LEN / 1024));
        }
        let root = json::parse(text)
            .map_err(|e| StyleError { path: String::new(), message: format!("JSON syntax error at {e}") })?;
        let members = object(&root, "")?;
        let get = |key: &str| members.iter().find(|(k, _)| k == key).map(|(_, v)| v);

        for (key, _) in members {
            if ![
                "$schema",
                "birdokulo_style",
                "id",
                "name",
                "description",
                "extends",
                "pair",
                "background",
                "marker",
                "buildings",
                "terrain",
                "groups",
                "classes",
                "symbols",
            ]
            .contains(&key.as_str())
            {
                return err(key, "unknown property");
            }
        }
        match get("birdokulo_style") {
            None => return err("birdokulo_style", format!("missing (this engine reads version {FORMAT_VERSION})")),
            Some(Value::Number(n)) if *n == FORMAT_VERSION => {}
            Some(Value::Number(n)) => {
                return err("birdokulo_style", format!("version {n} is not supported (only {FORMAT_VERSION})"));
            }
            Some(v) => return err("birdokulo_style", format!("expected a number, found {}", v.kind())),
        }

        // The base: a built-in theme, or nothing (then every class needs a colour).
        let mut set = [false; SLOTS];
        let mut theme = match get("extends") {
            Some(v) => {
                let id = string(v, "extends")?;
                let json = library.json(id).map_or_else(
                    || {
                        err(
                            "extends",
                            format!(
                                "\"{id}\" is neither a built-in theme ({}) nor a style added before",
                                Self::builtin_ids().collect::<Vec<_>>().join(", ")
                            ),
                        )
                    },
                    Ok,
                )?;
                if depth >= MAX_EXTENDS {
                    return err("extends", "too many levels");
                }
                set = [true; SLOTS];
                let mut base = Self::parse(json, depth + 1, library)?;
                base.pair = None;
                base
            }
            None => Theme {
                id: String::new(),
                name: String::new(),
                background: [0.0; 4],
                marker: [0.82, 0.23, 0.18, 1.0],
                marker_halo: [1.0; 4],
                data_colours: 0.0,
                edges: 0.0,
                edge_color: [0.0, 0.0, 0.0, 1.0],
                shadows: 0.0,
                windows: 0.0,
                window_color: [1.0, 0.851, 0.549, 1.0],
                hillshade: 0.5,
                looks: vec![Look::default(); SLOTS],
                symbols: Icon::ALL.iter().map(|i| SymbolLook::builtin(*i)).collect(),
                pair: None,
            },
        };
        let has_base = get("extends").is_some();
        theme.id = match get("id") {
            Some(v) => string(v, "id")?.to_owned(),
            None => "custom".to_owned(),
        };
        theme.name = match get("name") {
            Some(v) => string(v, "name")?.to_owned(),
            None => theme.id.clone(),
        };
        if let Some(v) = get("description") {
            string(v, "description")?;
        }
        if let Some(v) = get("$schema") {
            string(v, "$schema")?;
        }
        if let Some(v) = get("pair") {
            let (mut light, mut dark) = (None, None);
            for (key, v) in object(v, "pair")? {
                let p = join("pair", key);
                let id = string(v, &p)?;
                if id.is_empty() {
                    return err(&p, "empty id");
                }
                match key.as_str() {
                    "light" => light = Some(id.to_owned()),
                    "dark" => dark = Some(id.to_owned()),
                    _ => return err(&p, "unknown property (allowed: light, dark)"),
                }
            }
            match (light, dark) {
                (Some(l), Some(d)) => theme.pair = Some((l, d)),
                _ => return err("pair", "needs both light and dark"),
            }
        }
        match get("background") {
            Some(v) => theme.background = color(v, "background")?,
            None if !has_base => return err("background", "missing (a theme that extends none needs one)"),
            None => {}
        }
        if let Some(v) = get("marker") {
            for (key, v) in object(v, "marker")? {
                let p = join("marker", key);
                match key.as_str() {
                    "color" => theme.marker = color(v, &p)?,
                    "halo" => theme.marker_halo = color(v, &p)?,
                    _ => return err(&p, "unknown property (allowed: color, halo)"),
                }
            }
        }
        if let Some(v) = get("buildings") {
            for (key, v) in object(v, "buildings")? {
                let p = join("buildings", key);
                match key.as_str() {
                    "data_colours" => theme.data_colours = number(v, &p, 0.0, 1.0)?,
                    "edges" => theme.edges = number(v, &p, 0.0, 1.0)?,
                    "edge_color" => theme.edge_color = color(v, &p)?,
                    "shadows" => theme.shadows = number(v, &p, 0.0, 1.0)?,
                    "windows" => theme.windows = number(v, &p, 0.0, 1.0)?,
                    "window_color" => theme.window_color = color(v, &p)?,
                    _ => {
                        return err(
                            &p,
                            "unknown property (allowed: data_colours, edges, edge_color, shadows, windows, \
                             window_color)",
                        );
                    }
                }
            }
        }
        if let Some(v) = get("terrain") {
            for (key, v) in object(v, "terrain")? {
                let p = join("terrain", key);
                match key.as_str() {
                    "hillshade" => theme.hillshade = number(v, &p, 0.0, 1.0)?,
                    _ => return err(&p, "unknown property (allowed: hillshade)"),
                }
            }
        }
        if let Some(v) = get("groups") {
            for (group, entry) in object(v, "groups")? {
                let p = join("groups", group);
                if !GROUPS.contains(&group.as_str()) {
                    return err(&p, format!("unknown group (groups: {})", GROUPS.join(", ")));
                }
                let members = group_members(group);
                let kind = Kind::of(members[0]);
                apply(&mut theme.looks, &members, kind, entry, &p)?;
                if object(entry, &p)?.iter().any(|(k, _)| k == "color") {
                    members.iter().for_each(|c| set[*c as usize] = true);
                }
            }
        }
        if let Some(v) = get("classes") {
            for (name, entry) in object(v, "classes")? {
                let p = join("classes", name);
                let Some(class) = Class::ALL.into_iter().find(|c| class_name(*c) == name) else {
                    return err(&p, "unknown class (see docs/map.md, \"Styles and themes\")");
                };
                apply(&mut theme.looks, &[class], Kind::of(class), entry, &p)?;
                if object(entry, &p)?.iter().any(|(k, _)| k == "color") {
                    set[class as usize] = true;
                }
            }
        }
        if let Some(v) = get("symbols") {
            let members = object(v, "symbols")?;
            if let Some((key, _)) = members.iter().find(|(k, _)| k != "groups" && k != "icons") {
                return err(&join("symbols", key), "unknown property (allowed: groups, icons)");
            }
            // Groups before single symbols, whatever order they are written in.
            for key in ["groups", "icons"] {
                let Some((_, v)) = members.iter().find(|(k, _)| k == key) else { continue };
                let p = join("symbols", key);
                match key {
                    "groups" => {
                        // Applied in the order of SYMBOL_GROUPS ("all" first), whatever order they are written in.
                        let entries = object(v, &p)?;
                        for (group, _) in entries {
                            if !SYMBOL_GROUPS.contains(&group.as_str()) {
                                return err(
                                    &join(&p, group),
                                    format!("unknown group (groups: {})", SYMBOL_GROUPS.join(", ")),
                                );
                            }
                        }
                        for group in SYMBOL_GROUPS {
                            if let Some((_, entry)) = entries.iter().find(|(g, _)| g == group) {
                                apply_symbol(
                                    &mut theme.symbols,
                                    &symbol_group_members(group),
                                    entry,
                                    &join(&p, group),
                                )?;
                            }
                        }
                    }
                    "icons" => {
                        for (name, entry) in object(v, &p)? {
                            let pi = join(&p, name);
                            let Some(icon) = Icon::ALL.into_iter().find(|i| icon_name(*i) == Some(name.as_str()))
                            else {
                                return err(&pi, "unknown symbol (see docs/map.md, \"Styles and themes\")");
                            };
                            apply_symbol(&mut theme.symbols, &[icon], entry, &pi)?;
                        }
                    }
                    _ => unreachable!("checked above"),
                }
            }
        }
        // The whole: every class coloured, zoom ranges the right way round.
        for class in Class::ALL {
            let look = &theme.looks[class as usize];
            let p = join("classes", class_name(class));
            if !set[class as usize] {
                return err(&p, "no colour (a theme that extends none must colour every class)");
            }
            if look.min_zoom > look.max_zoom {
                return err(&p, format!("min_zoom {} is above max_zoom {}", look.min_zoom, look.max_zoom));
            }
        }
        Ok(theme)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The ids of the light and the dark member of this theme's pair, if it names one.
    pub fn pair(&self) -> Option<(&str, &str)> {
        self.pair.as_ref().map(|(l, d)| (l.as_str(), d.as_str()))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The background colour (sRGB `0..1`) – hosts may match their own controls to it.
    pub fn background(&self) -> [f32; 4] {
        self.background
    }

    /// Whether the background is dark (relative luminance below 0.4): a hint for hosts' controls.
    pub fn is_dark(&self) -> bool {
        let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let [r, g, b, _] = self.background;
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b) < 0.4
    }

    pub fn look(&self, class: Class) -> &Look {
        &self.looks[class as usize]
    }

    /// How a label of this class is drawn at this zoom, or `None` if the theme hides it there.
    pub fn label(&self, class: Class, zoom: f32) -> Option<LabelLook> {
        let l = self.look(class);
        l.shown(zoom).then(|| LabelLook {
            size: l.size,
            color: to_u8(l.color_at(zoom)),
            halo: to_u8(l.halo),
            caps: l.caps,
            italic: l.italic,
        })
    }

    /// The resolved colours of a symbol.
    pub fn symbol_look(&self, icon: Icon) -> &SymbolLook {
        &self.symbols[icon as usize]
    }

    /// How a point symbol is drawn at this zoom (since 0.2.4: colours from the theme).
    pub fn symbol(&self, icon: Icon, zoom: f32) -> IconLook {
        let s = self.symbol_look(icon);
        IconLook {
            size: style::icon_size(icon),
            background: to_u8(color_at(&s.background_stops, s.background, zoom)),
            symbol: to_u8(color_at(&s.color_stops, s.color, zoom)),
            halo: s.halo.map(to_u8),
        }
    }

    /// Mix of data colours into building colours (0 = theme colours only, 1 = as mapped).
    pub fn data_colours(&self) -> f32 {
        self.data_colours
    }

    /// Overrides the mix of data colours (clamped to 0..1; not finite = 1).
    pub fn set_data_colours(&mut self, mix: f32) {
        self.data_colours = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
    }

    /// Building outlines: colour and strength (0 = none).
    pub fn edges(&self) -> ([f32; 4], f32) {
        (self.edge_color, self.edges)
    }

    /// Darkness of building shadows (0 = none).
    pub fn shadows(&self) -> f32 {
        self.shadows
    }

    /// Lit windows: colour and share (0 = none).
    pub fn windows(&self) -> ([f32; 4], f32) {
        (self.window_color, self.windows)
    }

    /// How strongly slopes facing away from the light darken the ground (0 to 1).
    pub fn hillshade(&self) -> f32 {
        self.hillshade
    }

    /// The marker's colour and halo.
    pub fn marker(&self) -> ([u8; 4], [u8; 4]) {
        (to_u8(self.marker), to_u8(self.marker_halo))
    }
}

/// Styles of one's own, by id, that later styles may `extend` and a map may switch to by id (besides the built-in
/// themes). Each is checked when it is added; it may extend a built-in theme or a style added before it.
#[derive(Clone, Debug, Default)]
pub struct Library {
    styles: Vec<(String, String)>,
}

/// The most styles a library keeps (styles are untrusted; each may be 256 KiB).
pub const MAX_STYLES: usize = 64;

impl Library {
    /// Checks a style and keeps it under its `id` (required, not a built-in id); a style of the same id is
    /// replaced. Returns the theme.
    /// A style cannot extend itself; a cycle through several styles (possible by replacing one) ends at the depth
    /// limit when a theme is resolved.
    pub fn add(&mut self, json: &str) -> Result<Theme, StyleError> {
        let theme = self.parse(json)?;
        let id = theme.id().to_owned();
        let members = match json::parse(json) {
            Ok(Value::Object(m)) => m,
            _ => Vec::new(),
        };
        let explicit = members.iter().any(|(k, _)| k == "id");
        if members.iter().any(|(k, v)| k == "extends" && *v == Value::String(id.clone())) {
            return err("extends", "a style cannot extend itself");
        }
        if !explicit {
            return err("id", "missing (a style added to the library needs an id)");
        }
        if Theme::builtin_json(&id).is_some() {
            return err("id", format!("\"{id}\" is a built-in theme"));
        }
        let full = self.styles.len() >= MAX_STYLES;
        match self.styles.iter_mut().find(|(i, _)| *i == id) {
            Some(entry) => entry.1 = json.to_owned(),
            None if full => return err("", format!("more than {MAX_STYLES} styles")),
            None => self.styles.push((id, json.to_owned())),
        }
        Ok(theme)
    }

    /// Reads a style (untrusted) whose `extends` may name a built-in theme or a style of this library.
    pub fn parse(&self, json: &str) -> Result<Theme, StyleError> {
        Theme::parse(json, 0, self)
    }

    /// A built-in theme or a style of this library, by id.
    pub fn theme(&self, id: &str) -> Option<Theme> {
        Theme::builtin(id).or_else(|| self.json(id).and_then(|json| self.parse(json).ok()))
    }

    /// Ids of the styles added (not the built-in ones), in the order they were added.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.styles.iter().map(|(id, _)| id.as_str())
    }

    fn json(&self, id: &str) -> Option<&str> {
        Theme::builtin_json(id).or_else(|| self.styles.iter().find(|(i, _)| i == id).map(|(_, j)| j.as_str()))
    }
}

fn to_u8(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[cfg(feature = "gpu")]
impl Map {
    /// Switches to another theme; the next frame draws with it (no tiles are fetched again).
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.state.dirty = true;
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// The styles of one's own this map knows (for `extends` and [`Map::set_theme_id`]).
    pub fn styles(&self) -> &Library {
        &self.styles
    }

    /// Adds a style of one's own to the map's library (it needs an `id`), without switching to it. Returns its id.
    pub fn add_style(&mut self, json: &str) -> Result<String, StyleError> {
        self.styles.add(json).map(|t| t.id().to_owned())
    }

    /// Reads a style (its `extends` may name a style added before) and switches to it.
    pub fn load_style(&mut self, json: &str) -> Result<(), StyleError> {
        let theme = self.styles.parse(json)?;
        self.set_theme(theme);
        Ok(())
    }

    /// Switches to a built-in theme or a style added before, by id; false if there is none.
    pub fn set_theme_id(&mut self, id: &str) -> bool {
        match self.styles.theme(id) {
            Some(theme) => {
                self.set_theme(theme);
                true
            }
            None => false,
        }
    }

    /// Light or dark appearance (the system's, say): switches to that member of the current theme's pair. Returns
    /// whether the theme changed (false: no pair, or already that member); an error if the pair names an id that
    /// is neither built in nor added.
    pub fn set_appearance(&mut self, dark: bool) -> Result<bool, StyleError> {
        let Some((light, dark_id)) = self.theme.pair() else { return Ok(false) };
        let id = if dark { dark_id } else { light }.to_owned();
        if id == self.theme.id() {
            return Ok(false);
        }
        let pair = self.theme.pair.clone();
        let mut theme = self.styles.theme(&id).ok_or_else(|| StyleError {
            path: "pair".to_owned(),
            message: format!("\"{id}\" is neither a built-in theme nor a style added before"),
        })?;
        // The member keeps the pair, even if it names none itself: switching back works.
        if theme.pair.is_none() {
            theme.pair = pair;
        }
        self.set_theme(theme);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::StyleTable;

    #[test]
    fn builtins_are_valid_and_differ() {
        let themes: Vec<Theme> = Theme::builtin_ids().map(|id| Theme::builtin(id).unwrap()).collect();
        for (t, (id, name, _)) in themes.iter().zip(BUILTIN) {
            assert_eq!((t.id(), t.name()), (id, name));
        }
        let dark: Vec<bool> = themes.iter().map(Theme::is_dark).collect();
        assert_eq!(dark, [false, true, false]);
        for (i, a) in themes.iter().enumerate() {
            assert!(themes[i + 1..].iter().all(|b| a != b));
        }
        // Sun shadows in the light and the dark theme; lit windows only in styles of one's own.
        assert!(themes[0].shadows() > 0.0 && themes[1].shadows() > 0.0);
        assert!(themes.iter().all(|t| t.windows().1 == 0.0));
        assert!(Theme::builtin("nope").is_none());
    }

    /// `cigno` is the look the engine had in code before themes (values copied from it).
    #[test]
    fn light_is_the_old_look() {
        let t = Theme::default();
        let road = [(10.0, 0.0), (12.0, 1.5), (18.0, 3.0)];
        let l = t.look(Class::Motorway);
        assert_eq!(l.color, parse_color("#e58f98").unwrap());
        assert_eq!(l.casing, parse_color("#b75a66").unwrap());
        assert_eq!(l.width, vec![(5.0, 0.9), (8.0, 1.6), (12.0, 3.5), (14.0, 7.0), (18.0, 24.0)]);
        assert_eq!(l.casing_width, road);
        assert_eq!(t.look(Class::BuildingResidential).color, parse_color("#ebe2d4").unwrap());
        assert_eq!(t.look(Class::Rail).casing_width, vec![]);
        assert_eq!(t.background(), parse_color("#f4f2ee").unwrap());
        let city = t.label(Class::City, 10.0).unwrap();
        assert_eq!(
            (city.size, city.color, city.halo, city.caps),
            (17.0, [0x22, 0x22, 0x22, 0xff], [0xff, 0xff, 0xff, 0xe6], false)
        );
        let state = t.label(Class::State, 6.0).unwrap();
        assert_eq!((state.size, state.color, state.caps), (13.0, [0x7a, 0x66, 0x88, 0xff], true));
        assert_eq!(t.label(Class::Hamlet, 15.0).unwrap().size, 11.5);
        assert_eq!(t.marker(), ([0xd0, 0x3a, 0x2f, 0xff], [0xff; 4]));
    }

    #[test]
    fn extends_and_groups() {
        let t = Theme::from_json(
            r##"{"birdokulo_style": 1, "name": "mine", "extends": "cigno",
                "groups": {"roads": {"casing": "#000"}, "labels": {"halo": "#00000080"}},
                "classes": {"motorway": {"color": "#0000ff", "width": [[5, 1], [18, 30]]}, "forest": {"visible": false},
                            "city": {"min_zoom": 6, "max_zoom": 12}}}"##,
        )
        .unwrap();
        assert_eq!((t.id(), t.name()), ("custom", "mine"));
        assert_eq!(t.look(Class::Motorway).color, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(t.look(Class::Minor).casing, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(t.look(Class::Minor).color, Theme::default().look(Class::Minor).color);
        assert_eq!(t.label(Class::Town, 9.0).unwrap().halo, [0, 0, 0, 0x80]);
        assert!(t.label(Class::City, 5.0).is_none() && t.label(Class::City, 6.0).is_some());
        assert!(t.label(Class::City, 12.0).is_none());
        assert_eq!(t.data_colours(), 0.0);
        assert_eq!(StyleTable::at(&t, 14.0, 1.0).data_colour_mix, 0.0);
        let none =
            Theme::from_json(r#"{"birdokulo_style": 1, "extends": "amtlich", "buildings": {"data_colours": 0.25}}"#);
        assert_eq!(none.unwrap().data_colours(), 0.25);
        assert_eq!(Theme::builtin("amtlich").unwrap().data_colours(), 0.0);
        let table = StyleTable::at(&t, 14.0, 1.0);
        assert_eq!(table.color[Class::Forest as usize][3], 0.0);
        assert!((StyleTable::at(&t, 18.0, 2.0).width[Class::Motorway as usize][0] - 60.0).abs() < 1e-4);
    }

    #[test]
    fn refuses_bad_styles_with_a_place() {
        let base = r#""birdokulo_style": 1, "extends": "cigno""#;
        let cases = [
            ("{", "JSON syntax error at line 1, column 2"),
            ("[]", "expected an object"),
            (r#"{"extends": "cigno"}"#, "birdokulo_style: missing"),
            (r#"{"birdokulo_style": 2}"#, "birdokulo_style: version"),
            (&format!(r#"{{{base}, "colour": 1}}"#), "colour: unknown property"),
            (&format!(r#"{{{base}, "extends": "x"}}"#), "JSON syntax error"), // duplicate key
            (r#"{"birdokulo_style": 1, "extends": "none"}"#, "extends: \"none\" is neither a built-in theme"),
            (&format!(r#"{{{base}, "background": "red"}}"#), "background: \"red\" is not a colour"),
            (&format!(r##"{{{base}, "background": "#12345"}}"##), "is not a colour"),
            (&format!(r#"{{{base}, "classes": {{"motorways": {{}}}}}}"#), "classes.motorways: unknown class"),
            (
                &format!(r#"{{{base}, "classes": {{"forest": {{"width": []}}}}}}"#),
                "classes.forest.width: does not apply to fills",
            ),
            (
                &format!(r#"{{{base}, "classes": {{"city": {{"size": 100}}}}}}"#),
                "classes.city.size: 100 is outside 4..64",
            ),
            (
                &format!(r#"{{{base}, "classes": {{"rail": {{"width": [[10, 1], [9, 2]]}}}}}}"#),
                "classes.rail.width[1]: zooms must increase",
            ),
            (
                &format!(r#"{{{base}, "classes": {{"rail": {{"width": [[10]]}}}}}}"#),
                "classes.rail.width[0]: expected [zoom, width]",
            ),
            (
                &format!(r#"{{{base}, "classes": {{"rail": {{"width": [[10, -1]]}}}}}}"#),
                "classes.rail.width[0][1]: -1 is outside",
            ),
            (
                &format!(r#"{{{base}, "classes": {{"rail": {{"visible": 1}}}}}}"#),
                "classes.rail.visible: expected true or false",
            ),
            (
                &format!(r#"{{{base}, "classes": {{"rail": {{"min_zoom": 12, "max_zoom": 10}}}}}}"#),
                "classes.rail: min_zoom 12 is above",
            ),
            (&format!(r#"{{{base}, "groups": {{"streets": {{}}}}}}"#), "groups.streets: unknown group"),
            (&format!(r#"{{{base}, "marker": {{"size": 3}}}}"#), "marker.size: unknown property"),
            (
                &format!(r#"{{{base}, "buildings": {{"data_colours": 2}}}}"#),
                "buildings.data_colours: 2 is outside 0..1",
            ),
            (&format!(r#"{{{base}, "buildings": {{"colour": 1}}}}"#), "buildings.colour: unknown property"),
            (r##"{"birdokulo_style": 1, "background": "#fff"}"##, "no colour"),
            (r#"{"birdokulo_style": 1}"#, "background: missing"),
        ];
        for (text, want) in cases {
            let e = Theme::from_json(text).expect_err(text).to_string();
            assert!(e.contains(want), "{text}: {e:?} does not contain {want:?}");
        }
        assert!(Theme::from_json(&" ".repeat(MAX_LEN + 1)).unwrap_err().to_string().contains("longer than"));
    }

    /// Arbitrary bytes and mangled built-ins never panic.
    #[test]
    fn never_panics() {
        let light = BUILTIN[0].2;
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..2000 {
            let mut bytes = light.as_bytes().to_vec();
            for _ in 0..(next() % 8 + 1) {
                if bytes.is_empty() {
                    break;
                }
                let i = (next() as usize) % bytes.len();
                match next() % 3 {
                    0 => bytes[i] = (next() % 128) as u8,
                    1 => {
                        bytes.remove(i);
                    }
                    _ => bytes.truncate(i),
                }
            }
            let _ = Theme::from_json(&String::from_utf8_lossy(&bytes));
        }
        let _ = Theme::from_json("\u{feff}{}");
        let _ = Theme::from_json(r#"{"birdokulo_style": 1e308}"#);
    }

    /// The JSON Schema for editors names the same classes and groups as the engine.
    #[test]
    fn schema_matches() {
        let schema = json::parse(include_str!("../themes/style.schema.json")).unwrap();
        let keys = |path: &[&str]| -> Vec<String> {
            let mut v = &schema;
            for p in path {
                v = &object(v, "").unwrap().iter().find(|(k, _)| k == p).unwrap().1;
            }
            object(v, "").unwrap().iter().map(|(k, _)| k.clone()).collect()
        };
        let classes: Vec<String> = Class::ALL.iter().map(|c| class_name(*c).to_owned()).collect();
        assert_eq!(keys(&["properties", "classes", "properties"]), classes);
        assert_eq!(keys(&["properties", "groups", "properties"]), GROUPS.map(str::to_owned).to_vec());
        assert_eq!(keys(&["properties", "symbols", "properties", "groups", "properties"]), SYMBOL_GROUPS.to_vec());
        let icons: Vec<String> = Icon::ALL.iter().filter_map(|i| icon_name(*i)).map(str::to_owned).collect();
        assert_eq!(keys(&["properties", "symbols", "properties", "icons", "properties"]), icons);
        assert_eq!(keys(&["$defs", "symbol", "properties"]), SYMBOL_PROPERTIES.to_vec());
    }

    #[test]
    fn a_minimal_root_theme() {
        let mut classes = String::new();
        for (i, c) in Class::ALL.iter().enumerate() {
            classes += &format!("{}\"{}\": {{\"color\": \"#808080\"}}", if i > 0 { "," } else { "" }, class_name(*c));
        }
        let t =
            Theme::from_json(&format!(r##"{{"birdokulo_style": 1, "background": "#000", "classes": {{{classes}}}}}"##))
                .unwrap();
        assert!(t.is_dark());
        let t2 = Theme::from_json(
            r##"{"birdokulo_style": 1, "background": "#000",
                 "groups": {"fills": {"color": "#111"}, "buildings": {"color": "#222"}, "lines": {"color": "#333"},
                            "labels": {"color": "#444"}}}"##,
        )
        .unwrap();
        assert_eq!(t2.look(Class::Hamlet).color, parse_color("#444").unwrap());
    }

    #[test]
    fn styles_extend_styles_of_ones_own() {
        let mut lib = Library::default();
        let base = r##"{"birdokulo_style": 1, "id": "blue", "extends": "cigno",
                        "classes": {"motorway": {"color": "#0000ff"}}}"##;
        assert_eq!(lib.add(base).unwrap().id(), "blue");
        let child = r##"{"birdokulo_style": 1, "id": "blue-dark", "extends": "blue", "background": "#000000"}"##;
        let t = lib.add(child).unwrap();
        assert_eq!(t.look(Class::Motorway).color, parse_color("#0000ff").unwrap());
        assert!(t.is_dark());
        assert_eq!(lib.ids().collect::<Vec<_>>(), ["blue", "blue-dark"]);
        // Without the library, only built-in themes can be extended.
        assert!(Theme::from_json(child).unwrap_err().to_string().contains("neither a built-in theme"));
        // Ids: required, not a built-in one; the same id replaces.
        let no_id = r#"{"birdokulo_style": 1, "extends": "blue"}"#;
        assert_eq!(lib.add(no_id).unwrap_err().path, "id");
        assert!(lib.parse(no_id).is_ok());
        let builtin = r#"{"birdokulo_style": 1, "id": "korvo", "extends": "cigno"}"#;
        assert!(lib.add(builtin).unwrap_err().message.contains("built-in"));
        lib.add(r##"{"birdokulo_style": 1, "id": "blue", "extends": "korvo"}"##).unwrap();
        assert_eq!(lib.ids().count(), 2);
        assert!(lib.theme("blue").unwrap().is_dark());
        // A style cannot extend itself, not even a former version of itself.
        lib.add(r#"{"birdokulo_style": 1, "id": "loop", "extends": "cigno"}"#).unwrap();
        let e = lib.add(r#"{"birdokulo_style": 1, "id": "loop", "extends": "loop"}"#).unwrap_err();
        assert_eq!(e.path, "extends");
        assert!(lib.theme("loop").is_some());
    }

    #[test]
    fn pairs() {
        let (light, dark) = (Theme::builtin("cigno").unwrap(), Theme::builtin("korvo").unwrap());
        assert_eq!(light.pair(), Some(("cigno", "korvo")));
        assert_eq!(dark.pair(), Some(("cigno", "korvo")));
        assert_eq!(Theme::builtin("amtlich").unwrap().pair(), None);
        // Not inherited: a style extending cigno has no pair unless it names one.
        let own = Theme::from_json(r#"{"birdokulo_style": 1, "extends": "cigno"}"#).unwrap();
        assert_eq!(own.pair(), None);
        let paired =
            Theme::from_json(r#"{"birdokulo_style": 1, "extends": "cigno", "pair": {"light": "a", "dark": "b"}}"#);
        assert_eq!(paired.unwrap().pair(), Some(("a", "b")));
        for (bad, msg) in [
            (r#""pair": {"light": "a"}"#, "pair: needs both"),
            (r#""pair": {"light": "a", "dark": ""}"#, "pair.dark: empty id"),
            (r#""pair": {"light": "a", "dusk": "b"}"#, "pair.dusk: unknown property"),
        ] {
            let e = Theme::from_json(&format!(r#"{{"birdokulo_style": 1, "extends": "cigno", {bad}}}"#)).unwrap_err();
            assert!(e.to_string().starts_with(msg), "{e}");
        }
    }

    #[test]
    fn dashes() {
        let t = Theme::builtin("amtlich").unwrap();
        assert_eq!(t.look(Class::BoundaryCountry).dash, [12.0, 4.0]);
        assert_eq!(t.look(Class::Motorway).dash, [0.0, 0.0]);
        let base = r#""birdokulo_style": 1, "extends": "cigno""#;
        let parse = |c: &str| Theme::from_json(&format!(r#"{{{base}, "classes": {{{c}}}}}"#));
        assert_eq!(parse(r#""path": {"dash": [2, 3]}"#).unwrap().look(Class::Path).dash, [2.0, 3.0]);
        assert_eq!(parse(r#""path": {"dash": []}"#).unwrap().look(Class::Path).dash, [0.0, 0.0]);
        let e = parse(r#""path": {"dash": [2, 0]}"#).unwrap_err().to_string();
        assert!(e.contains("classes.path.dash"), "{e}");
        assert!(parse(r#""path": {"dash": [2]}"#).is_err());
        assert!(parse(r#""forest": {"dash": [2, 2]}"#).is_err());
    }

    #[test]
    fn colour_stops() {
        let base = r#""birdokulo_style": 1, "extends": "cigno""#;
        let parse = |c: &str| Theme::from_json(&format!(r#"{{{base}, "classes": {{{c}}}}}"#));
        let t = parse(r##""forest": {"color": [[10, "#000000"], [12, "#ffffff"]]}"##).unwrap();
        let l = t.look(Class::Forest);
        assert_eq!(l.color, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(l.color_at(9.0), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(l.color_at(11.0), [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(l.color_at(20.0), [1.0, 1.0, 1.0, 1.0]);
        let table = StyleTable::at(&t, 11.0, 1.0);
        assert_eq!(table.color[Class::Forest as usize], [0.5, 0.5, 0.5, 1.0]);
        // A later single colour replaces the stops; casings take stops too; labels follow the zoom.
        let t = Theme::from_json(&format!(
            r##"{{{base}, "groups": {{"fills": {{"color": [[1, "#000"], [2, "#fff"]]}}}},
                 "classes": {{"forest": {{"color": "#00ff00"}}, "minor": {{"casing": [[12, "#000"], [14, "#fff"]]}},
                              "city": {{"color": [[5, "#000"], [7, "#fff"]]}}}}}}"##
        ))
        .unwrap();
        assert_eq!(t.look(Class::Forest).color_at(1.5), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(t.look(Class::Grass).color_at(1.5), [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(t.look(Class::Minor).casing_at(13.0), [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(t.label(Class::City, 6.0).unwrap().color, [128, 128, 128, 255]);
        for (bad, msg) in [
            (r#""forest": {"color": []}"#, "classes.forest.color: expected a colour or"),
            (r##""forest": {"color": [[3, "#000"], [3, "#fff"]]}"##, "classes.forest.color[1]: zooms must increase"),
            (r#""forest": {"color": [[3, "red"]]}"#, "classes.forest.color[0][1]: \"red\" is not a colour"),
            (r##""forest": {"color": [[30, "#000"]]}"##, "classes.forest.color[0][0]"),
            (r##""forest": {"color": [["#000", 3]]}"##, "classes.forest.color[0][0]"),
            (r##""forest": {"color": [3, "#000"]}"##, "classes.forest.color[0]: expected [zoom, colour]"),
        ] {
            let e = parse(bad).unwrap_err().to_string();
            assert!(e.starts_with(msg), "{e}");
        }
    }

    #[test]
    fn italic_labels() {
        let amtlich = Theme::builtin("amtlich").unwrap();
        assert!(amtlich.label(Class::WaterName, 14.0).unwrap().italic);
        assert!(!amtlich.label(Class::City, 14.0).unwrap().italic);
        assert!(!Theme::builtin("cigno").unwrap().label(Class::WaterName, 14.0).unwrap().italic);
        let base = r#""birdokulo_style": 1, "extends": "cigno""#;
        let t = Theme::from_json(&format!(r#"{{{base}, "groups": {{"labels": {{"italic": true}}}}}}"#)).unwrap();
        assert!(t.label(Class::RoadName, 14.0).unwrap().italic);
        let e = Theme::from_json(&format!(r#"{{{base}, "classes": {{"forest": {{"italic": true}}}}}}"#));
        assert!(e.unwrap_err().to_string().starts_with("classes.forest.italic: does not apply to fills"));
    }

    #[test]
    fn symbol_colours() {
        use crate::style::icon_look;
        // cigno and a root theme keep the built-in colours; no theme sets none.
        for t in [Theme::default(), Theme::from_json(r#"{"birdokulo_style": 1, "extends": "cigno"}"#).unwrap()] {
            for icon in Icon::ALL {
                assert_eq!(t.symbol(icon, 15.0), icon_look(icon), "{icon:?}");
            }
        }
        assert_eq!(icon_look(Icon::Station).background, [0x1f, 0x3a, 0x5f, 0xff]);
        assert_eq!(icon_look(Icon::Station).size, 16.0);
        // korvo and amtlich set their own; korvo draws the symbol in its ground colour.
        let korvo = Theme::builtin("korvo").unwrap();
        assert_eq!(korvo.symbol(Icon::Station, 15.0).background, [0x6f, 0x9b, 0xd1, 0xff]);
        assert_eq!(korvo.symbol(Icon::Police, 15.0).symbol, [0x1a, 0x1f, 0x27, 0xff]);
        let amtlich = Theme::builtin("amtlich").unwrap();
        assert_eq!(amtlich.symbol(Icon::Hospital, 15.0).background, [0xb8, 0x5c, 0x58, 0xff]);
        assert_eq!(amtlich.symbol(Icon::Hospital, 15.0).symbol, [0xff; 4]);
        for icon in Icon::ALL.into_iter().filter(|i| *i != Icon::None) {
            assert_ne!(korvo.symbol(icon, 15.0).background, icon_look(icon).background, "{icon:?}");
            assert_ne!(amtlich.symbol(icon, 15.0).background, icon_look(icon).background, "{icon:?}");
        }
        // Groups first (in their fixed order), then single symbols; stops by zoom; halo; extends keeps the rest.
        let t = Theme::from_json(
            r##"{"birdokulo_style": 1, "extends": "korvo", "symbols": {
                  "icons": {"station": {"background": "#ff0000", "halo": "#00ff00"}},
                  "groups": {"transport": {"background": [[10, "#000000"], [12, "#ffffff"]], "color": "#123"},
                             "all": {"background": "#0000ff"}}}}"##,
        )
        .unwrap();
        let station = t.symbol(Icon::Station, 11.0);
        assert_eq!(
            (station.background, station.symbol, station.halo),
            ([255, 0, 0, 255], [0x11, 0x22, 0x33, 255], Some([0, 255, 0, 255]))
        );
        assert_eq!(t.symbol(Icon::Stop, 11.0).background, [128, 128, 128, 255]);
        assert_eq!(t.symbol(Icon::Stop, 20.0).background, [255; 4]);
        assert_eq!(t.symbol(Icon::Stop, 11.0).halo, None);
        assert_eq!(t.symbol(Icon::Food, 11.0).background, [0, 0, 255, 255]);
        assert_eq!(t.symbol(Icon::Food, 11.0).symbol, korvo.symbol(Icon::Food, 11.0).symbol);
        let base = r#""birdokulo_style": 1, "extends": "cigno""#;
        for (bad, msg) in [
            (r#""symbols": []"#, "symbols: expected an object"),
            (r#""symbols": {"colours": {}}"#, "symbols.colours: unknown property (allowed: groups, icons)"),
            (r#""symbols": {"groups": {"food": {}}}"#, "symbols.groups.food: unknown group"),
            (r#""symbols": {"icons": {"bakery": {}}}"#, "symbols.icons.bakery: unknown symbol"),
            (r#""symbols": {"icons": {"none": {}}}"#, "symbols.icons.none: unknown symbol"),
            (r#""symbols": {"icons": {"cafe": {"size": 3}}}"#, "symbols.icons.cafe.size: unknown property"),
            (r#""symbols": {"icons": {"cafe": {"color": "white"}}}"#, "symbols.icons.cafe.color: \"white\" is not"),
            (
                r##""symbols": {"groups": {"all": {"halo": [[1, "#000"]]}}}"##,
                "symbols.groups.all.halo: expected a string",
            ),
            (
                r##""symbols": {"icons": {"cafe": {"background": [[3, "#000"], [2, "#fff"]]}}}"##,
                "symbols.icons.cafe.background[1]: zooms must increase",
            ),
        ] {
            let e = Theme::from_json(&format!("{{{base}, {bad}}}")).unwrap_err().to_string();
            assert!(e.starts_with(msg), "{e}");
        }
    }
}
