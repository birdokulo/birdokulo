// SPDX-License-Identifier: AGPL-3.0-or-later
//! LoD2 building models (CityGML 1.0, as the German states publish them; ETRS89 / UTM zone 32 or 33).
//!
//! Only what the map needs is read: per `bldg:Building`, the polygons of its wall, roof and ground surfaces
//! (`gml:posList`, exterior and interior rings). The files come from outside, so the reader is a plain tag scanner
//! that never trusts a number or a length: anything it cannot read is skipped. `gml:pos` lists, other surface
//! types and textures are not read (OPEN).

use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use birdokulo_map_format::{Class, NO_COLOUR, lon_lat_to_world};
use rayon::prelude::*;

use crate::buildings::{Building, Kind, SurfaceInfo, Surfaces, metres_per_world};
use crate::geom::{P, ring_area};

/// A LoD2 building and its footprint (world coordinates), which replaces OpenStreetMap buildings there.
#[derive(Debug)]
pub struct Model {
    pub building: Building,
    pub footprint: Vec<P>,
}

/// ETRS89 / UTM (GRS80) to longitude and latitude in degrees, by Krüger's series (error well below a millimetre in
/// the zone). ETRS89 and WGS 84 differ by well under a metre in Germany – below what a map shows.
pub fn utm_to_lon_lat(zone: u8, easting: f64, northing: f64) -> (f64, f64) {
    let a = 6_378_137.0;
    let f = 1.0 / 298.257_222_101;
    let k0 = 0.9996;
    let n = f / (2.0 - f);
    let (n2, n3) = (n * n, n * n * n);
    let big_a = a / (1.0 + n) * (1.0 + n2 / 4.0 + n2 * n2 / 64.0);
    let beta = [n / 2.0 - 2.0 * n2 / 3.0 + 37.0 * n3 / 96.0, n2 / 48.0 + n3 / 15.0, 17.0 * n3 / 480.0];
    let delta = [2.0 * n - 2.0 * n2 / 3.0 - 2.0 * n3, 7.0 * n2 / 3.0 - 8.0 * n3 / 5.0, 56.0 * n3 / 15.0];
    let xi = northing / (k0 * big_a);
    let eta = (easting - 500_000.0) / (k0 * big_a);
    let (mut xi_p, mut eta_p) = (xi, eta);
    for (j, b) in beta.iter().enumerate() {
        let k = 2.0 * (j + 1) as f64;
        xi_p -= b * (k * xi).sin() * (k * eta).cosh();
        eta_p -= b * (k * xi).cos() * (k * eta).sinh();
    }
    let chi = (xi_p.sin() / eta_p.cosh()).asin();
    let mut phi = chi;
    for (j, d) in delta.iter().enumerate() {
        phi += d * (2.0 * (j + 1) as f64 * chi).sin();
    }
    let lambda0 = (zone as f64 * 6.0 - 183.0).to_radians();
    let lambda = lambda0 + (eta_p.sinh() / xi_p.cos()).atan();
    (lambda.to_degrees(), phi.to_degrees())
}

/// Longitude and latitude in degrees to ETRS89 / UTM (GRS80) easting and northing in a given zone, by Krüger's
/// series (the inverse of [`utm_to_lon_lat`]).
pub fn utm_from_lon_lat(zone: u8, lon: f64, lat: f64) -> (f64, f64) {
    let a = 6_378_137.0;
    let f: f64 = 1.0 / 298.257_222_101;
    let k0 = 0.9996;
    let n = f / (2.0 - f);
    let (n2, n3) = (n * n, n * n * n);
    let big_a = a / (1.0 + n) * (1.0 + n2 / 4.0 + n2 * n2 / 64.0);
    let alpha = [n / 2.0 - 2.0 * n2 / 3.0 + 5.0 * n3 / 16.0, 13.0 * n2 / 48.0 - 3.0 * n3 / 5.0, 61.0 * n3 / 240.0];
    let phi = lat.to_radians();
    let lambda = lon.to_radians() - (zone as f64 * 6.0 - 183.0).to_radians();
    let e = (f * (2.0 - f)).sqrt();
    let t = (phi.sin().atanh() - e * (e * phi.sin()).atanh()).sinh();
    let xi_p = t.atan2(lambda.cos());
    let eta_p = (lambda.sin() / (1.0 + t * t).sqrt()).atanh();
    let (mut xi, mut eta) = (xi_p, eta_p);
    for (j, al) in alpha.iter().enumerate() {
        let k = 2.0 * (j + 1) as f64;
        xi += al * (k * xi_p).sin() * (k * eta_p).cosh();
        eta += al * (k * xi_p).cos() * (k * eta_p).sinh();
    }
    (500_000.0 + k0 * big_a * eta, k0 * big_a * xi)
}

