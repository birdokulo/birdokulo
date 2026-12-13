// SPDX-License-Identifier: MIT
//! The tile format of the birdokulo map engine (`docs/map.md`, "Tile format").
//!
//! A tile holds what the GPU draws, already prepared: vertex and index buffers for fills (triangulated polygons)
//! and lines (two vertices per point, with an extrusion vector the vertex shader scales to the line's width in
//! pixels), 3D building surfaces (triangles with a height per vertex; the client shades them by their face), plus
//! label points and labels along lines (road and river names), and a grid of terrain heights the client lays all of
//! it on ([`TerrainGrid`]). All numbers are little-endian; every buffer starts on a 4-byte boundary, so a client
//! can hand the byte ranges to the GPU as they are, without parsing a single vertex.
//!
//! Indices are `u16` when every vertex count fits (header byte 7 says 2 or 4 bytes per index), else `u32`.
//!
//! Coordinates are tile-local: `0..EXTENT` across the tile, y pointing down (as Web Mercator tiles do). Lines may
//! reach into a buffer around the tile; the client clips each tile to its square.

pub mod archive;
pub mod drape;

use std::fmt;
use std::ops::Range;

/// The first bytes of every tile.
pub const MAGIC: [u8; 4] = *b"BMT1";
/// The format version the preparation writes – and the only one a client reads: tiles of another version are
/// prepared again (`docs/map.md`, "Format versions").
pub const VERSION: u16 = 8;

/// Whether a client of this crate reads tiles of format `version`: only [`VERSION`].
pub fn reads_version(version: u16) -> bool {
    version == VERSION
}

/// The format version this crate reads, as text for messages.
pub fn supported_versions() -> String {
    VERSION.to_string()
}
/// Tile-local units across a tile.
pub const EXTENT: i32 = 4096;
/// Size of the header in bytes.
pub const HEADER_LEN: usize = 56;
/// Bytes per fill vertex: `x: i16, y: i16, class: u16, reserved: u16`.
pub const FILL_VERTEX_LEN: usize = 8;
/// Bytes per line vertex: `x: i16, y: i16, ex: i8, ey: i8, class: u8, reserved: u8`.
pub const LINE_VERTEX_LEN: usize = 8;
/// Bytes per building vertex: `x: i16, y: i16, height: u16 (decimetres above the ground), class: u8 (the
/// building's use), colour: u8 (from the data)` (see [`BuildingVertex`]). Vertices are shared between the walls and
/// the roof of a building; the client takes the normal of each face from the geometry.
pub const BUILDING_VERTEX_LEN: usize = 8;
/// Bytes of a point label before its name: `x: i16, y: i16, class: u8, name length: u8, icon: u8, min zoom: u8
/// (tenths), rank: u32`.
pub const LABEL_LEN: usize = 12;
/// Bytes of a line label before its points and name: `class: u8, name length: u8, min zoom: u8 (tenths), rank: u8,
/// point count: u16, reserved: u16`.
pub const LINE_LABEL_LEN: usize = 8;
/// Points of a line label, at most.
pub const MAX_LINE_LABEL_POINTS: usize = 4096;
/// Line extrusion vectors are stored multiplied by this (so a unit normal is 64, a miter up to ~2× fits in an i8).
pub const EXTRUDE_SCALE: f32 = 63.0;

/// What a feature is – decides colour, width, order and the zoom levels it appears at. The number is stored in
/// every vertex; the client's style table is indexed by it. Fills are `0..8`, building surfaces `8..16`, lines
/// `16..48`, labels `48..64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Class {
    // Fills, drawn in this order (land use first, water last, so that a park's pond shows).
    /// `landuse=residential`.
    Residential = 0,
    /// Industrial, commercial and retail land, railway yards, garages.
    Industrial = 1,
    /// Grass, meadows, greens, allotments, heath.
    Grass = 2,
    /// Parks, gardens, playgrounds, cemeteries.
    Park = 3,
    /// Woods and forests.
    Forest = 4,
    /// Sports pitches, tracks, sports centres, stadiums.
    Pitch = 5,
    /// Pedestrian areas, squares, market places.
    Pedestrian = 6,
    Water = 7,
    // Building surfaces (3D): extruded from OpenStreetMap footprints, or from LoD2 models with their roof shapes.
    // The class is the building's use (from `building=*` and other tags, or the LoD2 function); walls and roof have
    // the same colour, the client shades them by their face.
    /// Use not known (`building=yes` and the like).
    Building = 8,
    /// Houses, flats, homes.
    BuildingResidential = 9,
    /// Shops, offices, hotels, restaurants.
    BuildingCommercial = 10,
    /// Factories, workshops, warehouses, utilities.
    BuildingIndustrial = 11,
    /// Administration, schools, universities, hospitals, culture, sport.
    BuildingPublic = 12,
    /// Churches, chapels, mosques, synagogues, temples, monasteries.
    BuildingReligious = 13,
    /// Stations, airport and port buildings, parking garages.
    BuildingTransport = 14,
    /// Garages, sheds, barns, stables, greenhouses.
    BuildingOutbuilding = 15,
    // Lines, drawn in this order (boundaries over water, roads on top, the biggest last).
    Stream = 16,
    Canal = 17,
    River = 18,
    Coastline = 19,
    BoundaryState = 20,
    BoundaryCountry = 21,
    Rail = 22,
    /// Footways, paths, cycleways, pedestrian streets, steps, tracks.
    Path = 23,
    /// Service roads (access, alleys, parking aisles).
    Service = 24,
    Minor = 25,
    Tertiary = 26,
    Secondary = 27,
    Primary = 28,
    Trunk = 29,
    Motorway = 30,
    /// `power=line` (`build --utilities`).
    PowerLine = 31,
    /// `power=minor_line` (`build --utilities`).
    PowerMinorLine = 32,
    /// `man_made=pipeline` (`build --utilities`).
    Pipeline = 33,
    /// Parcel outlines from an overlay file (`build --overlay <file>:parcel`).
    Parcel = 34,
    /// Other lines from an overlay file (`build --overlay <file>:overlay`).
    OverlayLine = 35,
    // Labels.
    State = 48,
    City = 49,
    Town = 50,
    Village = 51,
    Suburb = 52,
    Hamlet = 53,
    /// Railway stations (and subway, light rail stations, halts): icon and name.
    Station = 54,
    /// Points of interest: icon ([`Icon`]) and name.
    Poi = 55,
    /// House numbers (`addr:housenumber`).
    HouseNumber = 56,
    /// Names of lakes and other water areas.
    WaterName = 57,
    /// Names of pedestrian areas and squares.
    AreaName = 58,
    // Labels along lines (the line label section).
    /// Street names along their road.
    RoadName = 59,
    /// River, canal and stream names along their line.
    WaterwayName = 60,
}

