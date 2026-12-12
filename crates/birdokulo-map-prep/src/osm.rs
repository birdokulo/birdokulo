// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reads what the map needs from an `.osm.pbf` file, in three parallel passes: relations and tagged ways, the ways
//! the relations need, the nodes all of them need (and place nodes for labels).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use birdokulo_map_format::{Class, lon_lat_to_world};
use osmpbf::{BlobDecode, BlobReader, Element, RelMemberType};
use rayon::prelude::*;

use crate::geom::{P, point_in_ring, ring_area};
use crate::labels::{self, Labels, NodeLabels, WayLabels};

/// A line to draw.
#[derive(Debug)]
pub struct LineFeature {
    pub class: Class,
    /// The lowest zoom level the line is drawn at (its class's, later for motorway links and the like).
    pub min_zoom: u8,
    pub points: Vec<P>,
}

/// A polygon to fill: outer ring first, then its holes.
#[derive(Debug)]
pub struct AreaFeature {
    pub class: Class,
    pub rings: Vec<Vec<P>>,
}

/// A place name.
#[derive(Debug)]
pub struct PlaceFeature {
    pub class: Class,
    pub point: P,
    pub population: u32,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct Data {
    pub lines: Vec<LineFeature>,
    pub areas: Vec<AreaFeature>,
    pub places: Vec<PlaceFeature>,
    /// Streets, rivers, stations, points of interest, house numbers, named areas (`labels.rs`).
    pub labels: Labels,
}

fn line_class(tags: &HashMap<&str, &str>) -> Option<Class> {
    if let Some(h) = tags.get("highway") {
        return match *h {
            "motorway" | "motorway_link" => Some(Class::Motorway),
            "trunk" | "trunk_link" => Some(Class::Trunk),
            "primary" | "primary_link" => Some(Class::Primary),
            "secondary" | "secondary_link" => Some(Class::Secondary),
            "tertiary" | "tertiary_link" => Some(Class::Tertiary),
            "residential" | "unclassified" | "living_street" => Some(Class::Minor),
            "service" => Some(Class::Service),
            "footway" | "path" | "pedestrian" | "cycleway" | "steps" => Some(Class::Path),
            _ => None,
        };
    }
    if tags.get("railway") == Some(&"rail") && !tags.contains_key("service") {
        return Some(Class::Rail);
    }
    if let Some(w) = tags.get("waterway") {
        return match *w {
            "river" => Some(Class::River),
            "canal" => Some(Class::Canal),
            "stream" => Some(Class::Stream),
            _ => None,
        };
    }
    if tags.get("natural") == Some(&"coastline") {
        return Some(Class::Coastline);
    }
    None
}

/// The fill of a closed way or multipolygon, by precedence: water, then what lies on the ground in towns
/// (squares, pitches, parks), then land cover and land use.
fn area_class(tags: &HashMap<&str, &str>) -> Option<Class> {
    let tag = |k: &str| tags.get(k).copied();
    if matches!(tag("natural"), Some("water"))
        || matches!(tag("landuse"), Some("reservoir" | "basin"))
        || matches!(tag("waterway"), Some("riverbank"))
    {
        return Some(Class::Water);
    }
    // A street drawn as an area, a square, a market place (a closed `highway=pedestrian` without `area=yes` is a
    // street that runs in a loop: a line).
    if (matches!(tag("highway"), Some("pedestrian" | "footway")) && tag("area") == Some("yes"))
        || matches!(tag("area:highway"), Some("pedestrian" | "footway"))
        || tag("place") == Some("square")
        || tag("amenity") == Some("marketplace")
    {
        return Some(Class::Pedestrian);
    }
    if matches!(tag("leisure"), Some("pitch" | "track" | "sports_centre" | "stadium")) {
        return Some(Class::Pitch);
    }
    if matches!(tag("leisure"), Some("park" | "garden" | "playground" | "dog_park"))
        || tag("landuse") == Some("cemetery")
        || tag("amenity") == Some("grave_yard")
    {
        return Some(Class::Park);
    }
    if tag("natural") == Some("wood") || tag("landuse") == Some("forest") {
        return Some(Class::Forest);
    }
    if matches!(tag("landuse"), Some("grass" | "meadow" | "village_green" | "recreation_ground" | "allotments"))
        || matches!(tag("natural"), Some("grassland" | "heath"))
        || tag("leisure") == Some("golf_course")
    {
        return Some(Class::Grass);
    }
    match tag("landuse") {
        Some("industrial" | "commercial" | "retail" | "railway" | "garages") => Some(Class::Industrial),
        Some("residential") => Some(Class::Residential),
        _ => None,
    }
}

fn place_class(place: &str) -> Option<Class> {
    match place {
        "state" => Some(Class::State),
        "city" => Some(Class::City),
        "town" => Some(Class::Town),
        "village" => Some(Class::Village),
        "suburb" => Some(Class::Suburb),
        "hamlet" => Some(Class::Hamlet),
        _ => None,
    }
}

fn parse_population(text: &str) -> u32 {
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | ',')).collect();
    digits.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)
}