/// The text between the end of the next `open` tag after `from` and the following `close`, and where it ends.
fn element<'a>(s: &'a str, from: usize, open: &str, close: &str) -> Option<(usize, &'a str, usize)> {
    let start = from + s.get(from..)?.find(open)?;
    let body = start + s[start..].find('>')? + 1;
    let end = body + s[body..].find(close)?;
    Some((start, &s[body..end], end + close.len()))
}

fn elements<'a>(s: &'a str, open: &'a str, close: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (_, body, end) = element(s, at, open, close)?;
        at = end;
        Some(body)
    })
}

/// A 3D ring from a `gml:posList` (closing point dropped), or none if it is not a list of finite triples.
fn ring(pos_list: &str) -> Option<Vec<[f64; 3]>> {
    let numbers: Vec<f64> = pos_list.split_ascii_whitespace().map(|t| t.parse::<f64>().ok()).collect::<Option<_>>()?;
    if !numbers.len().is_multiple_of(3) || numbers.len() < 9 || numbers.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut points: Vec<[f64; 3]> = numbers.as_chunks::<3>().0.to_vec();
    if points.len() > 3 && points.first() == points.last() {
        points.pop();
    }
    (points.len() >= 3).then_some(points)
}

/// Polygons of a surface: each the exterior ring, then the interior rings.
fn polygons(surface: &str) -> Vec<Vec<Vec<[f64; 3]>>> {
    elements(surface, "<gml:Polygon", "</gml:Polygon>")
        .filter_map(|polygon| {
            let exterior = element(polygon, 0, "<gml:exterior", "</gml:exterior>")?.1;
            let mut rings = vec![ring(element(exterior, 0, "<gml:posList", "</gml:posList>")?.1)?];
            for interior in elements(polygon, "<gml:interior", "</gml:interior>") {
                if let Some(r) = element(interior, 0, "<gml:posList", "</gml:posList>").and_then(|(_, l, _)| ring(l)) {
                    rings.push(r);
                }
            }
            Some(rings)
        })
        .collect()
}

/// Newell's normal of a ring (not normalised).
fn newell(points: &[[f64; 3]]) -> [f64; 3] {
    let mut n = [0.0; 3];
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

/// Triangulates a planar polygon in 3D: projected onto the coordinate plane it is most parallel to.
fn triangulate(rings: &[Vec<[f64; 3]>], normal: [f64; 3]) -> Vec<u32> {
    let drop = (0..3).max_by(|a, b| normal[*a].abs().total_cmp(&normal[*b].abs())).unwrap_or(2);
    let (u, v) = match drop {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let mut coords = Vec::new();
    let mut holes = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        if i > 0 {
            holes.push(coords.len() / 2);
        }
        for p in ring {
            coords.push(p[u]);
            coords.push(p[v]);
        }
    }
    earcutr::earcut(&coords, &holes, 2).map(|t| t.into_iter().map(|i| i as u32).collect()).unwrap_or_default()
}

/// Where a CityGML document is: a file, an entry of a ZIP file, or – for a ZIP inside a ZIP (Bremen) – every
/// document of the inner ZIP.
#[derive(Clone, Debug)]
pub enum Place {
    File(PathBuf),
    Entry(PathBuf, crate::zip::Entry),
    Nested(PathBuf, crate::zip::Entry),
}

/// A unit of LoD2 data and the longitudes its buildings lie in: the preparation reads, per band of longitude, only
/// the units that reach into it, so that the models of all of Germany never have to be in memory at once.
#[derive(Clone, Debug)]
pub struct Unit {
    pub place: Place,
    pub source: u32,
    pub lon: (f64, f64),
}

/// How much of a document's start is read to find its extent.
const HEAD: u64 = 64 << 10;
/// Half the width (degrees of longitude) assumed around a document's first coordinates when it has no envelope of
/// its own (Sachsen: envelopes only per building). The states' tiles are 1–2 km wide, well inside.
const NO_ENVELOPE: f64 = 0.1;

fn is_document(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".gml") || n.ends_with(".xml")
}