impl Class {
    /// Every class, in drawing order within its kind.
    pub const ALL: [Class; 49] = [
        Class::Residential,
        Class::Industrial,
        Class::Grass,
        Class::Park,
        Class::Forest,
        Class::Pitch,
        Class::Pedestrian,
        Class::Water,
        Class::Building,
        Class::BuildingResidential,
        Class::BuildingCommercial,
        Class::BuildingIndustrial,
        Class::BuildingPublic,
        Class::BuildingReligious,
        Class::BuildingTransport,
        Class::BuildingOutbuilding,
        Class::Stream,
        Class::Canal,
        Class::River,
        Class::Coastline,
        Class::BoundaryState,
        Class::BoundaryCountry,
        Class::Rail,
        Class::Path,
        Class::Service,
        Class::Minor,
        Class::Tertiary,
        Class::Secondary,
        Class::Primary,
        Class::Trunk,
        Class::Motorway,
        Class::PowerLine,
        Class::PowerMinorLine,
        Class::Pipeline,
        Class::Parcel,
        Class::OverlayLine,
        Class::State,
        Class::City,
        Class::Town,
        Class::Village,
        Class::Suburb,
        Class::Hamlet,
        Class::Station,
        Class::Poi,
        Class::HouseNumber,
        Class::WaterName,
        Class::AreaName,
        Class::RoadName,
        Class::WaterwayName,
    ];

    /// The class with this number, if there is one.
    pub fn from_u8(value: u8) -> Option<Class> {
        Class::ALL.iter().copied().find(|c| *c as u8 == value)
    }

    /// The lowest zoom level at which the class is in the tiles (level of detail).
    pub fn min_zoom(self) -> u8 {
        match self {
            Class::Coastline | Class::BoundaryCountry => 0,
            Class::BoundaryState | Class::State => 4,
            Class::City => 4,
            Class::Motorway => 5,
            Class::Water | Class::River | Class::Trunk => 6,
            Class::Town => 7,
            Class::Forest | Class::Primary => 8,
            Class::Secondary | Class::Residential => 9,
            Class::Tertiary | Class::Canal | Class::Rail | Class::Village | Class::Industrial => 10,
            Class::Suburb | Class::Park => 11,
            Class::Minor | Class::Grass => 12,
            Class::Service | Class::Pitch | Class::Pedestrian => 13,
            Class::Path => 14,
            Class::PowerLine => 12,
            Class::Pipeline => 13,
            Class::PowerMinorLine | Class::Parcel | Class::OverlayLine => 14,
            Class::Stream | Class::Hamlet => 13,
            // Each label carries its own minimum zoom; these are the lowest levels any of them has in the tiles.
            Class::Station | Class::WaterName | Class::WaterwayName => 10,
            Class::RoadName | Class::Poi => 13,
            Class::HouseNumber | Class::AreaName => 14,
            // Only in the tiles of the highest zoom level; the client shows them from zoom 15.
            Class::Building
            | Class::BuildingResidential
            | Class::BuildingCommercial
            | Class::BuildingIndustrial
            | Class::BuildingPublic
            | Class::BuildingReligious
            | Class::BuildingTransport
            | Class::BuildingOutbuilding => 14,
        }
    }

    /// Whether the class is a 3D building surface.
    pub fn is_building(self) -> bool {
        (Class::Building as u8..=Class::BuildingOutbuilding as u8).contains(&(self as u8))
    }

    /// Whether the class is a point label (the label section).
    pub fn is_point_label(self) -> bool {
        (Class::State as u8..=Class::AreaName as u8).contains(&(self as u8))
    }

    /// Whether the class is a label along a line (the line label section).
    pub fn is_line_label(self) -> bool {
        matches!(self, Class::RoadName | Class::WaterwayName)
    }

    /// The highest zoom level at which the class is in the tiles (state names make no sense up close).
    pub fn max_zoom(self) -> u8 {
        match self {
            Class::State => 7,
            _ => u8::MAX,
        }
    }
}

/// A fill vertex as the preparation step builds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillVertex {
    pub x: i16,
    pub y: i16,
    pub class: Class,
}

/// A line vertex: a point of the line and the direction (scaled by [`EXTRUDE_SCALE`]) in which the vertex shader
/// moves it by half the line's width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineVertex {
    pub x: i16,
    pub y: i16,
    pub ex: i8,
    pub ey: i8,
    /// The line class: a [`Class`] of the line range (`Class::Stream as u8` …) or one of [`ADDED_LINE_CLASSES`].
    pub class: u8,
}

/// Line classes added in 0.2.1 that are not variants of [`Class`] yet: number, name in styles, lowest zoom level
/// in the tiles. The engine names its classes exhaustively, so they become variants once it styles them; until then
/// an engine of this crate accepts them (any number of the line range `16..48`, see [`is_line_class`]) and draws
/// them with an empty style slot, that is not at all. Drawn after the roads (numeric order). Tile sets with them
/// need an engine of 0.2.1 or later: 0.2.0 refuses tiles with an unknown class (`docs/map.md`, "Format versions").
pub const ADDED_LINE_CLASSES: [(u8, &str, u8); 5] = [
    (POWER_LINE, "power_line", 12),
    (POWER_MINOR_LINE, "power_minor_line", 14),
    (PIPELINE, "pipeline", 13),
    (PARCEL, "parcel", 14),
    (OVERLAY_LINE, "overlay", 14),
];
/// `power=line` (and `power=cable` above ground is not drawn).
pub const POWER_LINE: u8 = Class::PowerLine as u8;
/// `power=minor_line`.
pub const POWER_MINOR_LINE: u8 = Class::PowerMinorLine as u8;
/// `man_made=pipeline`.
pub const PIPELINE: u8 = Class::Pipeline as u8;
/// Outlines of parcels (cadastre) from an overlay file (`birdokulo-map-prep build --overlay <file>:parcel`).
pub const PARCEL: u8 = Class::Parcel as u8;
/// Other lines from an overlay file (`--overlay <file>:overlay`).
pub const OVERLAY_LINE: u8 = Class::OverlayLine as u8;

/// Whether `class` may be stored in a line vertex: a known class (as before 0.2.1), or any number of the line range
/// `16..48`, so that line classes added later do not make an engine refuse whole tiles (it draws what it has no
/// style for not at all).
pub fn is_line_class(class: u8) -> bool {
    Class::from_u8(class).is_some() || (16..48).contains(&class)
}

/// The lowest zoom level at which a line class is in the tiles: [`Class::min_zoom`], or that of an added class.
pub fn line_min_zoom(class: u8) -> Option<u8> {
    Class::from_u8(class).map(Class::min_zoom).or_else(|| ADDED_LINE_CLASSES.iter().find(|c| c.0 == class).map(|c| c.2))
}

/// A vertex of a 3D building: height in decimetres above the ground, the building's class (its use, which the
/// style colours) and a colour from the data (`building:colour`; [`NO_COLOUR`] or [`palette`]), which a style may
/// mix in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuildingVertex {
    pub x: i16,
    pub y: i16,
    pub height: u16,
    pub class: Class,
    pub colour: u8,
}

/// Building colour from the data: none.
pub const NO_COLOUR: u8 = 0;
/// Data colours `2..=217`: a 6 × 6 × 6 colour cube (levels 0, 51 … 255); `218..=253`: 36 greys (0 to 255).
const CUBE: u32 = 6;
const GREYS: u32 = 36;

/// The palette colour nearest to an sRGB colour.
pub fn palette_index(rgb: [u8; 3]) -> u8 {
    let level = |c: u8| (c as u32 * (CUBE - 1) + 127) / 255;
    let cube = 2 + (level(rgb[0]) * CUBE + level(rgb[1])) * CUBE + level(rgb[2]);
    let mean = rgb.iter().map(|c| *c as u32).sum::<u32>() / 3;
    let grey = 2 + CUBE.pow(3) + (mean * (GREYS - 1) + 127) / 255;
    let distance = |i: u32| {
        let p = palette(i as u8).unwrap_or([0; 3]);
        (0..3).map(|k| (p[k] as i32 - rgb[k] as i32).pow(2)).sum::<i32>()
    };
    (if distance(grey) <= distance(cube) { grey } else { cube }) as u8
}