#[derive(Debug, Default)]
struct Pass1 {
    /// Tagged ways: id, class, is area, minimum zoom, node ids.
    ways: Vec<(i64, Class, bool, u8, Vec<i64>)>,
    /// Multipolygon relations: class, (way id, is outer).
    multipolygons: Vec<(Class, Vec<(i64, bool)>)>,
    /// Administrative boundaries: way id, class.
    boundaries: Vec<(i64, Class)>,
    labels: WayLabels,
}

fn blobs(path: &Path) -> Result<impl ParallelIterator<Item = osmpbf::PrimitiveBlock>> {
    let reader = BlobReader::from_path(path).with_context(|| format!("opening {}", path.display()))?;
    Ok(reader.par_bridge().filter_map(|blob| match blob.ok()?.decode().ok()? {
        BlobDecode::OsmData(block) => Some(block),
        _ => None,
    }))
}

/// When the extract was taken: the replication timestamp of its header (osmosis_replication_timestamp, set by
/// Geofabrik and planet extracts, say), as ISO 8601 in UTC; none if the header has none.
pub fn data_date(path: &Path) -> Result<Option<String>> {
    let reader = BlobReader::from_path(path).with_context(|| format!("opening {}", path.display()))?;
    for blob in reader {
        if let BlobDecode::OsmHeader(header) = blob?.decode()? {
            return Ok(header.osmosis_replication_timestamp().map(iso_date));
        }
    }
    Ok(None)
}