fn is_zip(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
}

/// The units of a CityGML file, a ZIP file, or every `.gml`, `.xml` and `.zip` file under a directory (sorted, so
/// the order is stable). Documents without buildings are left out.
pub fn index(path: &Path, source: u32) -> Result<Vec<Unit>> {
    let mut files = Vec::new();
    if path.is_dir() {
        let mut dirs = vec![path.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).with_context(|| dir.display().to_string())? {
                let p = entry?.path();
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if p.is_dir() {
                    dirs.push(p);
                } else if is_document(name) || is_zip(name) {
                    files.push(p);
                }
            }
        }
    } else {
        files.push(path.to_path_buf());
    }
    files.sort();
    let lists: Vec<Result<Vec<Unit>>> = files.par_iter().map(|f| index_file(f, source)).collect();
    let mut units = Vec::new();
    for l in lists {
        units.extend(l?);
    }
    Ok(units)
}

fn index_file(path: &Path, source: u32) -> Result<Vec<Unit>> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !is_zip(name) {
        let head = {
            use std::io::Read;
            let mut head = Vec::new();
            File::open(path).with_context(|| path.display().to_string())?.take(HEAD).read_to_end(&mut head)?;
            head
        };
        let complete = head.len() < HEAD as usize;
        let place = Place::File(path.to_path_buf());
        return Ok(extent(&head, complete, &place, source)?
            .map(|lon| Unit { place, source, lon })
            .into_iter()
            .collect());
    }
    let mut f = File::open(path).with_context(|| path.display().to_string())?;
    // Some servers answer a missing tile with an HTML page under the ZIP's name (Sachsen: 20 of 4,938 files):
    // left out with a warning; a damaged ZIP still stops the run.
    let mut magic = [0u8; 2];
    {
        use std::io::Read;
        if f.read(&mut magic)? < 2 || magic != *b"PK" {
            eprintln!("warning: {} is not a ZIP file, left out", path.display());
            return Ok(Vec::new());
        }
    }
    let mut units = Vec::new();
    for entry in crate::zip::entries(&mut f).with_context(|| path.display().to_string())? {
        if is_document(&entry.name) {
            let head = crate::zip::read(&mut f, &entry, Some(HEAD))?;
            let complete = entry.size <= HEAD;
            let place = Place::Entry(path.to_path_buf(), entry);
            if let Some(lon) = extent(&head, complete, &place, source)? {
                units.push(Unit { place, source, lon });
            }
        } else if is_zip(&entry.name) {
            let place = Place::Nested(path.to_path_buf(), entry);
            let (models, _) = read_unit(&Unit { place: place.clone(), source, lon: (0.0, 0.0) })?;
            if let Some(lon) = centres(&models) {
                units.push(Unit { place, source, lon });
            }
        }
    }
    Ok(units)
}

/// The longitudes a document's buildings lie in: from the envelope of the whole document, else around its first
/// coordinates, else (a start without either) from reading it all. `None`: no buildings.
fn extent(head: &[u8], complete: bool, place: &Place, source: u32) -> Result<Option<(f64, f64)>> {
    let text = String::from_utf8_lossy(head);
    if complete && !text.contains("<bldg:Building") {
        return Ok(None);
    }
    if let Some(zone) = zone(&text) {
        let first_member = text.find("cityObjectMember").unwrap_or(text.len());
        let corner = |tag: &str| -> Option<[f64; 2]> {
            let open = text.find(&format!("<gml:{tag}"))?;
            let start = open + text[open..].find('>')? + 1;
            let mut v = text[start..].split(['<', ' ', '\n', '\t', '\r']).filter(|s| !s.is_empty());
            let e: f64 = v.next()?.parse().ok()?;
            let n: f64 = v.next()?.parse().ok()?;
            (e.is_finite() && n.is_finite()).then_some([e, n])
        };
        let envelope = text.find("<gml:Envelope").filter(|&i| i < first_member);
        if let (Some(_), Some(lo), Some(hi)) = (envelope, corner("lowerCorner"), corner("upperCorner")) {
            let lons = [[lo[0], lo[1]], [lo[0], hi[1]], [hi[0], lo[1]], [hi[0], hi[1]]]
                .map(|[e, n]| utm_to_lon_lat(zone, e, n).0);
            let (w, east) = lons.iter().fold((f64::MAX, f64::MIN), |a, &l| (a.0.min(l), a.1.max(l)));
            return Ok(Some((w - 1e-3, east + 1e-3)));
        }
        if let Some(p) = corner("posList").or_else(|| corner("lowerCorner")) {
            let lon = utm_to_lon_lat(zone, p[0], p[1]).0;
            return Ok(Some((lon - NO_ENVELOPE, lon + NO_ENVELOPE)));
        }
    }
    let (models, _) = read_unit(&Unit { place: place.clone(), source, lon: (0.0, 0.0) })?;
    Ok(centres(&models))
}