/// The sRGB colour of a palette entry (`2..=253`), or none for the style's colours and invalid values.
pub fn palette(index: u8) -> Option<[u8; 3]> {
    let i = (index as u32).checked_sub(2)?;
    if i < CUBE.pow(3) {
        let scale = |v: u32| (v * 255 / (CUBE - 1)) as u8;
        Some([scale(i / (CUBE * CUBE)), scale(i / CUBE % CUBE), scale(i % CUBE)])
    } else if i < CUBE.pow(3) + GREYS {
        let g = ((i - CUBE.pow(3)) * 255 / (GREYS - 1)) as u8;
        Some([g, g, g])
    } else {
        None
    }
}

fn is_colour(c: u8) -> bool {
    c == NO_COLOUR || palette(c).is_some()
}

/// Sources a tile's data may need named besides OpenStreetMap, one bit each in the tile's `flags`. A client shows
/// the text of every source whose bit is set in a tile it draws (and whose layer is visible). The LoD2 building
/// models of the states, by their two-letter code ([`lod2_source`]); the exact wording each state asks for (year of
/// the data) is still to be checked.
pub const SOURCES: [(u32, &str); 17] = [
    (SOURCE_LOD2_BY, "3D buildings: Bayerische Vermessungsverwaltung – www.geodaten.bayern.de, CC BY 4.0"),
    (1 << 1, "3D buildings: LGL, www.lgl-bw.de, dl-de/by-2.0"),
    (1 << 2, "3D buildings: Geoportal Berlin, dl-de/zero-2.0"),
    (1 << 3, "3D buildings: © GeoBasis-DE/LGB, dl-de/by-2.0"),
    (1 << 4, "3D buildings: Landesamt GeoInformation Bremen, CC BY 4.0"),
    (1 << 5, "3D buildings: Freie und Hansestadt Hamburg, LGV, dl-de/by-2.0"),
    (1 << 6, "3D buildings: Hessische Verwaltung für Bodenmanagement und Geoinformation"),
    (1 << 7, "3D buildings: © GeoBasis-DE/M-V, CC BY 4.0"),
    (1 << 8, "3D buildings: © GeoBasis-DE/LGLN, CC BY 4.0"),
    (1 << 9, "3D buildings: Geobasis NRW, dl-de/zero-2.0"),
    (1 << 10, "3D buildings: © GeoBasis-DE/LVermGeoRP, dl-de/by-2.0"),
    (1 << 11, "3D buildings: © GeoBasis-DE/LVGL-SL, dl-de/by-2.0, www.lvgl.saarland.de"),
    (1 << 12, "3D buildings: Quelle: GeoSN, dl-de/by-2.0"),
    (1 << 13, "3D buildings: © GeoBasis-DE/LVermGeo ST, dl-de/by-2.0"),
    (1 << 14, "3D buildings: © GeoBasis-DE/LVermGeo SH, CC BY 4.0"),
    (1 << 15, "3D buildings: © GDI-Th, CC BY 4.0"),
    (SOURCE_TERRAIN, "Terrain: © GeoBasis-DE / BKG (2026), dl-de/by-2-0"),
];
/// A source the map's data comes from, as data for a host's attribution: an id that stays the same across releases,
/// the licence (an SPDX identifier where SPDX has one; empty where the terms are still to be checked – OPEN), a link
/// (OpenStreetMap: its copyright page, as it asks; the others: the licence text) and the text to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    /// The bit in a tile's `flags` (0 for OpenStreetMap, which every tile needs named).
    pub bit: u32,
    pub id: &'static str,
    pub licence: &'static str,
    pub url: &'static str,
    pub text: &'static str,
}

/// OpenStreetMap: every tile holds its data.
pub const OPENSTREETMAP: Source = Source {
    bit: 0,
    id: "osm",
    licence: "ODbL-1.0",
    url: "https://www.openstreetmap.org/copyright",
    text: "© OpenStreetMap contributors",
};

/// [`SOURCES`] as data, in the same order. Hessen's licence is not named in its attribution text (OPEN).
pub const SOURCE_INFO: [Source; 17] = [
    Source {
        bit: SOURCE_LOD2_BY,
        id: "lod2-by",
        licence: "CC-BY-4.0",
        url: "https://creativecommons.org/licenses/by/4.0/",
        text: SOURCES[0].1,
    },
    Source {
        bit: 1 << 1,
        id: "lod2-bw",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[1].1,
    },
    Source {
        bit: 1 << 2,
        id: "lod2-be",
        licence: "DL-DE-ZERO-2.0",
        url: "https://www.govdata.de/dl-de/zero-2-0",
        text: SOURCES[2].1,
    },
    Source {
        bit: 1 << 3,
        id: "lod2-bb",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[3].1,
    },
    Source {
        bit: 1 << 4,
        id: "lod2-hb",
        licence: "CC-BY-4.0",
        url: "https://creativecommons.org/licenses/by/4.0/",
        text: SOURCES[4].1,
    },
    Source {
        bit: 1 << 5,
        id: "lod2-hh",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[5].1,
    },
    Source { bit: 1 << 6, id: "lod2-he", licence: "", url: "", text: SOURCES[6].1 },
    Source {
        bit: 1 << 7,
        id: "lod2-mv",
        licence: "CC-BY-4.0",
        url: "https://creativecommons.org/licenses/by/4.0/",
        text: SOURCES[7].1,
    },
    Source {
        bit: 1 << 8,
        id: "lod2-ni",
        licence: "CC-BY-4.0",
        url: "https://creativecommons.org/licenses/by/4.0/",
        text: SOURCES[8].1,
    },
    Source {
        bit: 1 << 9,
        id: "lod2-nw",
        licence: "DL-DE-ZERO-2.0",
        url: "https://www.govdata.de/dl-de/zero-2-0",
        text: SOURCES[9].1,
    },
    Source {
        bit: 1 << 10,
        id: "lod2-rp",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[10].1,
    },
    Source {
        bit: 1 << 11,
        id: "lod2-sl",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[11].1,
    },
    Source {
        bit: 1 << 12,
        id: "lod2-sn",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[12].1,
    },
    Source {
        bit: 1 << 13,
        id: "lod2-st",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[13].1,
    },
    Source {
        bit: 1 << 14,
        id: "lod2-sh",
        licence: "CC-BY-4.0",
        url: "https://creativecommons.org/licenses/by/4.0/",
        text: SOURCES[14].1,
    },
    Source {
        bit: 1 << 15,
        id: "lod2-th",
        licence: "CC-BY-4.0",
        url: "https://creativecommons.org/licenses/by/4.0/",
        text: SOURCES[15].1,
    },
    Source {
        bit: SOURCE_TERRAIN,
        id: "terrain-bkg-dgm200",
        licence: "DL-DE-BY-2.0",
        url: "https://www.govdata.de/dl-de/by-2-0",
        text: SOURCES[16].1,
    },
];

/// The sea from OpenStreetMap's coastline as processed by osmdata.openstreetmap.de (water polygons, `build
/// --water`, 0.2.2): OpenStreetMap data, so the same licence and text; named in `meta.json` so that the file says
/// where the sea came from. No tile flag: every tile names OpenStreetMap anyway.
pub const OSM_WATER_POLYGONS: Source = Source {
    bit: 0,
    id: "osm-water-polygons",
    licence: "ODbL-1.0",
    url: "https://osmdata.openstreetmap.de/data/water-polygons.html",
    text: "© OpenStreetMap contributors",
};

