// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reads what the map needs from an `.osm.pbf` file, in three parallel passes: relations and tagged ways, the ways
//! the relations need, the nodes all of them need (and place nodes for labels).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use birdokulo_map_format::{Class, PIPELINE, POWER_LINE, POWER_MINOR_LINE, line_min_zoom, lon_lat_to_world};
use osmpbf::{BlobDecode, BlobReader, Element, RelMemberType};
use rayon::prelude::*;

use crate::geom::{P, Packed, pack, point_in_ring, ring_area, unpack_all};
use crate::labels::{self, Labels, NodeLabels, WayLabels};

/// A line to draw.
#[derive(Debug)]
pub struct LineFeature {
    /// A line class: `Class::… as u8`, or one of `format::ADDED_LINE_CLASSES`.
    pub class: u8,
    /// The lowest zoom level the line is drawn at (its class's, later for motorway links and the like).
    pub min_zoom: u8,
    /// The highest (context extracts stop early).
    pub max_zoom: u8,
    pub points: Vec<Packed>,
}

/// A polygon to fill: outer ring first, then its holes.
#[derive(Debug)]
pub struct AreaFeature {
    pub class: Class,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub rings: Vec<Vec<Packed>>,
    /// Drawn however small its outer ring is at a zoom level: the sea from water polygons comes in cells of 1°,
    /// which would vanish at low levels one by one.
    pub keep_small: bool,
}

impl AreaFeature {
    pub fn new(class: Class, rings: Vec<Vec<Packed>>) -> AreaFeature {
        AreaFeature { class, min_zoom: class.min_zoom(), max_zoom: class.max_zoom(), rings, keep_small: false }
    }
}

/// A place name.
#[derive(Debug)]
pub struct PlaceFeature {
    pub id: i64,
    pub class: Class,
    pub max_zoom: u8,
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
    /// `natural=coastline` ways (id, positions in the way's direction), for the sea (`sea.rs`).
    pub coast: Vec<(i64, Vec<P>)>,
    /// The ids of what was read, when asked for ([`Options::keep_ids`]).
    pub ids: Option<Ids>,
}

/// OSM ids of what an extract contributed (sorted), so that a context extract leaves them out.
#[derive(Debug, Default)]
pub struct Ids {
    pub ways: Vec<i64>,
    pub relations: Vec<i64>,
    pub nodes: Vec<i64>,
}

impl Ids {
    fn has(list: &[i64], id: i64) -> bool {
        list.binary_search(&id).is_ok()
    }
}

/// What to read.
#[derive(Debug, Default)]
pub struct Options<'a> {
    /// Power lines and pipelines (`--utilities`).
    pub utilities: bool,
    /// Keep the ids of what is read ([`Data::ids`]).
    pub keep_ids: bool,
    /// Read as a context extract: only land and water, major roads, railways, borders and places, up to this zoom
    /// level, leaving out what the main extract has (by OSM id), no labels.
    pub context: Option<(u8, &'a Ids)>,
}

/// Whether a context extract keeps a line or fill class (coarse: what shows at low zoom levels).
fn context_class(class: u8) -> bool {
    [
        Class::Coastline,
        Class::BoundaryCountry,
        Class::BoundaryState,
        Class::Motorway,
        Class::Trunk,
        Class::Primary,
        Class::Rail,
        Class::River,
        Class::Canal,
        Class::Water,
        Class::Forest,
        Class::City,
        Class::Town,
        Class::Village,
    ]
    .iter()
    .any(|c| *c as u8 == class)
}

/// The line class of a way: a [`Class`] number, or with `utilities` also power lines and pipelines.
fn line_class(tags: &HashMap<&str, &str>, utilities: bool) -> Option<u8> {
    if utilities {
        match (tags.get("power"), tags.get("man_made")) {
            (Some(&"line"), _) => return Some(POWER_LINE),
            (Some(&"minor_line"), _) => return Some(POWER_MINOR_LINE),
            (_, Some(&"pipeline")) => return Some(PIPELINE),
            _ => {}
        }
    }
    road_or_water_class(tags).map(|c| c as u8)
}