/// The longitudes of the models' centres.
fn centres(models: &[Model]) -> Option<(f64, f64)> {
    let lon = |m: &Model| m.building.centre[0] * 360.0 - 180.0;
    let w = models.iter().map(lon).reduce(f64::min)?;
    let e = models.iter().map(lon).reduce(f64::max)?;
    Some((w - 1e-6, e + 1e-6))
}

/// Reads the LoD2 buildings of a unit; also returns how many were skipped.
pub fn read_unit(unit: &Unit) -> Result<(Vec<Model>, usize)> {
    match &unit.place {
        Place::File(path) => {
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            parse(&text, &path.display().to_string(), unit.source)
        }
        Place::Entry(path, entry) => {
            let mut f = File::open(path).with_context(|| path.display().to_string())?;
            let bytes = crate::zip::read(&mut f, entry, None).with_context(|| path.display().to_string())?;
            let name = format!("{}: {}", path.display(), entry.name);
            parse(&String::from_utf8(bytes).with_context(|| name.clone())?, &name, unit.source)
        }
        Place::Nested(path, entry) => {
            let mut f = File::open(path).with_context(|| path.display().to_string())?;
            let inner = crate::zip::read(&mut f, entry, None).with_context(|| path.display().to_string())?;
            let mut inner = std::io::Cursor::new(inner);
            let (mut models, mut skipped) = (Vec::new(), 0);
            for e in crate::zip::entries(&mut inner)? {
                if !is_document(&e.name) {
                    continue;
                }
                let name = format!("{}: {}: {}", path.display(), entry.name, e.name);
                let bytes = crate::zip::read(&mut inner, &e, None).with_context(|| name.clone())?;
                let (m, s) = parse(&String::from_utf8(bytes).with_context(|| name.clone())?, &name, unit.source)?;
                models.extend(m);
                skipped += s;
            }
            Ok((models, skipped))
        }
    }
}

/// Reads all LoD2 buildings under a path (see `index`); for checking the data.
pub fn read_all(path: &Path, source: u32) -> Result<Vec<Model>> {
    let units = index(path, source)?;
    let lists: Vec<Result<(Vec<Model>, usize)>> = units.par_iter().map(read_unit).collect();
    let (mut models, mut skipped) = (Vec::new(), 0);
    for l in lists {
        let (m, s) = l?;
        models.extend(m);
        skipped += s;
    }
    eprintln!("{}: {} documents, {} LoD2 buildings, {skipped} skipped", path.display(), units.len(), models.len());
    Ok(models)
}

/// The UTM zone from the first `srsName` that names one: the AdV URN (`urn:adv:crs:ETRS89_UTM32*DE_DHHN2016_NH`),
/// an EPSG code (`EPSG::25832`) or an OGC compound URN (`urn:ogc:def:crs,crs:EPSG:6.12:25833,…`). Only the
/// attribute is read: coordinates may contain the same digits.
fn zone(text: &str) -> Option<u8> {
    text.match_indices("srsName=\"").find_map(|(i, m)| {
        let value = text[i + m.len()..].split('"').next()?;
        let z32 = value.contains("UTM32") || value.contains("25832");
        let z33 = value.contains("UTM33") || value.contains("25833");
        match (z32, z33) {
            (true, false) => Some(32),
            (false, true) => Some(33),
            _ => None,
        }
    })
}