/// A source by its id ([`OPENSTREETMAP`], [`OSM_WATER_POLYGONS`] or one of [`SOURCE_INFO`]).
pub fn source(id: &str) -> Option<&'static Source> {
    [&OPENSTREETMAP, &OSM_WATER_POLYGONS].into_iter().chain(SOURCE_INFO.iter()).find(|s| s.id == id)
}

/// The terrain grid comes from the BKG's DGM200 (a client names it whenever it draws the tile).
pub const SOURCE_TERRAIN: u32 = 1 << 16;
/// LoD2 building models of Bayern.
pub const SOURCE_LOD2_BY: u32 = 1;
/// The states in the order of their bits in [`SOURCES`].
const LOD2_STATES: [&str; 16] =
    ["by", "bw", "be", "bb", "hb", "hh", "he", "mv", "ni", "nw", "rp", "sl", "sn", "st", "sh", "th"];

/// The source bit of a state's LoD2 models (`"by"`, `"nw"` …).
pub fn lod2_source(state: &str) -> Option<u32> {
    LOD2_STATES.iter().position(|s| *s == state).map(|i| 1 << i)
}

/// The symbol drawn with a point label ([`Class::Station`], [`Class::Poi`]); stored as a byte. The client draws
/// them itself (simple shapes, no icon font).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Icon {
    None = 0,
    /// Railway station (`railway=station`).
    Station = 1,
    /// Subway or light rail station, railway halt.
    Halt = 2,
    /// Bus or tram stop.
    Stop = 3,
    School = 4,
    Hospital = 5,
    Pharmacy = 6,
    TownHall = 7,
    /// Christian place of worship.
    Church = 8,
    /// Other places of worship.
    Worship = 9,
    Museum = 10,
    Park = 11,
    /// Restaurants, fast food, pubs, bars, beer gardens.
    Food = 12,
    /// Cafés, ice cream.
    Cafe = 13,
    /// Supermarkets, department stores, malls.
    Shop = 14,
    /// Hotels, hostels, guest houses.
    Hotel = 15,
    /// Theatres, cinemas, concert halls, arts centres, libraries, galleries.
    Culture = 16,
    /// Attractions, viewpoints, zoos, castles, monuments.
    Attraction = 17,
    /// Universities and colleges.
    University = 18,
    /// Sports centres, stadiums, swimming pools.
    Sport = 19,
    Police = 20,
}

impl Icon {
    pub const ALL: [Icon; 21] = [
        Icon::None,
        Icon::Station,
        Icon::Halt,
        Icon::Stop,
        Icon::School,
        Icon::Hospital,
        Icon::Pharmacy,
        Icon::TownHall,
        Icon::Church,
        Icon::Worship,
        Icon::Museum,
        Icon::Park,
        Icon::Food,
        Icon::Cafe,
        Icon::Shop,
        Icon::Hotel,
        Icon::Culture,
        Icon::Attraction,
        Icon::University,
        Icon::Sport,
        Icon::Police,
    ];

    pub fn from_u8(value: u8) -> Option<Icon> {
        Icon::ALL.get(value as usize).copied()
    }
}

/// A label point: a place name, a station, a point of interest, a house number, the name of a lake or a square.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub x: i16,
    pub y: i16,
    pub class: Class,
    /// Population for places, else a rank (larger first) – orders labels of the same class.
    pub population: u32,
    /// Symbol drawn with the name.
    pub icon: Icon,
    /// The lowest zoom the client shows the label at, in tenths (0: from the tiles' level on).
    pub min_zoom: u8,
    pub name: String,
}

/// A label along a line: the name of a road or river, drawn along the line's points. Lines are clipped to the tile
/// with a buffer ([`LINE_LABEL_BUFFER`]); the client places a label only where its centre lies in the tile, so
/// neighbouring tiles do not draw it twice.
#[derive(Clone, Debug, PartialEq)]
pub struct LineLabel {
    pub class: Class,
    /// Larger first among labels of the same class (roads: the road's line class number).
    pub rank: u8,
    /// The lowest zoom the client shows the label at, in tenths.
    pub min_zoom: u8,
    pub points: Vec<(i16, i16)>,
    pub name: String,
}

/// Buffer around a tile for line labels, in tile units: a name may run this far beyond the tile's edge.
pub const LINE_LABEL_BUFFER: i32 = 1024;

/// Terrain samples along each side of a tile: the edges included, so neighbouring tiles share their edge samples.
pub const TERRAIN_SIZE: usize = 17;
/// Tile units between terrain samples.
pub const TERRAIN_STEP: i32 = EXTENT / (TERRAIN_SIZE as i32 - 1);

/// Terrain heights of a tile: [`TERRAIN_SIZE`] × [`TERRAIN_SIZE`] samples (row 0 at the top, `y = 0`), sample
/// `(i, j)` at tile units `(i, j) · TERRAIN_STEP`. Each cell is split into two triangles by its diagonal from the
/// top left to the bottom right, and the height is linear in each triangle ([`TerrainGrid::at`]): the
/// preparation cuts fills and lines along the cell edges and the diagonals, so that they lie on that surface. In
/// the tile: `base: i32` (decimetres), then the samples as `u16` decimetres above it, padded to 4 bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainGrid {
    /// Decimetres.
    pub base: i32,
    /// Decimetres above `base`, row by row.
    pub heights: Vec<u16>,
}

impl TerrainGrid {
    /// A grid from heights in metres, row by row (rounded to decimetres; none if not exactly [`TERRAIN_SIZE`]²
    /// finite values, or if they span more than 6.5 km).
    pub fn from_metres(metres: &[f64]) -> Option<TerrainGrid> {
        if metres.len() != TERRAIN_SIZE * TERRAIN_SIZE || metres.iter().any(|m| !m.is_finite()) {
            return None;
        }
        let dm: Vec<i64> = metres.iter().map(|m| (m * 10.0).round() as i64).collect();
        let base = *dm.iter().min()?;
        let top = *dm.iter().max()?;
        if top - base > u16::MAX as i64 || base < i32::MIN as i64 || base > i32::MAX as i64 {
            return None;
        }
        Some(TerrainGrid { base: base as i32, heights: dm.iter().map(|d| (d - base) as u16).collect() })
    }

    /// The height of sample `(i, j)` in metres.
    pub fn sample(&self, i: usize, j: usize) -> f64 {
        (self.base as f64 + self.heights[j * TERRAIN_SIZE + i] as f64) * 0.1
    }

    /// The height in metres at a point in tile units (linear in the triangle of the cell it lies in; points
    /// outside the tile take the height at the nearest edge). The client's shader computes the same.
    pub fn at(&self, x: f64, y: f64) -> f64 {
        let last = (TERRAIN_SIZE - 1) as f64;
        let gx = (x / TERRAIN_STEP as f64).clamp(0.0, last - 1e-9);
        let gy = (y / TERRAIN_STEP as f64).clamp(0.0, last - 1e-9);
        let (i, j) = (gx.floor() as usize, gy.floor() as usize);
        let (fx, fy) = (gx - i as f64, gy - j as f64);
        let (h00, h10, h01, h11) =
            (self.sample(i, j), self.sample(i + 1, j), self.sample(i, j + 1), self.sample(i + 1, j + 1));
        if fx >= fy { h00 + (h10 - h00) * fx + (h11 - h10) * fy } else { h00 + (h01 - h00) * fy + (h11 - h01) * fx }
    }