fn road_or_water_class(tags: &HashMap<&str, &str>) -> Option<Class> {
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

/// Member ways of a multipolygon: id, whether outer.
type Members = Vec<(i64, bool)>;

#[derive(Debug, Default)]
struct Pass1 {
    /// Tagged ways: id, class (a fill class when an area), is area, minimum zoom, node ids (in `way_refs`).
    ways: Vec<(i64, u8, bool, u8, Span)>,
    way_refs: RefArena,
    /// Multipolygon relations: id, class, (way id, is outer).
    multipolygons: Vec<(i64, Class, Members)>,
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

pub fn read(path: &Path, opts: &Options) -> Result<Data> {
    let context = opts.context.map(|(_, ids)| ids);
    let labelled = context.is_none();
    // Pass 1: tagged ways and relations.
    let t = Instant::now();
    let mut pass1 = blobs(path)?
        .map(|block| {
            let mut out = Pass1::default();
            for element in block.elements() {
                match element {
                    Element::Way(way) => {
                        if context.is_some_and(|ids| Ids::has(&ids.ways, way.id())) {
                            continue;
                        }
                        let tags: HashMap<&str, &str> = way.tags().collect();
                        if tags.is_empty() {
                            continue;
                        }
                        let refs: Vec<i64> = way.refs().collect();
                        if labelled {
                            out.labels.way(&tags, &refs);
                        }
                        let closed = refs.len() >= 4 && refs.first() == refs.last();
                        let keep = |class: u8| context.is_none() || context_class(class);
                        if closed
                            && tags.get("area") != Some(&"no")
                            && let Some(class) = area_class(&tags)
                        {
                            if keep(class as u8) {
                                out.ways.push((
                                    way.id(),
                                    class as u8,
                                    true,
                                    class.min_zoom(),
                                    out.way_refs.push(&refs),
                                ));
                            }
                        } else if let Some(class) = line_class(&tags, opts.utilities)
                            && keep(class)
                        {
                            let link = tags.get("highway").is_some_and(|h| h.ends_with("_link"));
                            let zoom = line_min_zoom(class).unwrap_or(14);
                            let min_zoom = if link { zoom.max(11) } else { zoom };
                            out.ways.push((way.id(), class, false, min_zoom, out.way_refs.push(&refs)));
                        }
                    }
                    Element::Relation(rel) => {
                        if context.is_some_and(|ids| Ids::has(&ids.relations, rel.id())) {
                            continue;
                        }
                        let tags: HashMap<&str, &str> = rel.tags().collect();
                        match tags.get("type") {
                            Some(&"multipolygon") => {
                                if labelled {
                                    out.labels.multipolygon(&tags, || {
                                        rel.members()
                                            .filter(|m| m.member_type == RelMemberType::Way)
                                            .map(|m| (m.member_id, m.role().unwrap_or("") != "inner"))
                                            .collect()
                                    });
                                }
                                if let Some(class) = area_class(&tags)
                                    && (context.is_none() || context_class(class as u8))
                                {
                                    let members = rel
                                        .members()
                                        .filter(|m| m.member_type == RelMemberType::Way)
                                        .map(|m| (m.member_id, m.role().unwrap_or("") != "inner"))
                                        .collect();
                                    out.multipolygons.push((rel.id(), class, members));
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
            let offset = a.way_refs.append(&mut b.way_refs);
            a.ways.extend(
                b.ways.drain(..).map(|(id, c, area, z, s)| (id, c, area, z, Span { start: s.start + offset, ..s })),
            );
            a.multipolygons.append(&mut b.multipolygons);
            a.boundaries.append(&mut b.boundaries);
            a.labels.append(&mut b.labels);
            a
        });
    // Appending block after block leaves the lists up to twice their size: given back before the next passes.
    pass1.ways.shrink_to_fit();
    pass1.way_refs.0.shrink_to_fit();
    pass1.labels.shrink_to_fit();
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
        .flat_map(|(_, _, m)| m.iter().map(|(id, _)| *id))
        .chain(boundary.keys().copied())
        .chain(pass1.labels.member_ids())
        .collect();
    let mut members: Vec<(i64, bool, Vec<i64>)> = blobs(path)?
        .map(|block| {
            let mut out = Vec::new();
            for element in block.elements() {
                if let Element::Way(way) = element
                    && wanted.contains(&way.id())
                    && !context.is_some_and(|ids| Ids::has(&ids.ways, way.id()))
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
    // The ids, sorted and distinct, are collected range by range of ids (`NodeIds::collect`): all of them with their
    // duplicates – hundreds of millions for Germany, 8 bytes each – were the largest list of the reading.
    let all_ids = || {
        pass1
            .ways
            .iter()
            .flat_map(|(_, _, _, _, span)| pass1.way_refs.iter(*span))
            .chain(members.iter().flat_map(|(_, _, refs)| refs.iter().copied()))
            .chain(pass1.labels.node_ids())
    };
    let ids = NodeIds::collect(all_ids);
    // Positions as fixed-point world coordinates (2³² across the world, about 1 cm), written in place from the
    // parallel blocks: no list of (index, position) pairs in between, half the memory of f64 pairs.
    let coords: Vec<AtomicU64> = (0..ids.len()).map(|_| AtomicU64::new(MISSING)).collect();
    let context_zoom = opts.context.map(|(z, _)| z);
    let (places, node_labels) = blobs(path)?
        .map(|block| {
            let mut places: Vec<PlaceFeature> = Vec::new();
            let mut node_labels = NodeLabels::default();
            let mut visit = |id: i64, lon: f64, lat: f64, tags: &mut dyn Iterator<Item = (&str, &str)>| {
                let point = || {
                    let (x, y) = lon_lat_to_world(lon, lat);
                    [x, y]
                };
                if let Some(i) = ids.find(id) {
                    coords[i].store(pack(point()), Ordering::Relaxed);
                }
                if context.is_some_and(|ids| Ids::has(&ids.nodes, id)) {
                    return;
                }
                let tags: HashMap<&str, &str> = tags.collect();
                if tags.is_empty() {
                    return;
                }
                if labelled {
                    node_labels.node(&tags, point());
                }
                let name = labels::name(&tags).map(str::to_string);
                let (mut class, mut population) = (None, 0);
                for (k, v) in tags {
                    match k {
                        "place" => class = place_class(v),
                        "population" => population = parse_population(v),
                        _ => {}
                    }
                }
                if let (Some(class), Some(name)) = (class, name)
                    && (context.is_none() || context_class(class as u8))
                {
                    let max_zoom = context_zoom.map_or(class.max_zoom(), |z| z.min(class.max_zoom()));
                    places.push(PlaceFeature { class, max_zoom, point: point(), population, name, id });
                }
            };
            for element in block.elements() {
                match element {
                    Element::DenseNode(n) => visit(n.id(), n.lon(), n.lat(), &mut n.tags()),
                    Element::Node(n) => visit(n.id(), n.lon(), n.lat(), &mut n.tags()),
                    _ => {}
                }
            }
            (places, node_labels)
        })
        .reduce(
            || (Vec::new(), NodeLabels::default()),
            |mut a, mut b| {
                a.0.append(&mut b.0);
                a.1.append(&mut b.1);
                a
            },
        );
    let coords: Vec<u64> = coords.into_iter().map(AtomicU64::into_inner).collect();
    eprintln!("pass 3 (nodes): {} node positions, {} places in {:.1?}", ids.len(), places.len(), t.elapsed());

    // Every node list now names its nodes by their place in the table of positions instead of their OSM id, and the
    // list of ids is given back (4 bytes a node): equal nodes keep equal numbers, so lines and rings still join by
    // their ends. Every id there is in the list – it was built from these lists.
    let t_index = Instant::now();
    let index = |id: i64| ids.find(id).expect("a node of the lists") as i64;
    remap_ways(&mut pass1.ways, &mut pass1.way_refs, &index);
    members.par_iter_mut().for_each(|(_, _, refs)| refs.iter_mut().for_each(|id| *id = index(*id)));
    pass1.labels.map_nodes(&index);
    let node_count = ids.len();
    drop(ids);
    eprintln!("node lists by position: {node_count} nodes in {:.1?}", t_index.elapsed());

    // Resolve geometry. The order keeps the peak low: what is resolved first is what frees the most input – the
    // labels (house numbers on ways, named lines), then the multipolygons (their member ways), then the tagged ways
    // – and each input is dropped as soon as it is used up.
    let t = Instant::now();
    let mut data_ids = None;
    let resolve_packed = |refs: &[i64]| -> Option<Vec<Packed>> {
        // Allocated at its final size: collected from an iterator of options, the list would grow by doubling and
        // keep up to twice the room it needs (hundreds of millions of points for Germany).
        let mut points = Vec::with_capacity(refs.len());
        for i in refs {
            points.push(Some(coords[*i as usize]).filter(|c| *c != MISSING)?);
        }
        Some(points)
    };
    let resolve = |refs: &[i64]| -> Option<Vec<P>> { resolve_packed(refs).map(|p| unpack_all(&p)) };
    let max_zoom = |class_max: u8| context_zoom.map_or(class_max, |z| z.min(class_max));
    if opts.keep_ids {
        let mut kept = Ids {
            ways: pass1.ways.iter().map(|w| w.0).chain(members.iter().map(|m| m.0)).collect(),
            relations: pass1.multipolygons.iter().map(|m| m.0).collect(),
            nodes: places.iter().map(|p| p.id).collect(),
        };
        for list in [&mut kept.ways, &mut kept.relations, &mut kept.nodes] {
            list.par_sort_unstable();
            list.dedup();
        }
        data_ids = Some(kept);
    }
    let mut data = Data { places, ids: data_ids, ..Data::default() };
    let member_refs: HashMap<i64, (bool, &Vec<i64>)> = members.iter().map(|(id, m, r)| (*id, (*m, r))).collect();

    // Labels.
    let t_labels = Instant::now();
    let labels = labels::resolve(std::mem::take(&mut pass1.labels), node_labels, &resolve, &|id| {
        member_refs.get(&id).map(|(_, r)| (*r).clone())
    });
    eprintln!(
        "labels: {} points, {} house numbers, {} named lines in {:.1?}",
        labels.points.len(),
        labels.numbers.len(),
        labels.lines.len(),
        t_labels.elapsed()
    );
    data.labels = labels;

    // Boundaries join the lines (their node lists into the ways' buffer), then the multipolygons: after these the
    // member ways are no longer needed.
    let mut way_refs = std::mem::take(&mut pass1.way_refs);
    let mut boundary_lines: Vec<(u8, u8, Span)> = Vec::new();
    for (id, class) in &boundary {
        if let Some((false, refs)) = member_refs.get(id)
            && (context.is_none() || context_class(*class as u8))
        {
            boundary_lines.push((*class as u8, class.min_zoom(), way_refs.push(refs)));
        }
    }
    let multipolygon_areas: Vec<AreaFeature> = std::mem::take(&mut pass1.multipolygons)
        .par_iter()
        .flat_map_iter(|(_, class, members)| {
            let ways = |outer: bool| -> Vec<Vec<i64>> {
                members
                    .iter()
                    .filter(|(_, o)| *o == outer)
                    .filter_map(|(id, _)| member_refs.get(id).map(|(_, r)| (*r).clone()))
                    .collect()
            };
            let outers: Vec<Vec<P>> = assemble(ways(true)).iter().filter_map(|r| resolve(r)).collect();
            let inners: Vec<Vec<P>> = assemble(ways(false)).iter().filter_map(|r| resolve(r)).collect();
            let pack_ring = |r: Vec<P>| -> Vec<Packed> { r.iter().map(|p| pack(*p)).collect() };
            let mut polygons: Vec<Vec<Vec<P>>> = outers.into_iter().map(|o| vec![o]).collect();
            // Smallest outers first, so a hole goes to the smallest outer that contains it.
            polygons.sort_by(|a, b| ring_area(&a[0]).abs().total_cmp(&ring_area(&b[0]).abs()));
            for inner in inners {
                if let Some(p) = polygons.iter_mut().find(|p| point_in_ring(inner[0], &p[0])) {
                    p.push(inner);
                }
            }
            polygons
                .into_iter()
                .map(|rings: Vec<Vec<P>>| {
                    let mut area = AreaFeature::new(*class, rings.into_iter().map(pack_ring).collect());
                    area.max_zoom = max_zoom(area.max_zoom);
                    area
                })
                .collect::<Vec<_>>()
        })
        .collect();
    drop(member_refs);
    drop(members);

    // The tagged ways: areas (allocated once at their number, with room for the multipolygons) and lines.
    let ways = std::mem::take(&mut pass1.ways);
    let area_ways = ways.iter().filter(|w| w.2).count();
    data.areas.reserve_exact(area_ways + multipolygon_areas.len());
    let mut lines: Vec<(u8, u8, Span)> = Vec::with_capacity(ways.len() - area_ways + boundary_lines.len());
    // Taken, not cloned: the node lists of all ways are one of the largest blocks.
    for (id, class, is_area, min_zoom, refs) in ways {
        if is_area {
            let class = Class::from_u8(class).expect("a fill class");
            if let Some(points) = resolve_packed(&way_refs.to_vec(refs)) {
                let mut area = AreaFeature::new(class, vec![points]);
                area.max_zoom = max_zoom(area.max_zoom);
                data.areas.push(area);
            }
        } else {
            if class == Class::Coastline as u8
                && let Some(points) = resolve(&way_refs.to_vec(refs))
            {
                data.coast.push((id, points));
            }
            lines.push((class, min_zoom, refs));
        }
    }
    lines.append(&mut boundary_lines);
    // Join lines of the same class and minimum zoom that share an end node: fewer, longer lines simplify better
    // and need fewer vertices (OSM splits roads at every bridge, speed limit or lane change).
    let before = lines.len();
    let mut groups: HashMap<(u8, u8), Vec<Span>> = HashMap::new();
    for (class, min_zoom, span) in lines {
        groups.entry((class, min_zoom)).or_default().push(span);
    }
    // One list per group, then one list of exactly their size (collected through rayon's own lists, the lines would
    // be held twice for a moment).
    let per_group: Vec<Vec<LineFeature>> = groups
        .into_par_iter()
        .map(|((class, min_zoom), ways)| {
            let mut out = Vec::new();
            merge_lines_by(
                &ways,
                |span| way_refs.to_vec(*span),
                |refs| {
                    if let Some(points) = resolve_packed(&refs) {
                        out.push(LineFeature { class, min_zoom, max_zoom: max_zoom(u8::MAX), points });
                    }
                },
            );
            out.shrink_to_fit();
            out
        })
        .collect();
    drop(way_refs);
    let mut merged: Vec<LineFeature> = Vec::with_capacity(per_group.iter().map(Vec::len).sum());
    for group in per_group {
        merged.extend(group);
    }
    eprintln!("merged {before} ways into {} lines", merged.len());
    data.lines = merged;
    data.areas.extend(multipolygon_areas);
    eprintln!(
        "geometry: {} lines, {} areas, {} places in {:.1?}",
        data.lines.len(),
        data.areas.len(),
        data.places.len(),
        t.elapsed()
    );
    Ok(data)
}

/// Applies `map` to every node of the ways' node lists, in place: `map` gives each node its rank among the sorted
/// node ids, and ranks lie no further apart than the ids themselves, so each list's zig-zag varints only get shorter
/// (the bytes they leave free stay unused). In parallel, by chunks of ways, whose node lists lie one after the other
/// in the buffer in the order of the ways (pass 1 appends both alike).
fn remap_ways(ways: &mut [(i64, u8, bool, u8, Span)], arena: &mut RefArena, map: &(dyn Fn(i64) -> i64 + Sync)) {
    let mut jobs = Vec::new();
    let (mut rest, mut base) = (arena.0.as_mut_slice(), 0u64);
    for chunk in ways.chunks_mut(1 << 16) {
        let start = chunk[0].4.start;
        let end = chunk.iter().map(|w| w.4.start + w.4.len as u64).max().unwrap_or(start);
        assert!(start >= base, "the ways' node lists are in the order of the ways");
        let (_, after) = std::mem::take(&mut rest).split_at_mut((start - base) as usize);
        let (mine, after) = after.split_at_mut((end - start) as usize);
        (rest, base) = (after, end);
        jobs.push((chunk, mine, start));
    }
    jobs.into_par_iter().for_each(|(chunk, bytes, offset)| {
        let (mut ids, mut out) = (Vec::new(), Vec::new());
        for way in chunk {
            let at = (way.4.start - offset) as usize;
            let len = way.4.len as usize;
            ids.clear();
            ids.extend(decode_refs(&bytes[at..at + len]).map(map));
            out.clear();
            encode_refs(&ids, &mut out);
            assert!(out.len() <= len, "a node list grew when its ids became ranks");
            bytes[at..at + out.len()].copy_from_slice(&out);
            way.4.len = out.len() as u32;
        }
    });
}

/// Node ids of a way, compact: zig-zag varints of the differences between neighbours (consecutive nodes of a way
/// mostly have close ids: about 3 bytes each instead of 8).
#[derive(Debug, Default)]
pub struct Refs(Box<[u8]>);

/// Appends node ids to `out` as zig-zag varints of their differences.
fn encode_refs(ids: &[i64], out: &mut Vec<u8>) {
    let mut last = 0i64;
    for id in ids {
        let d = id.wrapping_sub(last);
        let mut z = ((d << 1) ^ (d >> 63)) as u64;
        while z >= 0x80 {
            out.push((z as u8) | 0x80);
            z >>= 7;
        }
        out.push(z as u8);
        last = *id;
    }
}

/// The node ids of bytes written by [`encode_refs`].
fn decode_refs(bytes: &[u8]) -> impl Iterator<Item = i64> + '_ {
    let mut at = 0;
    let mut last = 0i64;
    std::iter::from_fn(move || {
        if at >= bytes.len() {
            return None;
        }
        let (mut z, mut shift) = (0u64, 0);
        while at < bytes.len() {
            let b = bytes[at];
            at += 1;
            z |= ((b & 0x7f) as u64) << shift;
            shift += 7;
            if b < 0x80 || shift >= 64 {
                break;
            }
        }
        last = last.wrapping_add(((z >> 1) as i64) ^ -((z & 1) as i64));
        Some(last)
    })
}

fn decode_refs_vec(bytes: &[u8]) -> Vec<i64> {
    // At least one byte an id: room enough without growing.
    let mut ids = Vec::with_capacity(bytes.len());
    ids.extend(decode_refs(bytes));
    ids
}

impl Refs {
    /// The same list with `map` applied to every node.
    pub fn map(&self, map: &(dyn Fn(i64) -> i64 + Sync)) -> Refs {
        let ids: Vec<i64> = self.iter().map(map).collect();
        Refs::new(&ids)
    }

    pub fn new(ids: &[i64]) -> Refs {
        let mut out = Vec::with_capacity(ids.len() * 3);
        encode_refs(ids, &mut out);
        Refs(out.into_boxed_slice())
    }

    pub fn iter(&self) -> impl Iterator<Item = i64> + '_ {
        decode_refs(&self.0)
    }

    pub fn to_vec(&self) -> Vec<i64> {
        decode_refs_vec(&self.0)
    }
}

/// The node lists of many ways in one buffer (compact as [`Refs`]): no allocation of its own per way, and given
/// back to the system in one piece – millions of small blocks, once freed, stay with the allocator.
#[derive(Debug, Default)]
pub struct RefArena(Vec<u8>);

/// Where a way's node list lies in a [`RefArena`].
#[derive(Clone, Copy, Debug)]
pub struct Span {
    start: u64,
    len: u32,
}

impl RefArena {
    fn push(&mut self, ids: &[i64]) -> Span {
        let start = self.0.len();
        encode_refs(ids, &mut self.0);
        Span { start: start as u64, len: (self.0.len() - start) as u32 }
    }

    fn bytes(&self, span: Span) -> &[u8] {
        &self.0[span.start as usize..span.start as usize + span.len as usize]
    }

    fn iter(&self, span: Span) -> impl Iterator<Item = i64> + '_ {
        decode_refs(self.bytes(span))
    }

    fn to_vec(&self, span: Span) -> Vec<i64> {
        decode_refs_vec(self.bytes(span))
    }

    /// Appends another arena; its spans move by the returned offset.
    fn append(&mut self, other: &mut RefArena) -> u64 {
        let offset = self.0.len() as u64;
        self.0.append(&mut other.0);
        offset
    }
}

/// Sorted, distinct node ids in half the memory: the low 32 bits of each, and where each value of the high bits
/// starts (OSM node ids are below 2³⁶ today – a handful of runs).
pub struct NodeIds {
    /// (high bits, index of the first id with them), ascending.
    runs: Vec<(i64, usize)>,
    low: Vec<u32>,
}

impl NodeIds {
    /// From sorted, distinct ids.
    #[cfg(test)]
    pub fn new(ids: Vec<i64>) -> NodeIds {
        let mut runs: Vec<(i64, usize)> = Vec::new();
        let mut low = Vec::with_capacity(ids.len());
        for (i, id) in ids.into_iter().enumerate() {
            let high = id >> 32;
            if runs.last().is_none_or(|r| r.0 != high) {
                runs.push((high, i));
            }
            low.push(id as u32);
        }
        NodeIds { runs, low }
    }

    /// From ids in any order, with duplicates, as `all` yields them (each call anew): counted by ranges of ids
    /// first, then collected, sorted and made distinct a batch of ranges at a time – at most [`BATCH`] ids are held
    /// besides the result, for a few more passes over the ids.
    pub fn collect<I: Iterator<Item = i64>>(all: impl Fn() -> I) -> NodeIds {
        NodeIds::collect_in_batches(all, BATCH)
    }

    fn collect_in_batches<I: Iterator<Item = i64>>(all: impl Fn() -> I, max: usize) -> NodeIds {
        const RANGE_BITS: u32 = 24;
        let mut counts: HashMap<i64, usize> = HashMap::new();
        let mut run: Option<(i64, usize)> = None;
        for id in all() {
            let range = id >> RANGE_BITS;
            match &mut run {
                Some((r, n)) if *r == range => *n += 1,
                _ => {
                    if let Some((r, n)) = run.replace((range, 1)) {
                        *counts.entry(r).or_default() += n;
                    }
                }
            }
        }
        if let Some((r, n)) = run {
            *counts.entry(r).or_default() += n;
        }
        let mut ranges: Vec<(i64, usize)> = counts.into_iter().collect();
        ranges.sort_unstable();
        let mut out = NodeIds { runs: Vec::new(), low: Vec::new() };
        let mut ranges = ranges.as_slice();
        while let Some(first) = ranges.first() {
            // A batch: ranges until BATCH ids (at least one range).
            let (mut n, mut k) = (0, 0);
            while k < ranges.len() && (k == 0 || n + ranges[k].1 <= max) {
                n += ranges[k].1;
                k += 1;
            }
            let (from, to) = (first.0, ranges[k - 1].0);
            let mut batch: Vec<i64> = Vec::with_capacity(n);
            batch.extend(all().filter(|id| (from..=to).contains(&(id >> RANGE_BITS))));
            batch.par_sort_unstable();
            batch.dedup();
            for id in batch {
                let high = id >> 32;
                if out.runs.last().is_none_or(|r| r.0 != high) {
                    out.runs.push((high, out.low.len()));
                }
                out.low.push(id as u32);
            }
            ranges = &ranges[k..];
        }
        out.low.shrink_to_fit();
        out
    }

    pub fn len(&self) -> usize {
        self.low.len()
    }

    /// The index of `id`.
    pub fn find(&self, id: i64) -> Option<usize> {
        let high = id >> 32;
        let r = self.runs.binary_search_by_key(&high, |r| r.0).ok()?;
        let end = self.runs.get(r + 1).map_or(self.low.len(), |n| n.1);
        let start = self.runs[r].1;
        self.low[start..end].binary_search(&(id as u32)).ok().map(|i| start + i)
    }
}

/// How many ids (duplicates included) [`NodeIds::collect`] holds at a time: 512 MB.
const BATCH: usize = 64 << 20;

/// A node position not (yet) found.
const MISSING: u64 = u64::MAX;

/// Joins ways (node id lists) that share an end node into longer lines, greedily.
#[cfg(test)]
pub(crate) fn merge_lines(ways: Vec<Vec<i64>>) -> Vec<Vec<i64>> {
    let mut out = Vec::new();
    merge_lines_by(&ways, |w| w.clone(), |line| out.push(line));
    out
}

/// [`merge_lines`] over ways in any form (`nodes` gives a way's node ids), handing each joined line to `emit` as
/// soon as it is complete – no list of all joined lines in between.
pub(crate) fn merge_lines_by<W>(ways: &[W], nodes: impl Fn(&W) -> Vec<i64>, mut emit: impl FnMut(Vec<i64>)) {
    let mut used = vec![false; ways.len()];
    // End nodes with their way, sorted by node: 12 bytes an end (a map of lists took about 60 – for Germany's
    // roads, all classes joined at once, that was gigabytes).
    let mut ends: Vec<(i64, u32)> = Vec::with_capacity(ways.len() * 2);
    for (i, w) in ways.iter().enumerate() {
        let n = nodes(w);
        if n.len() < 2 {
            used[i] = true;
            continue;
        }
        ends.push((n[0], i as u32));
        ends.push((*n.last().unwrap(), i as u32));
    }
    ends.sort_unstable();
    let unused_at = |node: i64, used: &[bool]| -> Option<usize> {
        let from = ends.partition_point(|e| e.0 < node);
        ends[from..].iter().take_while(|e| e.0 == node).map(|e| e.1 as usize).find(|i| !used[*i])
    };
    for start in 0..ways.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut line = nodes(&ways[start]);
        // Grow at the end, then turn around and grow at the other end.
        for _ in 0..2 {
            loop {
                let end = *line.last().unwrap();
                let Some(next) = unused_at(end, &used) else { break };
                used[next] = true;
                let w = nodes(&ways[next]);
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
        emit(line);
    }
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
    fn node_ids_by_batches() {
        // Ids in many ranges of 2²⁴ and beyond 2³², with duplicates, out of order.
        let all: Vec<i64> = (0..50_000i64).map(|i| (i * 7_919 % 50_000) * 400_009 + (i % 3) * (1 << 32)).collect();
        let mut sorted = all.clone();
        sorted.sort_unstable();
        sorted.dedup();
        for max in [1, 1_000, 1 << 30] {
            let ids = NodeIds::collect_in_batches(|| all.iter().copied().chain(all.iter().rev().copied()), max);
            assert_eq!(ids.len(), sorted.len());
            for (i, id) in sorted.iter().enumerate() {
                assert_eq!(ids.find(*id), Some(i));
            }
            assert_eq!(ids.find(1), None);
        }
    }

    #[test]
    fn node_lists_by_rank_in_place() {
        // Far-apart ids (and one beyond 2³²), ways sharing nodes, an empty way, more ways than one chunk.
        let ids: Vec<i64> = (0..200_000i64).map(|i| 7 + i * 1_000 + if i > 150_000 { 1 << 33 } else { 0 }).collect();
        let lists: Vec<Vec<i64>> =
            (0..70_000usize)
                .map(|w| {
                    if w == 5 {
                        Vec::new()
                    } else {
                        (0..w % 7 + 2).map(|k| ids[(w * 3 + k * 11) % ids.len()]).collect()
                    }
                })
                .collect();
        let mut arena = RefArena::default();
        let mut ways: Vec<(i64, u8, bool, u8, Span)> =
            lists.iter().enumerate().map(|(i, l)| (i as i64, 0, false, 0, arena.push(l))).collect();
        let before = arena.0.len();
        let table = NodeIds::new(ids.clone());
        remap_ways(&mut ways, &mut arena, &|id| table.find(id).unwrap() as i64);
        assert_eq!(arena.0.len(), before);
        for (way, list) in ways.iter().zip(&lists) {
            let ranks: Vec<i64> = list.iter().map(|id| ids.binary_search(id).unwrap() as i64).collect();
            assert_eq!(arena.to_vec(way.4), ranks);
        }
    }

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
        assert_eq!(line_class(&t(&[("highway", "pedestrian")]), false), Some(Class::Path as u8));
        assert_eq!(line_class(&t(&[("highway", "service")]), false), Some(Class::Service as u8));
        assert_eq!(line_class(&t(&[("power", "line")]), false), None);
        assert_eq!(line_class(&t(&[("power", "line")]), true), Some(POWER_LINE));
        assert_eq!(line_class(&t(&[("power", "minor_line")]), true), Some(POWER_MINOR_LINE));
        assert_eq!(line_class(&t(&[("man_made", "pipeline")]), true), Some(PIPELINE));
        assert!(context_class(Class::Motorway as u8) && !context_class(Class::Minor as u8));
    }

    #[test]
    fn compact_node_ids() {
        let list = vec![-5, 1, 2, 1 << 32, (1 << 32) + 7, 3 << 33, i64::MAX];
        let ids = NodeIds::new(list.clone());
        assert_eq!(ids.len(), list.len());
        for (i, id) in list.iter().enumerate() {
            assert_eq!(ids.find(*id), Some(i));
        }
        for id in [0, 3, (1 << 32) + 1, 5 << 32, i64::MIN] {
            assert_eq!(ids.find(id), None);
        }
    }

    #[test]
    fn compact_refs() {
        let ids = vec![1, 2, 3, 1_000_000_000_000, 5, -7, i64::MAX, i64::MIN, 0];
        assert_eq!(Refs::new(&ids).to_vec(), ids);
        assert!(Refs::new(&[]).to_vec().is_empty());
        assert_eq!(Refs::new(&[100, 101, 102, 99]).0.len(), 2 + 3);
    }

    #[test]
    fn fixed_point_positions() {
        let (x, y) = lon_lat_to_world(13.4, 52.52);
        let p = crate::geom::unpack(pack([x, y]));
        assert!((p[0] - x).abs() < 1e-9 && (p[1] - y).abs() < 1e-9);
        assert_ne!(pack([1.0, 1.0]), MISSING);
    }

    #[test]
    fn population() {
        assert_eq!(parse_population("3.755.251"), 3_755_251);
        assert_eq!(parse_population("12 000 (2020)"), 12_000);
        assert_eq!(parse_population("ca. 500"), 0);
    }
}