/// Reads the LoD2 buildings of a CityGML file; `source` is the bit of `birdokulo_map_format::SOURCES` to name.
fn parse(text: &str, name: &str, source: u32) -> Result<(Vec<Model>, usize)> {
    // Some states publish tiles without buildings (and without a reference system).
    if !text.contains("<bldg:Building") {
        return Ok((Vec::new(), 0));
    }
    let Some(zone) = zone(text) else {
        bail!("{name}: no srsName of UTM zone 32 or 33 (EPSG:25832/25833)");
    };
    let mut models = Vec::new();
    let mut skipped = 0;
    for building in elements(text, "<bldg:Building ", "</bldg:Building>") {
        match model(building, zone) {
            Some(mut m) => {
                m.building.source = source;
                models.push(m)
            }
            None => skipped += 1,
        }
    }
    Ok((models, skipped))
}

/// The use of a LoD2 building from its first `bldg:function`: an ALKIS code `<object type>_<function>` (or the
/// function alone). `31001` is a building (AX_Gebaeude, its *Gebäudefunktion*), `51009` other structures (roofs over
/// open spaces), `53001` structures of transport. Unknown or unspecified (`9998`): [`Class::Building`]. The ranges
/// follow the ALKIS feature catalogue (GeoInfoDok); OPEN: checked against the full code list only for the samples.
fn function(building: &str) -> Class {
    let Some(value) = elements(building, "<bldg:function", "</bldg:function>").next().map(str::trim) else {
        return Class::Building;
    };
    let (kind, code) = value.split_once('_').unwrap_or(("31001", value));
    let Ok(code) = code.parse::<u32>() else { return Class::Building };
    match kind {
        "51009" => return Class::BuildingOutbuilding,
        "53001" => return Class::BuildingTransport,
        "31001" => {}
        _ => return Class::Building,
    }
    match code {
        1000..=1399 => Class::BuildingResidential,
        2000..=2099 | 2310 => Class::BuildingCommercial,
        2100..=2299 | 2320 | 2500..=2699 => Class::BuildingIndustrial,
        2463 | 2464 | 2700..=2799 => Class::BuildingOutbuilding,
        2400..=2499 | 3090..=3099 => Class::BuildingTransport,
        3040..=3049 => Class::BuildingReligious,
        3000..=3299 => Class::BuildingPublic,
        _ => Class::Building,
    }
}