    /// Bytes in a tile.
    fn len() -> usize {
        4 + (TERRAIN_SIZE * TERRAIN_SIZE * 2).div_ceil(4) * 4
    }
}

/// A tile as the preparation step builds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tile {
    pub fill_vertices: Vec<FillVertex>,
    pub fill_indices: Vec<u32>,
    pub line_vertices: Vec<LineVertex>,
    pub line_indices: Vec<u32>,
    pub building_vertices: Vec<BuildingVertex>,
    pub building_indices: Vec<u32>,
    pub labels: Vec<Label>,
    pub line_labels: Vec<LineLabel>,
    /// Terrain heights; none where the tile is flat (no elevation model there).
    pub terrain: Option<TerrainGrid>,
    /// Bits of [`SOURCES`] whose data is in the tile.
    pub flags: u32,
}

/// Address of a tile: zoom level and column/row in the Web Mercator grid (row 0 at the top).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    pub fn new(z: u8, x: u32, y: u32) -> TileId {
        TileId { z, x, y }
    }

    /// The tile one level up that contains this one.
    pub fn parent(self) -> Option<TileId> {
        (self.z > 0).then(|| TileId::new(self.z - 1, self.x / 2, self.y / 2))
    }

    /// Path of the tile below the data directory, as the server delivers it.
    pub fn path(self) -> String {
        format!("{}/{}/{}.bmt", self.z, self.x, self.y)
    }
}

impl fmt::Display for TileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.z, self.x, self.y)
    }
}

impl Tile {
    pub fn is_empty(&self) -> bool {
        self.fill_indices.is_empty()
            && self.line_indices.is_empty()
            && self.building_indices.is_empty()
            && self.labels.is_empty()
            && self.line_labels.is_empty()
            && self.terrain.is_none()
    }

    /// Bytes per index: 2 if every vertex can be addressed with a `u16`, else 4.
    pub fn index_len(&self) -> usize {
        let max = self.fill_vertices.len().max(self.line_vertices.len()).max(self.building_vertices.len());
        if max <= 65536 { 2 } else { 4 }
    }