/// Seconds since 1970 as `YYYY-MM-DDThh:mm:ssZ` (days to a civil date: Howard Hinnant's `civil_from_days`).
pub fn iso_date(seconds: i64) -> String {
    let (days, secs) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

pub fn read(path: &Path) -> Result<Data> {
    // Pass 1: tagged ways and relations.
    let t = Instant::now();
    let pass1 = blobs(path)?
        .map(|block| {
            let mut out = Pass1::default();
            for element in block.elements() {
                match element {
                    Element::Way(way) => {
                        let tags: HashMap<&str, &str> = way.tags().collect();
                        if tags.is_empty() {
                            continue;
                        }
                        let refs: Vec<i64> = way.refs().collect();
                        out.labels.way(&tags, &refs);
                        let closed = refs.len() >= 4 && refs.first() == refs.last();
                        if closed
                            && tags.get("area") != Some(&"no")
                            && let Some(class) = area_class(&tags)
                        {
                            out.ways.push((way.id(), class, true, class.min_zoom(), refs));
                        } else if let Some(class) = line_class(&tags) {
                            let link = tags.get("highway").is_some_and(|h| h.ends_with("_link"));
                            let min_zoom = if link { class.min_zoom().max(11) } else { class.min_zoom() };
                            out.ways.push((way.id(), class, false, min_zoom, refs));
                        }
                    }
                    Element::Relation(rel) => {
                        let tags: HashMap<&str, &str> = rel.tags().collect();
                        match tags.get("type") {
                            Some(&"multipolygon") => {
                                out.labels.multipolygon(&tags, || {
                                    rel.members()
                                        .filter(|m| m.member_type == RelMemberType::Way)
                                        .map(|m| (m.member_id, m.role().unwrap_or("") != "inner"))
                                        .collect()
                                });
                                if let Some(class) = area_class(&tags) {
                                    let members = rel
                                        .members()
                                        .filter(|m| m.member_type == RelMemberType::Way)
                                        .map(|m| (m.member_id, m.role().unwrap_or("") != "inner"))
                                        .collect();
                                    out.multipolygons.push((class, members));
                                }
                            }
                            Some(&"boundary") if tags.get("boundary") == Some(&"administrative") => {
                                let class = match tags.get("admin_level") {
                                    Some(&"2") => Class::BoundaryCountry,
                                    Some(&"4") => Class::BoundaryState,
                                    _ => continue,
                                };
                                for m in rel.members().filter(|m| m.member_type == RelMemberType::Way) {
                                    out.boundaries.push((m.member_id, class));
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            out
        })
        .reduce(Pass1::default, |mut a, mut b| {
            a.ways.append(&mut b.ways);
            a.multipolygons.append(&mut b.multipolygons);
            a.boundaries.append(&mut b.boundaries);
            a.labels.append(&mut b.labels);
            a
        });
    eprintln!(
        "pass 1 (ways, relations): {} ways, {} multipolygons, {} boundary members in {:.1?}",
        pass1.ways.len(),
        pass1.multipolygons.len(),
        pass1.boundaries.len(),
        t.elapsed()
    );
    let (named_lines, named_areas, named_relations, numbered_ways) = pass1.labels.counts();
    eprintln!(
        "  labels: {named_lines} named lines, {named_areas} named areas, {named_relations} named multipolygons, \
         {numbered_ways} ways with house numbers"
    );

    // Pass 2: the member ways of relations (untagged ones as well), and whether boundary ways are maritime.
    let t = Instant::now();
    let mut boundary: HashMap<i64, Class> = HashMap::new();
    for (id, class) in &pass1.boundaries {
        let e = boundary.entry(*id).or_insert(*class);
        *e = (*e).max(*class);
    }
    let wanted: HashSet<i64> = pass1
        .multipolygons
        .iter()
        .flat_map(|(_, m)| m.iter().map(|(id, _)| *id))
        .chain(boundary.keys().copied())
        .chain(pass1.labels.member_ids())
        .collect();
    let members: Vec<(i64, bool, Vec<i64>)> = blobs(path)?
        .map(|block| {
            let mut out = Vec::new();
            for element in block.elements() {
                if let Element::Way(way) = element
                    && wanted.contains(&way.id())
                {
                    let maritime = way.tags().any(|(k, v)| k == "maritime" && v == "yes");
                    out.push((way.id(), maritime, way.refs().collect()));
                }
            }
            out
        })
        .reduce(Vec::new, |mut a, mut b| {
            a.append(&mut b);
            a
        });
    eprintln!("pass 2 (relation members): {} of {} ways in {:.1?}", members.len(), wanted.len(), t.elapsed());

    // Pass 3: nodes.
    let t = Instant::now();
    let mut ids: Vec<i64> = pass1
        .ways
        .iter()
        .flat_map(|(_, _, _, _, refs)| refs.iter().copied())
        .chain(members.iter().flat_map(|(_, _, refs)| refs.iter().copied()))
        .chain(pass1.labels.node_ids())
        .collect();
    ids.par_sort_unstable();
    ids.dedup();
    let (found, places, node_labels) = blobs(path)?
        .map(|block| {
            let mut found: Vec<(usize, P)> = Vec::new();
            let mut places: Vec<PlaceFeature> = Vec::new();
            let mut node_labels = NodeLabels::default();
            let mut visit = |id: i64, lon: f64, lat: f64, tags: &mut dyn Iterator<Item = (&str, &str)>| {
                let point = || {
                    let (x, y) = lon_lat_to_world(lon, lat);
                    [x, y]
                };
                if let Ok(i) = ids.binary_search(&id) {
                    found.push((i, point()));
                }
                let tags: HashMap<&str, &str> = tags.collect();
                if tags.is_empty() {
                    return;
                }
                node_labels.node(&tags, point());
                let name = labels::name(&tags).map(str::to_string);
                let (mut class, mut population) = (None, 0);
                for (k, v) in tags {
                    match k {
                        "place" => class = place_class(v),
                        "population" => population = parse_population(v),
                        _ => {}
                    }
                }
                if let (Some(class), Some(name)) = (class, name) {
                    places.push(PlaceFeature { class, point: point(), population, name });
                }
            };
            for element in block.elements() {
                match element {
                    Element::DenseNode(n) => visit(n.id(), n.lon(), n.lat(), &mut n.tags()),
                    Element::Node(n) => visit(n.id(), n.lon(), n.lat(), &mut n.tags()),
                    _ => {}
                }
            }
            (found, places, node_labels)
        })
        .reduce(
            || (Vec::new(), Vec::new(), NodeLabels::default()),
            |mut a, mut b| {
                a.0.append(&mut b.0);
                a.1.append(&mut b.1);
                a.2.append(&mut b.2);
                a
            },
        );
    let mut coords: Vec<P> = vec![[f64::NAN, f64::NAN]; ids.len()];
    for (i, p) in found {
        coords[i] = p;
    }
    eprintln!("pass 3 (nodes): {} node positions, {} places in {:.1?}", ids.len(), places.len(), t.elapsed());

    // Resolve geometry.
    let t = Instant::now();
    let resolve = |refs: &[i64]| -> Option<Vec<P>> {
        refs.iter().map(|id| ids.binary_search(id).ok().map(|i| coords[i]).filter(|p| !p[0].is_nan())).collect()
    };
    let mut data = Data { places, ..Data::default() };
    let mut lines: Vec<(Class, u8, Vec<i64>)> = Vec::new();
    for (_, class, is_area, min_zoom, refs) in &pass1.ways {
        if *is_area {
            if let Some(points) = resolve(refs) {
                data.areas.push(AreaFeature { class: *class, rings: vec![points] });
            }
        } else {
            lines.push((*class, *min_zoom, refs.clone()));
        }
    }
    let member_refs: HashMap<i64, (bool, &Vec<i64>)> = members.iter().map(|(id, m, r)| (*id, (*m, r))).collect();
    let t_labels = Instant::now();
    let labels =
        labels::resolve(pass1.labels, node_labels, &resolve, &|id| member_refs.get(&id).map(|(_, r)| (*r).clone()));
    eprintln!(
        "labels: {} points, {} house numbers, {} named lines in {:.1?}",
        labels.points.len(),
        labels.numbers.len(),
        labels.lines.len(),
        t_labels.elapsed()
    );
    data.labels = labels;
    for (id, class) in &boundary {
        if let Some((false, refs)) = member_refs.get(id) {
            lines.push((*class, class.min_zoom(), (*refs).clone()));
        }
    }
    // Join lines of the same class and minimum zoom that share an end node: fewer, longer lines simplify better
    // and need fewer vertices (OSM splits roads at every bridge, speed limit or lane change).
    let before = lines.len();
    let mut groups: HashMap<(Class, u8), Vec<Vec<i64>>> = HashMap::new();
    for (class, min_zoom, refs) in lines {
        groups.entry((class, min_zoom)).or_default().push(refs);
    }
    let merged: Vec<LineFeature> = groups
        .into_par_iter()
        .flat_map_iter(|((class, min_zoom), ways)| {
            merge_lines(ways)
                .into_iter()
                .filter_map(|refs| resolve(&refs))
                .map(move |points| LineFeature { class, min_zoom, points })
                .collect::<Vec<_>>()
        })
        .collect();
    eprintln!("merged {before} ways into {} lines", merged.len());
    data.lines = merged;
    let areas: Vec<AreaFeature> = pass1
        .multipolygons
        .par_iter()
        .flat_map_iter(|(class, members)| {
            let ways = |outer: bool| -> Vec<Vec<i64>> {
                members
                    .iter()
                    .filter(|(_, o)| *o == outer)
                    .filter_map(|(id, _)| member_refs.get(id).map(|(_, r)| (*r).clone()))
                    .collect()
            };
            let outers: Vec<Vec<P>> = assemble(ways(true)).iter().filter_map(|r| resolve(r)).collect();
            let inners: Vec<Vec<P>> = assemble(ways(false)).iter().filter_map(|r| resolve(r)).collect();
            let mut polygons: Vec<Vec<Vec<P>>> = outers.into_iter().map(|o| vec![o]).collect();
            // Smallest outers first, so a hole goes to the smallest outer that contains it.
            polygons.sort_by(|a, b| ring_area(&a[0]).abs().total_cmp(&ring_area(&b[0]).abs()));
            for inner in inners {
                if let Some(p) = polygons.iter_mut().find(|p| point_in_ring(inner[0], &p[0])) {
                    p.push(inner);
                }
            }
            polygons.into_iter().map(|rings| AreaFeature { class: *class, rings }).collect::<Vec<_>>()
        })
        .collect();
    data.areas.extend(areas);
    eprintln!(
        "geometry: {} lines, {} areas, {} places in {:.1?}",
        data.lines.len(),
        data.areas.len(),
        data.places.len(),
        t.elapsed()
    );
    Ok(data)
}

/// Joins ways (node id lists) that share an end node into longer lines, greedily.
pub(crate) fn merge_lines(mut ways: Vec<Vec<i64>>) -> Vec<Vec<i64>> {
    ways.retain(|w| w.len() >= 2);
    let mut by_end: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, w) in ways.iter().enumerate() {
        by_end.entry(w[0]).or_default().push(i);
        by_end.entry(*w.last().unwrap()).or_default().push(i);
    }
    let mut used = vec![false; ways.len()];
    let mut out = Vec::new();
    for start in 0..ways.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut line = ways[start].clone();
        // Grow at the end, then turn around and grow at the other end.
        for _ in 0..2 {
            loop {
                let end = *line.last().unwrap();
                let Some(&next) = by_end.get(&end).and_then(|c| c.iter().find(|i| !used[**i])) else { break };
                used[next] = true;
                let w = &ways[next];
                if w[0] == end {
                    line.extend_from_slice(&w[1..]);
                } else {
                    line.extend(w.iter().rev().skip(1));
                }
                if line.first() == line.last() {
                    break;
                }
            }
            line.reverse();
        }
        out.push(line);
    }
    out
}

/// Joins ways (node id lists) into closed rings by their end nodes; open leftovers are dropped.
pub(crate) fn assemble(mut ways: Vec<Vec<i64>>) -> Vec<Vec<i64>> {
    let mut rings = Vec::new();
    ways.retain(|w| w.len() >= 2);
    let mut by_end: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, w) in ways.iter().enumerate() {
        by_end.entry(w[0]).or_default().push(i);
        by_end.entry(*w.last().unwrap()).or_default().push(i);
    }
    let mut used = vec![false; ways.len()];
    for start in 0..ways.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut ring = ways[start].clone();
        while ring.first() != ring.last() {
            let end = *ring.last().unwrap();
            let Some(&next) = by_end.get(&end).and_then(|c| c.iter().find(|i| !used[**i])) else { break };
            used[next] = true;
            let w = &ways[next];
            if w[0] == end {
                ring.extend_from_slice(&w[1..]);
            } else {
                ring.extend(w.iter().rev().skip(1));
            }
        }
        if ring.len() >= 4 && ring.first() == ring.last() {
            rings.push(ring);
        }
    }
    rings
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::iso_date(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::iso_date(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::iso_date(1_796_990_461), "2026-12-11T12:01:01Z");
    }

    use super::*;

    #[test]
    fn assembles_rings_from_pieces() {
        let rings = assemble(vec![vec![1, 2, 3], vec![5, 4, 3], vec![5, 6, 1], vec![7, 8]]);
        assert_eq!(rings, vec![vec![1, 2, 3, 4, 5, 6, 1]]);
    }

    #[test]
    fn merges_lines() {
        let mut lines = merge_lines(vec![vec![2, 3], vec![1, 2], vec![4, 3], vec![8, 9]]);
        lines.sort();
        assert_eq!(lines, vec![vec![1, 2, 3, 4], vec![8, 9]]);
    }

    #[test]
    fn areas_and_paths() {
        let t = |pairs: &[(&'static str, &'static str)]| pairs.iter().copied().collect::<HashMap<&str, &str>>();
        assert_eq!(area_class(&t(&[("leisure", "park")])), Some(Class::Park));
        assert_eq!(area_class(&t(&[("leisure", "park"), ("natural", "water")])), Some(Class::Water));
        assert_eq!(area_class(&t(&[("landuse", "grass"), ("leisure", "pitch")])), Some(Class::Pitch));
        assert_eq!(area_class(&t(&[("highway", "pedestrian"), ("area", "yes")])), Some(Class::Pedestrian));
        assert_eq!(area_class(&t(&[("highway", "pedestrian")])), None);
        assert_eq!(area_class(&t(&[("place", "square")])), Some(Class::Pedestrian));
        assert_eq!(area_class(&t(&[("landuse", "retail")])), Some(Class::Industrial));
        assert_eq!(area_class(&t(&[("landuse", "cemetery")])), Some(Class::Park));
        assert_eq!(area_class(&t(&[("landuse", "farmland")])), None);
        assert_eq!(line_class(&t(&[("highway", "pedestrian")])), Some(Class::Path));
        assert_eq!(line_class(&t(&[("highway", "service")])), Some(Class::Service));
    }

    #[test]
    fn population() {
        assert_eq!(parse_population("3.755.251"), 3_755_251);
        assert_eq!(parse_population("12 000 (2020)"), 12_000);
        assert_eq!(parse_population("ca. 500"), 0);
    }
}