fn model(building: &str, zone: u8) -> Option<Model> {
    let kinds = [("<bldg:RoofSurface", "</bldg:RoofSurface>"), ("<bldg:WallSurface", "</bldg:WallSurface>")];
    let ground: Vec<Vec<Vec<[f64; 3]>>> =
        elements(building, "<bldg:GroundSurface", "</bldg:GroundSurface>").flat_map(polygons).collect();
    let mut parts: Vec<(bool, Vec<Vec<[f64; 3]>>)> = Vec::new();
    for (k, (open, close)) in kinds.iter().enumerate() {
        for surface in elements(building, open, close) {
            parts.extend(polygons(surface).into_iter().map(|p| (k == 0, p)));
        }
    }
    if parts.is_empty() {
        return None;
    }
    // The ground: the lowest point of the ground surfaces (else of all surfaces); the centre: of the ground's
    // outline (else of everything).
    let all = || parts.iter().flat_map(|(_, p)| p.iter().flatten());
    let base = ground
        .iter()
        .flatten()
        .flatten()
        .map(|p| p[2])
        .reduce(f64::min)
        .or_else(|| all().map(|p| p[2]).reduce(f64::min))?;
    let outline: Vec<[f64; 3]> = match ground.iter().max_by(|a, b| {
        let area = |p: &Vec<Vec<[f64; 3]>>| newell(&p[0])[2].abs();
        area(a).total_cmp(&area(b))
    }) {
        Some(g) => g[0].clone(),
        None => all().copied().collect(),
    };
    let n = outline.len() as f64;
    let centre_utm = outline.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n]);
    let to_world = |e: f64, north: f64| -> P {
        let (lon, lat) = utm_to_lon_lat(zone, e, north);
        let (x, y) = lon_lat_to_world(lon, lat);
        [x, y]
    };
    let centre = to_world(centre_utm[0], centre_utm[1]);

    let mut surfaces = Surfaces::default();
    for (roof, rings) in parts {
        let raw = newell(&rings[0]);
        let len = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt();
        if len < 1e-9 {
            continue;
        }
        let triangles = triangulate(&rings, raw);
        if triangles.is_empty() {
            continue;
        }
        // Normal in east, north, up; turned so that roofs face up and walls face away from the centre.
        let mut normal = [raw[0] / len, raw[1] / len, raw[2] / len];
        let points: Vec<&[f64; 3]> = rings.iter().flatten().collect();
        let k = points.len() as f64;
        let mid = points.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / k, a[1] + p[1] / k]);
        let away = (mid[0] - centre_utm[0]) * normal[0] + (mid[1] - centre_utm[1]) * normal[1];
        if (roof && normal[2] < 0.0) || (!roof && away < 0.0) {
            normal = normal.map(|v| -v);
        }
        let first = surfaces.points.len() as u32;
        surfaces.points.extend(points.iter().map(|p| {
            let w = to_world(p[0], p[1]);
            [(w[0] - centre[0]) as f32, (w[1] - centre[1]) as f32, (p[2] - base) as f32]
        }));
        surfaces.triangles.extend(triangles.iter().map(|i| first + i));
        // y of the tiles points south.
        surfaces.parts.push(SurfaceInfo {
            roof,
            normal: [normal[0] as f32, -normal[1] as f32, normal[2] as f32],
            first,
        });
    }
    if surfaces.parts.is_empty() {
        return None;
    }
    surfaces.points.shrink_to_fit();
    surfaces.triangles.shrink_to_fit();
    surfaces.parts.shrink_to_fit();
    let footprint: Vec<P> = outline.iter().map(|p| to_world(p[0], p[1])).collect();
    let m = metres_per_world(centre[1]);
    let area = ring_area(&footprint).abs() * m * m;
    Some(Model {
        building: Building {
            centre,
            area,
            source: 0,
            part: false,
            class: function(building),
            colour: NO_COLOUR,
            kind: Kind::Mesh(surfaces),
        },
        footprint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_from_functions() {
        let f = |v: &str| function(&format!("<bldg:Building><bldg:function>{v}</bldg:function></bldg:Building>"));
        assert_eq!(f("31001_1010"), Class::BuildingResidential);
        assert_eq!(f("31001_2050"), Class::BuildingCommercial);
        assert_eq!(f("31001_2120"), Class::BuildingIndustrial);
        assert_eq!(f("31001_2463"), Class::BuildingOutbuilding);
        assert_eq!(f("31001_3041"), Class::BuildingReligious);
        assert_eq!(f("31001_3021"), Class::BuildingPublic);
        assert_eq!(f("31001_3091"), Class::BuildingTransport);
        assert_eq!(f("31001_9998"), Class::Building);
        assert_eq!(f("51009_1610"), Class::BuildingOutbuilding);
        assert_eq!(f("1000"), Class::BuildingResidential);
        assert_eq!(function("<bldg:Building></bldg:Building>"), Class::Building);
    }

    #[test]
    fn utm_inverse() {
        // Reference values from PROJ 9 (`cs2cs EPSG:25832|EPSG:25833 EPSG:4326 -f %.9f`, 2026-12-11), inside the
        // zones and up to 3° past their central meridians.
        let cases = [
            (32, 697_000.0, 5_327_000.0, 11.644374980, 48.065829773),
            (32, 280_000.0, 5_200_000.0, 6.110624732, 46.917055402),
            (32, 720_000.0, 5_900_000.0, 12.294218138, 53.203720708),
            (32, 500_000.0, 5_500_000.0, 9.000000000, 49.652542924),
            (33, 390_000.0, 5_820_000.0, 13.378811770, 52.518995313),
            (33, 800_000.0, 6_000_000.0, 19.584881842, 54.060679728),
            (33, 300_000.0, 5_650_000.0, 12.151550981, 50.966834882),
        ];
        for (zone, e, n, lon, lat) in cases {
            let (x, y) = utm_to_lon_lat(zone, e, n);
            // 1e-8° is about a millimetre.
            assert!((x - lon).abs() < 1e-8 && (y - lat).abs() < 1e-8, "{zone} {e} {n}: {x} {y}");
            let (e2, n2) = super::utm_from_lon_lat(zone, lon, lat);
            assert!((e2 - e).abs() < 1e-3 && (n2 - n).abs() < 1e-3, "{zone} {lon} {lat}: {e2} {n2}");
        }
    }

    #[test]
    fn extent_from_the_envelope_or_the_first_coordinates() {
        let place = Place::File(PathBuf::new());
        let tile = r#"<core:CityModel><gml:boundedBy><gml:Envelope srsName="urn:adv:crs:ETRS89_UTM33*DE_DHHN2016_NH">
<gml:lowerCorner srsDimension="3">390000.0 5820000.0 NaN</gml:lowerCorner>
<gml:upperCorner srsDimension="3">391000.0 5821000.0 NaN</gml:upperCorner></gml:Envelope></gml:boundedBy>
<core:cityObjectMember><bldg:Building gml:id="a">"#;
        let (w, e) = extent(tile.as_bytes(), false, &place, 0).unwrap().unwrap();
        // 390–391 km east in zone 33 at 52.5° N: about 13.379–13.394° E.
        assert!((w - 13.378).abs() < 0.002 && (e - 13.395).abs() < 0.002, "{w} {e}");
        // Sachsen: envelopes only inside the buildings – a window around the first one.
        let sn = r#"<core:CityModel><core:cityObjectMember><bldg:Building gml:id="a"><gml:boundedBy>
<gml:Envelope srsName="urn:ogc:def:crs,crs:EPSG:6.12:25833,crs:EPSG:6.12:7837">
<gml:lowerCorner>390000.0 5820000.0 40</gml:lowerCorner><gml:upperCorner>390010 5820010 50</gml:upperCorner>"#;
        let (w, e) = extent(sn.as_bytes(), false, &place, 0).unwrap().unwrap();
        assert!((e - w - 2.0 * NO_ENVELOPE).abs() < 1e-9 && w < 13.379 && e > 13.379);
        // A whole document without buildings.
        assert!(extent(b"<core:CityModel></core:CityModel>", true, &place, 0).unwrap().is_none());
    }

    #[test]
    fn zones() {
        assert_eq!(super::zone(r#"<gml:Envelope srsName="urn:adv:crs:ETRS89_UTM32*DE_DHHN2016_NH">"#), Some(32));
        assert_eq!(super::zone(r#"<x srsName="urn:ogc:def:crs,crs:EPSG:6.12:25833,crs:EPSG:6.12:7837">"#), Some(33));
        // Digits in coordinates do not count.
        assert_eq!(super::zone("<gml:posList>325832.5 5825833.1 40</gml:posList>"), None);
    }

    #[test]
    fn reads_a_building() {
        let gml = r#"<bldg:Building gml:id="b1">
<bldg:boundedBy><bldg:GroundSurface><gml:Polygon><gml:exterior><gml:LinearRing><gml:posList srsDimension="3">
697000 5327000 500 697010 5327000 500 697010 5327010 500 697000 5327010 500 697000 5327000 500
</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon></bldg:GroundSurface></bldg:boundedBy>
<bldg:boundedBy><bldg:RoofSurface><gml:Polygon><gml:exterior><gml:LinearRing><gml:posList srsDimension="3">
697000 5327000 506 697000 5327010 506 697010 5327010 506 697010 5327000 506 697000 5327000 506
</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon></bldg:RoofSurface></bldg:boundedBy>
<bldg:boundedBy><bldg:WallSurface><gml:Polygon><gml:exterior><gml:LinearRing><gml:posList srsDimension="3">
697000 5327000 500 697000 5327000 506 697010 5327000 506 697010 5327000 500 697000 5327000 500
</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon></bldg:WallSurface></bldg:boundedBy>
<bldg:boundedBy><bldg:WallSurface><gml:Polygon><gml:exterior><gml:LinearRing><gml:posList>1 2 nonsense</gml:posList>
</gml:LinearRing></gml:exterior></gml:Polygon></bldg:WallSurface></bldg:boundedBy>
"#;
        let m = model(gml, 32).unwrap();
        let Kind::Mesh(surfaces) = &m.building.kind else { panic!() };
        assert_eq!(surfaces.parts.len(), 2);
        let roof = surfaces.parts.iter().position(|s| s.roof).unwrap();
        let (from, to) = (
            surfaces.parts[roof].first as usize,
            surfaces.parts.get(roof + 1).map_or(surfaces.points.len(), |n| n.first as usize),
        );
        assert!(
            surfaces.parts[roof].normal[2] > 0.99
                && surfaces.points[from..to].iter().all(|p| (p[2] - 6.0).abs() < 1e-5)
        );
        // The wall on the south side faces south (+y in tile terms).
        let wall = surfaces.parts.iter().find(|s| !s.roof).unwrap();
        assert!(wall.normal[1] > 0.99, "{:?}", wall.normal);
        assert!((m.building.area - 100.0).abs() < 2.0, "{}", m.building.area);
    }
}