    /// The tile as bytes (see the module documentation and `docs/map.md`).
    pub fn encode(&self, id: TileId) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            HEADER_LEN
                + self.fill_vertices.len() * FILL_VERTEX_LEN
                + self.fill_indices.len() * 4
                + self.line_vertices.len() * LINE_VERTEX_LEN
                + self.line_indices.len() * 4
                + self.building_vertices.len() * BUILDING_VERTEX_LEN
                + self.building_indices.len() * 4
                + self.labels.len() * 24,
        );
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        let index_len = self.index_len();
        out.push(id.z);
        out.push(index_len as u8);
        out.extend_from_slice(&id.x.to_le_bytes());
        out.extend_from_slice(&id.y.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        for n in [
            self.fill_vertices.len(),
            self.fill_indices.len(),
            self.line_vertices.len(),
            self.line_indices.len(),
            self.building_vertices.len(),
            self.building_indices.len(),
            self.labels.len(),
            self.line_labels.len(),
            if self.terrain.is_some() { TERRAIN_SIZE } else { 0 },
        ] {
            out.extend_from_slice(&(n as u32).to_le_bytes());
        }
        debug_assert_eq!(out.len(), HEADER_LEN);
        for v in &self.fill_vertices {
            out.extend_from_slice(&v.x.to_le_bytes());
            out.extend_from_slice(&v.y.to_le_bytes());
            out.extend_from_slice(&(v.class as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
        }
        push_indices(&mut out, &self.fill_indices, index_len);
        for v in &self.line_vertices {
            out.extend_from_slice(&v.x.to_le_bytes());
            out.extend_from_slice(&v.y.to_le_bytes());
            out.extend_from_slice(&[v.ex as u8, v.ey as u8, v.class, 0]);
        }
        push_indices(&mut out, &self.line_indices, index_len);
        for v in &self.building_vertices {
            out.extend_from_slice(&v.x.to_le_bytes());
            out.extend_from_slice(&v.y.to_le_bytes());
            out.extend_from_slice(&v.height.to_le_bytes());
            out.extend_from_slice(&[v.class as u8, v.colour]);
        }
        push_indices(&mut out, &self.building_indices, index_len);
        for l in &self.labels {
            let name = utf8_prefix(&l.name, 255);
            out.extend_from_slice(&l.x.to_le_bytes());
            out.extend_from_slice(&l.y.to_le_bytes());
            out.extend_from_slice(&[l.class as u8, name.len() as u8, l.icon as u8, l.min_zoom]);
            out.extend_from_slice(&l.population.to_le_bytes());
            out.extend_from_slice(name);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        for l in &self.line_labels {
            let name = utf8_prefix(&l.name, 255);
            let points = &l.points[..l.points.len().min(MAX_LINE_LABEL_POINTS)];
            out.extend_from_slice(&[l.class as u8, name.len() as u8, l.min_zoom, l.rank]);
            out.extend_from_slice(&(points.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            for (x, y) in points {
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
            out.extend_from_slice(name);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        if let Some(t) = &self.terrain {
            out.extend_from_slice(&t.base.to_le_bytes());
            for h in &t.heights {
                out.extend_from_slice(&h.to_le_bytes());
            }
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        out
    }
}

/// The longest prefix of `s` of at most `max` bytes that ends on a character boundary.
fn utf8_prefix(s: &str, max: usize) -> &[u8] {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s.as_bytes()[..end]
}

/// Index buffers are padded to 4 bytes, so the next buffer stays aligned.
fn push_indices(out: &mut Vec<u8>, indices: &[u32], len: usize) {
    for i in indices {
        if len == 2 {
            out.extend_from_slice(&(*i as u16).to_le_bytes());
        } else {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// Why a tile could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Magic,
    /// A tile format version other than [`VERSION`].
    Version(u16),
    /// An archive version other than [`archive::ARCHIVE_VERSION`].
    ArchiveVersion(u16),
    Truncated,
    Index,
    IndexLen(u8),
    Class(u8),
    /// A building colour outside the palette.
    Colour(u8),
    /// Compressed data that does not inflate (or inflates to more than [`MAX_TILE_LEN`]).
    Compressed,
    /// A label with an unknown icon.
    Icon(u8),
    /// A terrain grid of another size than [`TERRAIN_SIZE`].
    Terrain(u32),
}

/// The most bytes a compressed tile may inflate to (tiles come from the network: a bound against zip bombs).
pub const MAX_TILE_LEN: usize = 64 << 20;

/// A tile compressed with zlib (deflate, level 6), as the preparation writes them. Clients pass the bytes as they
/// come; [`decompress`] tells the two apart by the first bytes.
pub fn compress(tile: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(tile, 6)
}

/// The tile in `bytes`: as it is if it starts with [`MAGIC`], inflated if it is zlib data.
pub fn decompress(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, Error> {
    if bytes.starts_with(&MAGIC) {
        return Ok(std::borrow::Cow::Borrowed(bytes));
    }
    // A zlib header: deflate (CM = 8) and a header checksum that divides by 31.
    let zlib = bytes.len() >= 2 && bytes[0] & 0x0f == 8 && (u16::from(bytes[0]) << 8 | u16::from(bytes[1])) % 31 == 0;
    if !zlib {
        return Err(Error::Magic);
    }
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, MAX_TILE_LEN)
        .map(std::borrow::Cow::Owned)
        .map_err(|_| Error::Compressed)
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Magic => write!(f, "not a birdokulo map tile"),
            Error::Compressed => write!(f, "compressed tile does not inflate"),
            Error::Version(v) => {
                write!(f, "tile format version {v} is not supported (this engine reads {})", supported_versions())
            }
            Error::ArchiveVersion(v) => {
                write!(f, "archive version {v} is not supported (this engine reads {})", archive::ARCHIVE_VERSION)
            }
            Error::Truncated => write!(f, "tile is truncated"),
            Error::Index => write!(f, "tile has an index out of range"),
            Error::IndexLen(n) => write!(f, "tile has indices of {n} bytes"),
            Error::Class(c) => write!(f, "tile has an unknown class {c}"),
            Error::Colour(c) => write!(f, "tile has an unknown building colour {c}"),
            Error::Icon(i) => write!(f, "tile has a label with an unknown icon {i}"),
            Error::Terrain(n) => write!(f, "tile has a terrain grid of {n} samples per side"),
        }
    }
}

impl std::error::Error for Error {}

/// A label as read from a tile.
#[derive(Clone, Debug, PartialEq)]
pub struct LabelView {
    pub x: i16,
    pub y: i16,
    pub class: Class,
    pub population: u32,
    pub icon: Icon,
    /// Tenths of a zoom level.
    pub min_zoom: u8,
    pub name: String,
}

/// A label along a line as read from a tile.
pub type LineLabelView = LineLabel;

/// A tile read for drawing: byte ranges of the GPU buffers (to upload as they are) and the labels.
#[derive(Clone, Debug, PartialEq)]
pub struct TileView {
    pub id: TileId,
    /// Bytes per index: 2 or 4.
    pub index_len: usize,
    pub fill_vertices: Range<usize>,
    pub fill_indices: Range<usize>,
    pub line_vertices: Range<usize>,
    pub line_indices: Range<usize>,
    pub building_vertices: Range<usize>,
    pub building_indices: Range<usize>,
    pub labels: Vec<LabelView>,
    pub line_labels: Vec<LineLabelView>,
    pub terrain: Option<TerrainGrid>,
    /// Bits of [`SOURCES`].
    pub flags: u32,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl TileView {
    /// Reads and checks a tile: header, sizes, every index against its vertex count, every class. Tiles come over
    /// the network, so nothing is trusted.
    pub fn parse(bytes: &[u8]) -> Result<TileView, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::Truncated);
        }
        if bytes[0..4] != MAGIC {
            return Err(Error::Magic);
        }
        let version = u16_at(bytes, 4);
        if !reads_version(version) {
            return Err(Error::Version(version));
        }
        let id = TileId::new(bytes[6], u32_at(bytes, 8), u32_at(bytes, 12));
        let index_len = bytes[7] as usize;
        if index_len != 2 && index_len != 4 {
            return Err(Error::IndexLen(bytes[7]));
        }
        let flags = u32_at(bytes, 16);
        let counts: Vec<usize> = (0..9).map(|i| u32_at(bytes, 20 + i * 4) as usize).collect();
        let mut at = HEADER_LEN;
        let mut take = |len: usize| -> Result<Range<usize>, Error> {
            let end = at.checked_add(len).ok_or(Error::Truncated)?;
            if end > bytes.len() {
                return Err(Error::Truncated);
            }
            let r = at..end;
            at = end;
            Ok(r)
        };
        let fill_vertices = take(counts[0].checked_mul(FILL_VERTEX_LEN).ok_or(Error::Truncated)?)?;
        let padded = |n: usize| n.checked_mul(index_len).map(|b| b.div_ceil(4) * 4).ok_or(Error::Truncated);
        let fill_indices = take(padded(counts[1])?)?;
        let fill_indices = fill_indices.start..fill_indices.start + counts[1] * index_len;
        let line_vertices = take(counts[2].checked_mul(LINE_VERTEX_LEN).ok_or(Error::Truncated)?)?;
        let line_indices = take(padded(counts[3])?)?;
        let line_indices = line_indices.start..line_indices.start + counts[3] * index_len;
        let building_vertices = take(counts[4].checked_mul(BUILDING_VERTEX_LEN).ok_or(Error::Truncated)?)?;
        let building_indices = take(padded(counts[5])?)?;
        let building_indices = building_indices.start..building_indices.start + counts[5] * index_len;
        let mut labels = Vec::with_capacity(counts[6].min(4096));
        let mut at = building_indices.end.div_ceil(4) * 4;
        for _ in 0..counts[6] {
            if at + LABEL_LEN > bytes.len() {
                return Err(Error::Truncated);
            }
            let class =
                Class::from_u8(bytes[at + 4]).filter(|c| c.is_point_label()).ok_or(Error::Class(bytes[at + 4]))?;
            let len = bytes[at + 5] as usize;
            let icon = Icon::from_u8(bytes[at + 6]).ok_or(Error::Icon(bytes[at + 6]))?;
            let start = at + LABEL_LEN;
            if start + len > bytes.len() {
                return Err(Error::Truncated);
            }
            labels.push(LabelView {
                x: u16_at(bytes, at) as i16,
                y: u16_at(bytes, at + 2) as i16,
                class,
                population: u32_at(bytes, at + 8),
                icon,
                min_zoom: bytes[at + 7],
                name: String::from_utf8_lossy(&bytes[start..start + len]).into_owned(),
            });
            at = (start + len).div_ceil(4) * 4;
        }
        let mut line_labels = Vec::with_capacity(counts[7].min(4096));
        for _ in 0..counts[7] {
            if at + LINE_LABEL_LEN > bytes.len() {
                return Err(Error::Truncated);
            }
            let class = Class::from_u8(bytes[at]).filter(|c| c.is_line_label()).ok_or(Error::Class(bytes[at]))?;
            let len = bytes[at + 1] as usize;
            let n = u16_at(bytes, at + 4) as usize;
            if n > MAX_LINE_LABEL_POINTS {
                return Err(Error::Truncated);
            }
            let start = at + LINE_LABEL_LEN;
            let name_at = start + n * 4;
            if name_at + len > bytes.len() {
                return Err(Error::Truncated);
            }
            line_labels.push(LineLabel {
                class,
                rank: bytes[at + 3],
                min_zoom: bytes[at + 2],
                points: bytes[start..name_at]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| (i16::from_le_bytes([p[0], p[1]]), i16::from_le_bytes([p[2], p[3]])))
                    .collect(),
                name: String::from_utf8_lossy(&bytes[name_at..name_at + len]).into_owned(),
            });
            at = (name_at + len).div_ceil(4) * 4;
        }
        let terrain = match counts[8] {
            0 => None,
            n if n == TERRAIN_SIZE => {
                if at + TerrainGrid::len() > bytes.len() {
                    return Err(Error::Truncated);
                }
                let base = u32_at(bytes, at) as i32;
                let heights = (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| u16_at(bytes, at + 4 + i * 2)).collect();
                Some(TerrainGrid { base, heights })
            }
            n => return Err(Error::Terrain(n as u32)),
        };
        for (indices, vertex_count) in
            [(&fill_indices, counts[0]), (&line_indices, counts[2]), (&building_indices, counts[4])]
        {
            let index = |c: &[u8]| if index_len == 2 { u16_at(c, 0) as usize } else { u32_at(c, 0) as usize };
            if bytes[indices.clone()].chunks_exact(index_len).any(|c| index(c) >= vertex_count) {
                return Err(Error::Index);
            }
        }
        for v in bytes[fill_vertices.clone()].as_chunks::<FILL_VERTEX_LEN>().0 {
            let c = u16_at(v, 4);
            if c > 255 || Class::from_u8(c as u8).is_none() {
                return Err(Error::Class(c as u8));
            }
        }
        for v in bytes[line_vertices.clone()].as_chunks::<LINE_VERTEX_LEN>().0 {
            if !is_line_class(v[6]) {
                return Err(Error::Class(v[6]));
            }
        }
        for v in bytes[building_vertices.clone()].as_chunks::<BUILDING_VERTEX_LEN>().0 {
            if !Class::from_u8(v[6]).is_some_and(Class::is_building) {
                return Err(Error::Class(v[6]));
            }
            if !is_colour(v[7]) {
                return Err(Error::Colour(v[7]));
            }
        }
        Ok(TileView {
            id,
            index_len,
            fill_vertices,
            fill_indices,
            line_vertices,
            line_indices,
            building_vertices,
            building_indices,
            labels,
            line_labels,
            terrain,
            flags,
        })
    }
}

impl Tile {
    /// Reads a whole tile back into its parts (the preparation adds buildings to tiles it wrote before).
    pub fn decode(bytes: &[u8]) -> Result<(TileId, Tile), Error> {
        let view = TileView::parse(bytes)?;
        let class = |c: u8| Class::from_u8(c).ok_or(Error::Class(c));
        let indices = |r: &Range<usize>| -> Vec<u32> {
            if view.index_len == 2 {
                bytes[r.clone()].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c) as u32).collect()
            } else {
                bytes[r.clone()].as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
            }
        };
        let xy = |v: &[u8]| (u16_at(v, 0) as i16, u16_at(v, 2) as i16);
        let mut tile = Tile { flags: view.flags, ..Tile::default() };
        for v in bytes[view.fill_vertices.clone()].as_chunks::<FILL_VERTEX_LEN>().0 {
            let (x, y) = xy(v);
            tile.fill_vertices.push(FillVertex { x, y, class: class(v[4])? });
        }
        for v in bytes[view.line_vertices.clone()].as_chunks::<LINE_VERTEX_LEN>().0 {
            let (x, y) = xy(v);
            tile.line_vertices.push(LineVertex { x, y, ex: v[4] as i8, ey: v[5] as i8, class: v[6] });
        }
        for v in bytes[view.building_vertices.clone()].as_chunks::<BUILDING_VERTEX_LEN>().0 {
            let (x, y) = xy(v);
            let class = Class::from_u8(v[6]).ok_or(Error::Class(v[6]))?;
            tile.building_vertices.push(BuildingVertex { x, y, height: u16_at(v, 4), class, colour: v[7] });
        }
        tile.fill_indices = indices(&view.fill_indices);
        tile.line_indices = indices(&view.line_indices);
        tile.building_indices = indices(&view.building_indices);
        tile.labels = view
            .labels
            .iter()
            .map(|l| Label {
                x: l.x,
                y: l.y,
                class: l.class,
                population: l.population,
                icon: l.icon,
                min_zoom: l.min_zoom,
                name: l.name.clone(),
            })
            .collect();
        tile.line_labels = view.line_labels;
        tile.terrain = view.terrain;
        Ok((view.id, tile))
    }
}

/// Web Mercator: longitude/latitude (degrees) to world coordinates `0..1` (x east, y south).
pub fn lon_lat_to_world(lon: f64, lat: f64) -> (f64, f64) {
    let lat = lat.clamp(-85.051_128_78, 85.051_128_78).to_radians();
    let x = (lon + 180.0) / 360.0;
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0;
    (x, y)
}

/// Web Mercator: world coordinates `0..1` back to longitude/latitude (degrees).
pub fn world_to_lon_lat(x: f64, y: f64) -> (f64, f64) {
    let lon = x * 360.0 - 180.0;
    let n = std::f64::consts::PI * (1.0 - 2.0 * y);
    let lat = n.sinh().atan().to_degrees();
    (lon, lat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let tile = Tile {
            fill_vertices: vec![
                FillVertex { x: 0, y: 0, class: Class::Water },
                FillVertex { x: 4096, y: 0, class: Class::Water },
                FillVertex { x: 0, y: 4096, class: Class::Water },
            ],
            fill_indices: vec![0, 1, 2],
            line_vertices: vec![
                LineVertex { x: -10, y: 5, ex: 0, ey: 63, class: Class::Motorway as u8 },
                LineVertex { x: -10, y: 5, ex: 0, ey: -63, class: Class::Motorway as u8 },
            ],
            line_indices: vec![0, 1, 0],
            building_vertices: vec![
                BuildingVertex { x: 1, y: 1, height: 120, class: Class::BuildingResidential, colour: NO_COLOUR },
                BuildingVertex { x: 9, y: 1, height: 120, class: Class::Building, colour: palette_index([255, 0, 0]) },
                BuildingVertex { x: 1, y: 9, height: 95, class: Class::BuildingOutbuilding, colour: 253 },
            ],
            building_indices: vec![0, 1, 2],
            labels: vec![
                Label {
                    x: 1,
                    y: 2,
                    class: Class::City,
                    population: 3_700_000,
                    icon: Icon::None,
                    min_zoom: 0,
                    name: "Berlin".into(),
                },
                Label {
                    x: 3,
                    y: 4,
                    class: Class::Station,
                    population: 2,
                    icon: Icon::Station,
                    min_zoom: 120,
                    name: "Berlin Hauptbahnhof".into(),
                },
            ],
            line_labels: vec![LineLabel {
                class: Class::RoadName,
                rank: Class::Primary as u8,
                min_zoom: 130,
                points: vec![(-100, 7), (2000, 9), (5000, -3)],
                name: "Unter den Linden".into(),
            }],
            terrain: TerrainGrid::from_metres(
                &(0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| 30.0 + i as f64 * 0.25).collect::<Vec<_>>(),
            ),
            flags: SOURCE_LOD2_BY,
        };
        let id = TileId::new(10, 550, 335);
        let bytes = tile.encode(id);
        assert_eq!(bytes.len() % 4, 0);
        let view = TileView::parse(&bytes).unwrap();
        assert_eq!(view.id, id);
        assert_eq!(view.fill_vertices.len(), 24);
        assert_eq!(view.index_len, 2);
        assert_eq!(view.line_indices.len(), 6);
        assert_eq!(view.labels[0].name, "Berlin");
        assert_eq!(view.labels[0].population, 3_700_000);
        assert_eq!((view.labels[1].icon, view.labels[1].min_zoom), (Icon::Station, 120));
        assert_eq!(view.line_labels[0].points[2], (5000, -3));
        assert_eq!(view.line_labels[0].name, "Unter den Linden");
        assert_eq!(view.fill_vertices.start % 4, 0);
        assert_eq!(view.line_vertices.start % 4, 0);
        assert_eq!(view.building_vertices.len(), 24);
        assert_eq!(view.building_indices.len(), 6);
        assert_eq!(view.flags, SOURCE_LOD2_BY);
        assert_eq!(view.terrain.as_ref().map(|t| t.sample(1, 0)), Some(30.3));
        let v = &bytes[view.building_vertices.start + 16..view.building_vertices.start + 24];
        assert_eq!((u16_at(v, 4), v[6], v[7]), (95, Class::BuildingOutbuilding as u8, 253));
        assert_eq!(Tile::decode(&bytes).unwrap(), (id, tile));
    }

    #[test]
    fn compression() {
        let tile = Tile {
            labels: vec![Label {
                x: 1,
                y: 2,
                class: Class::City,
                population: 1,
                icon: Icon::None,
                min_zoom: 0,
                name: "A".into(),
            }],
            ..Tile::default()
        };
        let raw = tile.encode(TileId::new(3, 1, 2));
        let packed = compress(&raw);
        assert_eq!(decompress(&packed).unwrap().as_ref(), raw.as_slice());
        assert_eq!(decompress(&raw).unwrap().as_ref(), raw.as_slice());
        assert_eq!(decompress(b"<html>"), Err(Error::Magic));
        let mut broken = packed.clone();
        broken.truncate(packed.len() / 2);
        assert_eq!(decompress(&broken), Err(Error::Compressed));
        // A bomb: more than the limit after inflating.
        let bomb = miniz_oxide::deflate::compress_to_vec_zlib(&vec![0u8; MAX_TILE_LEN + 1], 6);
        assert_eq!(decompress(&bomb), Err(Error::Compressed));
    }

    #[test]
    fn palette_round_trip() {
        assert_eq!(palette(palette_index([255, 255, 255])), Some([255, 255, 255]));
        assert_eq!(palette(palette_index([0, 0, 0])), Some([0, 0, 0]));
        assert_eq!(palette_index([255, 255, 255]), 253);
        assert_eq!(palette(palette_index([128, 128, 128])), Some([131, 131, 131]));
        assert_eq!(palette(palette_index([235, 238, 247])), Some([240, 240, 240]));
        assert_eq!(palette(0), None);
        assert_eq!(palette(254), None);
        for i in 2..=253 {
            let back = palette_index(palette(i).unwrap());
            assert_eq!(palette(back), palette(i), "{i}");
        }
    }

    #[test]
    fn rejects_bad_index_and_truncation() {
        let tile = Tile {
            line_vertices: vec![LineVertex { x: 0, y: 0, ex: 0, ey: 0, class: Class::Minor as u8 }],
            line_indices: vec![5],
            ..Tile::default()
        };
        let bytes = tile.encode(TileId::new(0, 0, 0));
        assert_eq!(TileView::parse(&bytes), Err(Error::Index));
        assert_eq!(TileView::parse(&bytes[..bytes.len() - 1]), Err(Error::Truncated));
        assert_eq!(TileView::parse(b"nope"), Err(Error::Truncated));
    }

    #[test]
    fn terrain_is_linear_in_each_triangle() {
        // A ramp along x: exact everywhere; a single raised corner: linear in its triangles only.
        let ramp: Vec<f64> = (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| (i % TERRAIN_SIZE) as f64).collect();
        let t = TerrainGrid::from_metres(&ramp).unwrap();
        assert!((t.at(384.0, 1000.0) - 1.5).abs() < 1e-9);
        assert!((t.at(-50.0, 0.0)).abs() < 1e-9);
        assert!((t.at(5000.0, 0.0) - 16.0).abs() < 1e-6);
        let mut bump = vec![0.0; TERRAIN_SIZE * TERRAIN_SIZE];
        bump[TERRAIN_SIZE + 1] = 10.0;
        let t = TerrainGrid::from_metres(&bump).unwrap();
        // Cell (0, 0): (1, 1) is its bottom right corner, on the diagonal.
        assert!((t.at(128.0, 128.0) - 5.0).abs() < 1e-9);
        assert!((t.at(192.0, 64.0) - 2.5).abs() < 1e-9);
        assert!(TerrainGrid::from_metres(&[1.0]).is_none());
    }

    #[test]
    fn mercator() {
        let (x, y) = lon_lat_to_world(13.4, 52.52);
        let (lon, lat) = world_to_lon_lat(x, y);
        assert!((lon - 13.4).abs() < 1e-9 && (lat - 52.52).abs() < 1e-9);
        assert_eq!(lon_lat_to_world(0.0, 0.0), (0.5, 0.5));
    }

    #[test]
    fn versions_outside_the_range_are_named() {
        let mut bytes = Tile::default().encode(TileId::new(3, 1, 2));
        for (v, ok) in [(VERSION - 1, false), (VERSION, true), (VERSION + 1, false)] {
            bytes[4..6].copy_from_slice(&v.to_le_bytes());
            let parsed = TileView::parse(&bytes);
            assert_eq!(parsed.is_ok(), ok, "version {v}");
            if let Err(e) = parsed {
                assert_eq!(e, Error::Version(v));
                assert!(e.to_string().contains(&format!("this engine reads {}", supported_versions())), "{e}");
            }
        }
    }

    #[test]
    fn added_line_classes_parse_and_unknown_line_classes_are_tolerated() {
        let id = TileId::new(14, 1, 2);
        for class in [POWER_LINE, PARCEL, 47] {
            let tile = Tile {
                line_vertices: vec![
                    LineVertex { x: 0, y: 0, ex: 0, ey: 63, class },
                    LineVertex { x: 0, y: 0, ex: 0, ey: -63, class },
                    LineVertex { x: 9, y: 0, ex: 0, ey: 63, class },
                ],
                line_indices: vec![0, 1, 2],
                ..Tile::default()
            };
            let bytes = tile.encode(id);
            assert!(TileView::parse(&bytes).is_ok(), "class {class}");
            assert_eq!(Tile::decode(&bytes).unwrap().1.line_vertices[0].class, class);
        }
        let tile = Tile { line_vertices: vec![LineVertex { x: 0, y: 0, ex: 0, ey: 0, class: 64 }], ..Tile::default() };
        assert_eq!(TileView::parse(&tile.encode(id)), Err(Error::Class(64)));
        for (class, name, zoom) in ADDED_LINE_CLASSES {
            assert!(Class::from_u8(class).is_some() && is_line_class(class), "{name}");
            assert_eq!(line_min_zoom(class), Some(zoom));
        }
        assert_eq!(line_min_zoom(Class::Motorway as u8), Some(5));
    }

    #[test]
    fn sources_as_data() {
        assert_eq!(SOURCE_INFO.len(), SOURCES.len());
        let mut ids = std::collections::HashSet::new();
        for (info, (bit, text)) in SOURCE_INFO.iter().zip(SOURCES) {
            assert_eq!((info.bit, info.text), (bit, text));
            assert!(ids.insert(info.id), "{} twice", info.id);
            assert!(!info.id.contains(['\t', '\n']) && !info.text.contains(['\t', '\n']));
            assert_eq!(info.licence.is_empty(), info.url.is_empty(), "{}", info.id);
        }
        for (state, bit) in LOD2_STATES.iter().zip(0..) {
            assert_eq!(source(&format!("lod2-{state}")).map(|s| s.bit), Some(1 << bit));
        }
        assert_eq!(source("osm"), Some(&OPENSTREETMAP));
        assert_eq!(source("terrain-bkg-dgm200").map(|s| s.bit), Some(SOURCE_TERRAIN));
        assert!(source("nope").is_none());
    }
}
