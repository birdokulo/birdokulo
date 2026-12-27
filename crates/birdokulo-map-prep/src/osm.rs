// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reads what the map needs from an `.osm.pbf` file, in three parallel passes: relations and tagged ways, the ways
//! the relations need, the nodes all of them need (and place nodes for labels).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use birdokulo_map_format::{Class, PIPELINE, POWER_LINE, POWER_MINOR_LINE, line_min_zoom, lon_lat_to_world};
use kernoid_runtime::error::{Context, Result};
use osmpbf::{BlobDecode, BlobReader, Element, RelMemberType};
use rayon::prelude::*;

use crate::geom::{P, Packed, PointStore, Points, pack, point_in_ring, ring_area, unpack_all};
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
    pub points: Points,
}

/// A polygon to fill: outer ring first, then its holes.
#[derive(Debug)]
pub struct AreaFeature {
    pub class: Class,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub rings: Vec<Points>,
    /// Drawn however small its outer ring is at a zoom level: the sea from water polygons comes in cells of 1°,
    /// which would vanish at low levels one by one.
    pub keep_small: bool,
}

impl AreaFeature {
    pub fn new(class: Class, rings: Vec<Points>) -> AreaFeature {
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

/// A tagged way: id, class (a fill class when an area), is area, minimum zoom, node ids (in a [`RefArena`]).
type Way = (i64, u8, bool, u8, Span);

#[derive(Debug, Default)]
struct Pass1 {
    /// Tagged ways (after the lines are joined: the areas, their node lists in their own buffer).
    ways: Vec<Way>,
    way_refs: RefArena,
    /// Multipolygon relations: id, class, (way id, is outer).
    multipolygons: Vec<(i64, Class, Members)>,
    /// Administrative boundaries: way id, class.
    boundaries: Vec<(i64, Class)>,
    labels: WayLabels,
}

/// Blocks read at a time by [`each_block`].
const CHUNK: usize = 256;

/// Hands what `f` makes of each data block of an `.osm.pbf` file to `sink`, in the order of the file: the blocks are
/// read a chunk at a time and decoded in parallel. In order, the passes give the same lists whichever thread read
/// which block (the line joining depended on it before 0.2.6); and a chunk's results are given back before the next
/// chunk is read, so that the allocator uses their memory again (collected whole, the results of all blocks were
/// gigabytes of memory that the system kept counting as resident once freed).
pub(crate) fn each_block<T: Send>(
    path: &Path,
    f: impl Fn(osmpbf::PrimitiveBlock) -> T + Sync + Send,
    mut sink: impl FnMut(T),
) -> Result<()> {
    let mut reader = BlobReader::from_path(path).with_context(|| format!("opening {}", path.display()))?;
    loop {
        let chunk: Vec<osmpbf::Blob> = reader.by_ref().take(CHUNK).filter_map(|blob| blob.ok()).collect();
        if chunk.is_empty() {
            return Ok(());
        }
        let parts: Vec<Option<T>> = chunk
            .into_par_iter()
            .map(|blob| match blob.decode().ok()? {
                BlobDecode::OsmData(block) => Some(f(block)),
                _ => None,
            })
            .collect();
        parts.into_iter().flatten().for_each(&mut sink);
    }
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

/// Reads an extract; the points of its lines, areas and named lines go to `store`.
pub fn read(path: &Path, opts: &Options, store: &PointStore) -> Result<Data> {
    let context = opts.context.map(|(_, ids)| ids);
    let labelled = context.is_none();
    // Pass 1: tagged ways and relations.
    let t = Instant::now();
    let mut pass1 = Pass1::default();
    each_block(
        path,
        |block| {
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
        },
        |mut part| {
            let offset = pass1.way_refs.append(&mut part.way_refs);
            pass1.ways.extend(part.ways.into_iter().map(|(id, c, area, z, s)| (id, c, area, z, s.moved(offset))));
            pass1.multipolygons.append(&mut part.multipolygons);
            pass1.boundaries.append(&mut part.boundaries);
            pass1.labels.append(&mut part.labels);
        },
    )?;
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
    // The member ways: id, whether maritime, node list (in `member_refs`, compact like the tagged ways').
    let mut members: Vec<(i64, bool, Span)> = Vec::new();
    let mut member_refs = RefArena::default();
    each_block(
        path,
        |block| {
            let (mut out, mut refs) = (Vec::new(), RefArena::default());
            let mut ids = Vec::new();
            for element in block.elements() {
                if let Element::Way(way) = element
                    && wanted.contains(&way.id())
                    && !context.is_some_and(|ids| Ids::has(&ids.ways, way.id()))
                {
                    let maritime = way.tags().any(|(k, v)| k == "maritime" && v == "yes");
                    ids.clear();
                    ids.extend(way.refs());
                    out.push((way.id(), maritime, refs.push(&ids)));
                }
            }
            (out, refs)
        },
        |(part, mut refs)| {
            let offset = member_refs.append(&mut refs);
            members.extend(part.into_iter().map(|(id, maritime, span)| (id, maritime, span.moved(offset))));
        },
    )?;
    members.shrink_to_fit();
    member_refs.0.shrink_to_fit();
    eprintln!("pass 2 (relation members): {} of {} ways in {:.1?}", members.len(), wanted.len(), t.elapsed());
    drop(wanted);
    let mut member_index: HashMap<i64, usize> = members.iter().enumerate().map(|(i, m)| (m.0, i)).collect();

    // What the main extract contributed, for the context extracts read after it.
    let mut data_ids = opts.keep_ids.then(|| {
        let mut kept = Ids {
            ways: pass1.ways.iter().map(|w| w.0).chain(members.iter().map(|m| m.0)).collect(),
            relations: pass1.multipolygons.iter().map(|m| m.0).collect(),
            nodes: Vec::new(),
        };
        for list in [&mut kept.ways, &mut kept.relations] {
            list.par_sort_unstable();
            list.dedup();
        }
        kept
    });

    // Lines of the same class and minimum zoom that share an end node are joined now, on their node ids, before the
    // node pass: fewer, longer lines simplify better and need fewer vertices (OSM splits roads at every bridge, speed
    // limit or lane change), and the joining's own lists are not in memory beside the node positions. The node lists
    // of lines and areas go into buffers of their own; the ways' buffer is given back.
    let t_merge = Instant::now();
    let max_zoom = |class_max: u8| context_zoom(opts).map_or(class_max, |z| z.min(class_max));
    let mut boundary_ids: Vec<(i64, Class)> = boundary.iter().map(|(id, c)| (*id, *c)).collect();
    boundary_ids.sort_unstable_by_key(|b| b.0);
    // The lines to join, their node lists in the ways' buffer (false) or the member ways' (true).
    let mut groups: std::collections::BTreeMap<(u8, u8), Vec<(bool, Span)>> = std::collections::BTreeMap::new();
    let mut coast: Vec<(i64, Span)> = Vec::new();
    let mut coast_refs = RefArena::default();
    let ways = std::mem::take(&mut pass1.ways);
    let areas = ways.iter().filter(|w| w.2);
    let mut area_refs = RefArena(Vec::with_capacity(areas.clone().map(|w| w.4.len as usize).sum()));
    pass1.ways = Vec::with_capacity(areas.count());
    // Each group's list at its final size (grown by doubling, the lists of all groups were held about twice).
    let mut counts: std::collections::BTreeMap<(u8, u8), usize> = std::collections::BTreeMap::new();
    for &(_, class, is_area, min_zoom, _) in &ways {
        if !is_area {
            *counts.entry((class, min_zoom)).or_default() += 1;
        }
    }
    let boundary_ways: Vec<(Class, Span)> = boundary_ids
        .iter()
        .filter_map(|(id, class)| {
            let i = *member_index.get(id)?;
            (!members[i].1 && (context.is_none() || context_class(*class as u8))).then_some((*class, members[i].2))
        })
        .collect();
    for (class, _) in &boundary_ways {
        *counts.entry((*class as u8, class.min_zoom())).or_default() += 1;
    }
    for (key, n) in counts {
        groups.insert(key, Vec::with_capacity(n));
    }
    let mut before = 0;
    for &(id, class, is_area, min_zoom, span) in &ways {
        if is_area {
            pass1.ways.push((id, class, is_area, min_zoom, area_refs.push_bytes(pass1.way_refs.bytes(span))));
            continue;
        }
        if class == Class::Coastline as u8 {
            coast.push((id, coast_refs.push_bytes(pass1.way_refs.bytes(span))));
        }
        groups.entry((class, min_zoom)).or_default().push((false, span));
        before += 1;
    }
    drop(ways);
    for (class, span) in boundary_ways {
        groups.entry((class as u8, class.min_zoom())).or_default().push((true, span));
        before += 1;
    }
    let way_refs = std::mem::take(&mut pass1.way_refs);
    // The joined lines stay in their group's buffer (copied into one, they were held twice for a moment). A
    // group's buffer is sized for its ways' node lists – joining drops the shared end nodes; reversing a way can
    // lengthen a node's varint by a byte, hence the room per way – and not shrunk: room never written to takes no
    // memory.
    let mut lines: Vec<LineGroup> = groups
        .into_par_iter()
        .map(|((class, min_zoom), ways)| {
            let bytes: usize = ways.iter().map(|(_, s)| s.len as usize + 2).sum();
            let (mut refs, mut spans) = (RefArena(Vec::with_capacity(bytes)), Vec::with_capacity(ways.len()));
            merge_lines_by(
                &ways,
                |(boundary, span)| {
                    if *boundary { member_refs.to_vec(*span) } else { way_refs.to_vec(*span) }
                },
                |ids| spans.push(refs.push(&ids)),
            );
            LineGroup { class, min_zoom, refs, spans }
        })
        .collect();
    drop(way_refs);
    let line_count: usize = lines.iter().map(|g| g.spans.len()).sum();
    eprintln!("merged {before} ways into {line_count} lines in {:.1?}", t_merge.elapsed());

    // Pass 3: nodes.
    let t = Instant::now();
    // The ids, sorted and distinct, are collected range by range of ids (`NodeIds::collect`): all of them with their
    // duplicates – hundreds of millions for Germany, 8 bytes each – were the largest list of the reading.
    let all_ids = || {
        pass1
            .ways
            .iter()
            .flat_map(|w| area_refs.iter(w.4))
            .chain(lines.iter().flat_map(|g| g.spans.iter().flat_map(|s| g.refs.iter(*s))))
            .chain(coast.iter().flat_map(|c| coast_refs.iter(c.1)))
            .chain(members.iter().flat_map(|m| member_refs.iter(m.2)))
            .chain(pass1.labels.node_ids())
    };
    let ids = NodeIds::collect(all_ids);
    // Positions as fixed-point world coordinates (2³² across the world, about 1 cm), delta-coded in the order of the
    // node ids ([`Positions`]): the blocks hand them over in the order of the file, which is the order of the ids.
    let mut positions = Positions::with_capacity(ids.len());
    let context_zoom = context_zoom(opts);
    let mut places: Vec<PlaceFeature> = Vec::new();
    let mut node_labels = NodeLabels::default();
    each_block(
        path,
        |block| {
            let mut places: Vec<PlaceFeature> = Vec::new();
            let mut node_labels = NodeLabels::default();
            let mut found: Vec<(usize, Packed)> = Vec::new();
            let mut visit = |id: i64, lon: f64, lat: f64, tags: &mut dyn Iterator<Item = (&str, &str)>| {
                let point = || {
                    let (x, y) = lon_lat_to_world(lon, lat);
                    [x, y]
                };
                if let Some(i) = ids.find(id) {
                    found.push((i, pack(point())));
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
            (places, node_labels, found)
        },
        |(mut p, mut l, found)| {
            places.append(&mut p);
            node_labels.append(&mut l);
            for (i, position) in found {
                positions.push(i, position);
            }
        },
    )?;
    places.shrink_to_fit();
    positions.finish(ids.len());
    eprintln!(
        "pass 3 (nodes): {} node positions ({:.0} MB), {} places in {:.1?}",
        ids.len(),
        positions.memory() as f64 / 1e6,
        places.len(),
        t.elapsed()
    );

    // Every node list now names its nodes by their place in the table of positions instead of their OSM id, and the
    // list of ids is given back: equal nodes keep equal numbers, so rings still join by their ends. Every id there
    // is in the list – it was built from these lists.
    let t_index = Instant::now();
    let index = |id: i64| ids.find(id).expect("a node of the lists") as i64;
    remap(&mut pass1.ways, |w| &mut w.4, &mut area_refs, &index);
    for g in &mut lines {
        remap(&mut g.spans, |s| s, &mut g.refs, &index);
    }
    remap(&mut coast, |c| &mut c.1, &mut coast_refs, &index);
    remap(&mut members, |m| &mut m.2, &mut member_refs, &index);
    pass1.labels.map_nodes(&index);
    let node_count = ids.len();
    drop(ids);
    eprintln!("node lists by position: {node_count} nodes in {:.1?}", t_index.elapsed());

    // Resolve geometry. The order keeps the peak low: what is resolved first is what frees the most input – the
    // labels (house numbers on ways, named lines), then the multipolygons (their member ways), then the areas and
    // lines – and each input is dropped as soon as it is used up.
    let t = Instant::now();
    let resolve_packed = |refs: &[i64]| -> Option<Vec<Packed>> {
        // Allocated at its final size: collected from an iterator of options, the list would grow by doubling and
        // keep up to twice the room it needs (hundreds of millions of points for Germany).
        let mut points = Vec::with_capacity(refs.len());
        let mut lookup = positions.lookup();
        for i in refs {
            points.push(lookup.get(*i as usize)?);
        }
        Some(points)
    };
    let resolve = |refs: &[i64]| -> Option<Vec<P>> { resolve_packed(refs).map(|p| unpack_all(&p)) };
    if let Some(kept) = &mut data_ids {
        kept.nodes = places.iter().map(|p| p.id).collect();
        kept.nodes.par_sort_unstable();
        kept.nodes.dedup();
    }
    let mut data = Data { places, ids: data_ids, ..Data::default() };
    let member = |id: i64| member_index.get(&id).map(|i| member_refs.to_vec(members[*i].2));

    // Labels.
    let t_labels = Instant::now();
    let labels = labels::resolve(std::mem::take(&mut pass1.labels), node_labels, &resolve, &member, store)?;
    eprintln!(
        "labels: {} points, {} house numbers ({} longer than 7 bytes), {} named lines in {:.1?}",
        labels.points.len(),
        labels.numbers.len(),
        labels.numbers.long(),
        labels.lines.len(),
        t_labels.elapsed()
    );
    data.labels = labels;

    // The multipolygons: after these the member ways are no longer needed.
    let multipolygon_areas: Vec<AreaFeature> = std::mem::take(&mut pass1.multipolygons)
        .par_iter()
        .map(|(_, class, members)| -> std::io::Result<Vec<AreaFeature>> {
            let ways = |outer: bool| -> Vec<Vec<i64>> {
                members.iter().filter(|(_, o)| *o == outer).filter_map(|(id, _)| member(*id)).collect()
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
            polygons
                .into_iter()
                .map(|rings: Vec<Vec<P>>| {
                    let rings = rings.iter().map(|r| store.put(r)).collect::<std::io::Result<_>>()?;
                    let mut area = AreaFeature::new(*class, rings);
                    area.max_zoom = max_zoom(area.max_zoom);
                    Ok(area)
                })
                .collect()
        })
        .collect::<std::io::Result<Vec<Vec<AreaFeature>>>>()?
        .into_iter()
        .flatten()
        .collect();
    member_index.clear();
    drop(members);
    drop(member_refs);

    // The areas (allocated once at their number, with room for the multipolygons), the coastline and the lines.
    let ways = std::mem::take(&mut pass1.ways);
    data.areas.reserve_exact(ways.len() + multipolygon_areas.len());
    for (_, class, _, _, refs) in ways {
        let class = Class::from_u8(class).expect("a fill class");
        if let Some(points) = resolve_packed(&area_refs.to_vec(refs)) {
            let mut area = AreaFeature::new(class, vec![store.put_packed(&points)?]);
            area.max_zoom = max_zoom(area.max_zoom);
            data.areas.push(area);
        }
    }
    drop(area_refs);
    data.areas.extend(multipolygon_areas);
    data.coast = coast.iter().filter_map(|(id, refs)| Some((*id, resolve(&coast_refs.to_vec(*refs))?))).collect();
    drop(coast_refs);
    // One list at the lines' number, filled group by group, each group's buffer given back once used; a line with a
    // node missing from the extract keeps no points and is taken out in place.
    data.lines.reserve_exact(line_count);
    for LineGroup { class, min_zoom, refs, spans } in lines {
        let group: Vec<LineFeature> = spans
            .par_iter()
            .map(|span| -> std::io::Result<LineFeature> {
                Ok(LineFeature {
                    class,
                    min_zoom,
                    max_zoom: max_zoom(u8::MAX),
                    points: match resolve_packed(&refs.to_vec(*span)) {
                        Some(p) => store.put_packed(&p)?,
                        None => Points::default(),
                    },
                })
            })
            .collect::<std::io::Result<_>>()?;
        data.lines.extend(group);
    }
    data.lines.retain(|l| !l.points.is_empty());
    eprintln!(
        "geometry: {} lines, {} areas, {} places in {:.1?}",
        data.lines.len(),
        data.areas.len(),
        data.places.len(),
        t.elapsed()
    );
    Ok(data)
}

/// Lines of one class and minimum zoom, joined: their node lists in a buffer of their own.
struct LineGroup {
    class: u8,
    min_zoom: u8,
    refs: RefArena,
    spans: Vec<Span>,
}

/// The zoom level a context extract stops at.
fn context_zoom(opts: &Options) -> Option<u8> {
    opts.context.map(|(z, _)| z)
}

/// Applies `map` to every node of the node lists in `arena` named by `items` (through `span`), in place: `map` gives
/// each node its rank among the sorted node ids, and ranks lie no further apart than the ids themselves, so each
/// list's zig-zag varints only get shorter (the bytes they leave free stay unused). In parallel, by chunks of items,
/// whose node lists lie one after the other in the buffer in the order of the items.
pub(crate) fn remap<T: Send>(
    items: &mut [T],
    span: impl Fn(&mut T) -> &mut Span + Sync,
    arena: &mut RefArena,
    map: &(dyn Fn(i64) -> i64 + Sync),
) {
    let mut jobs = Vec::new();
    let (mut rest, mut base) = (arena.0.as_mut_slice(), 0u64);
    for chunk in items.chunks_mut(1 << 16) {
        let start = span(&mut chunk[0]).start();
        let end = chunk.iter_mut().map(|w| span(w).start() + span(w).len as u64).max().unwrap_or(start);
        assert!(start >= base, "the node lists are in the order of the items");
        let (_, after) = std::mem::take(&mut rest).split_at_mut((start - base) as usize);
        let (mine, after) = after.split_at_mut((end - start) as usize);
        (rest, base) = (after, end);
        jobs.push((chunk, mine, start));
    }
    jobs.into_par_iter().for_each(|(chunk, bytes, offset)| {
        let (mut ids, mut out) = (Vec::new(), Vec::new());
        for item in chunk {
            let s = span(item);
            let at = (s.start() - offset) as usize;
            let len = s.len as usize;
            ids.clear();
            ids.extend(decode_refs(&bytes[at..at + len]).map(map));
            out.clear();
            encode_refs(&ids, &mut out);
            assert!(out.len() <= len, "a node list grew when its ids became ranks");
            bytes[at..at + out.len()].copy_from_slice(&out);
            s.len = out.len() as u32;
        }
    });
}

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

/// The node lists of many ways in one buffer, compact – zig-zag varints of the differences between neighbours
/// (consecutive nodes of a way mostly have close ids: about 3 bytes each instead of 8) –: no allocation of its own
/// per way, and given back to the system in one piece – millions of small blocks, once freed, stay with the
/// allocator.
#[derive(Debug, Default)]
pub struct RefArena(Vec<u8>);

/// Where a way's node list lies in a [`RefArena`]: 12 bytes, aligned to 4 (with a `u64` start, 16 – the lists of
/// tens of millions of ways hold one each).
#[derive(Clone, Copy, Debug)]
pub struct Span {
    start: [u32; 2],
    len: u32,
}

impl Span {
    /// The same list in a buffer appended at `offset`.
    pub(crate) fn moved(self, offset: u64) -> Span {
        Span::new(self.start() + offset, self.len)
    }

    fn new(start: u64, len: u32) -> Span {
        Span { start: [start as u32, (start >> 32) as u32], len }
    }

    fn start(&self) -> u64 {
        (self.start[1] as u64) << 32 | self.start[0] as u64
    }
}

impl RefArena {
    /// Copies a list in the encoding of [`RefArena::push`] (from another buffer).
    fn push_bytes(&mut self, bytes: &[u8]) -> Span {
        let start = self.0.len();
        self.0.extend_from_slice(bytes);
        Span::new(start as u64, bytes.len() as u32)
    }

    pub(crate) fn push(&mut self, ids: &[i64]) -> Span {
        let start = self.0.len();
        encode_refs(ids, &mut self.0);
        Span::new(start as u64, (self.0.len() - start) as u32)
    }

    fn bytes(&self, span: Span) -> &[u8] {
        &self.0[span.start() as usize..span.start() as usize + span.len as usize]
    }

    pub(crate) fn iter(&self, span: Span) -> impl Iterator<Item = i64> + '_ {
        decode_refs(self.bytes(span))
    }

    pub(crate) fn to_vec(&self, span: Span) -> Vec<i64> {
        decode_refs_vec(self.bytes(span))
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.0.shrink_to_fit();
    }

    /// Appends another arena; its spans move by the returned offset.
    pub(crate) fn append(&mut self, other: &mut RefArena) -> u64 {
        let offset = self.0.len() as u64;
        self.0.append(&mut other.0);
        offset
    }
}

/// Sorted, distinct node ids, delta-coded: in blocks of [`ID_BLOCK`], the first id of each block in full and the
/// others as varints of their distance to the one before (consecutive needed nodes have close ids: about a byte
/// each instead of the 4 of their low halves – Germany's 187 M ids in about 0.25 GB instead of 0.75 GB). A lookup
/// searches the blocks' first ids, then decodes at most one block.
#[derive(Debug, Default)]
pub struct NodeIds {
    /// The first id of each block.
    firsts: Vec<i64>,
    /// Where each block's varints start in `deltas`.
    starts: Vec<u64>,
    /// Per id but the first of its block: its distance to the id before, less one, as an LEB128 varint.
    deltas: Vec<u8>,
    len: usize,
    /// The id pushed last.
    last: i64,
}

/// Ids per block of [`NodeIds`].
const ID_BLOCK: usize = 64;

impl NodeIds {
    /// From sorted, distinct ids.
    #[cfg(test)]
    pub fn new(ids: Vec<i64>) -> NodeIds {
        let mut out = NodeIds::default();
        for id in ids {
            out.push(id);
        }
        out
    }

    /// Appends an id above all before it.
    fn push(&mut self, id: i64) {
        if self.len.is_multiple_of(ID_BLOCK) {
            self.firsts.push(id);
            self.starts.push(self.deltas.len() as u64);
        } else {
            let last = self.last;
            debug_assert!(id > last, "ids sorted and distinct");
            let mut d = (id.wrapping_sub(last) as u64) - 1;
            while d >= 0x80 {
                self.deltas.push((d as u8) | 0x80);
                d >>= 7;
            }
            self.deltas.push(d as u8);
        }
        self.last = id;
        self.len += 1;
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
        // Batches: ranges until `max` ids (at least one range).
        let mut batches = Vec::new();
        let mut rest = ranges.as_slice();
        while let Some(first) = rest.first() {
            let (mut n, mut k) = (0, 0);
            while k < rest.len() && (k == 0 || n + rest[k].1 <= max) {
                n += rest[k].1;
                k += 1;
            }
            batches.push((first.0, rest[k - 1].0, n));
            rest = &rest[k..];
        }
        // One buffer for all batches, at the size of the largest: a buffer of its own per batch, each a little
        // larger than the one before, left the system's allocator holding the earlier ones (2 GB of them for
        // Germany, macOS).
        let mut batch: Vec<i64> = Vec::with_capacity(batches.iter().map(|b| b.2).max().unwrap_or(0));
        let mut out = NodeIds::default();
        for (from, to, _) in batches {
            batch.clear();
            batch.extend(all().filter(|id| (from..=to).contains(&(id >> RANGE_BITS))));
            batch.par_sort_unstable();
            batch.dedup();
            for id in &batch {
                out.push(*id);
            }
        }
        drop(batch);
        out.firsts.shrink_to_fit();
        out.starts.shrink_to_fit();
        out.deltas.shrink_to_fit();
        out
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// The index of `id`.
    pub fn find(&self, id: i64) -> Option<usize> {
        let block = self.firsts.partition_point(|f| *f <= id).checked_sub(1)?;
        let mut at = block * ID_BLOCK;
        let mut current = self.firsts[block];
        if current == id {
            return Some(at);
        }
        let end = self.len.min(at + ID_BLOCK);
        let mut bytes = &self.deltas[self.starts[block] as usize..];
        while at + 1 < end {
            let (mut d, mut shift) = (0u64, 0);
            loop {
                let b = bytes[0];
                bytes = &bytes[1..];
                d |= ((b & 0x7f) as u64) << shift;
                shift += 7;
                if b < 0x80 {
                    break;
                }
            }
            current = current.wrapping_add(d.wrapping_add(1) as i64);
            at += 1;
            if current >= id {
                return (current == id).then_some(at);
            }
        }
        None
    }
}

/// How many ids (duplicates included) [`NodeIds::collect`] holds at a time: 256 MB (0.3.0; with 512 MB the batch
/// set the peak of the reading, beside the lists of the ways; a pass more over the ids takes about a second for
/// Germany).
const BATCH: usize = 32 << 20;

/// Node positions by their rank among the sorted node ids, delta-coded: in blocks of [`POSITION_BLOCK`] ranks, which
/// of them were found (a bit each), and per position found its x and y as zig-zag varints of the difference to the
/// one before in the block. Nodes with neighbouring ids mostly lie close together (a way's nodes are created
/// together), so about 5 bytes a node instead of 8 – Germany's 187 M positions in under 1 GB instead of 1.5 GB.
#[derive(Debug, Default)]
pub struct Positions {
    found: Vec<u64>,
    starts: Vec<u64>,
    bytes: Vec<u8>,
    /// Ranks pushed so far (found or not).
    len: usize,
    /// The position pushed last in the current block.
    last: (i64, i64),
    /// Positions handed over out of order (an extract not sorted by id): looked up here.
    late: HashMap<usize, Packed>,
}

/// Ranks per block of [`Positions`].
const POSITION_BLOCK: usize = 64;

impl Positions {
    /// Room for `n` ranks, at about the bytes they take found (grown by doubling, the table would be held twice for a
    /// moment).
    fn with_capacity(n: usize) -> Positions {
        let blocks = n.div_ceil(POSITION_BLOCK);
        Positions {
            found: Vec::with_capacity(blocks),
            starts: Vec::with_capacity(blocks),
            bytes: Vec::with_capacity(n * 11 / 2),
            ..Positions::default()
        }
    }

    /// Adds the position of rank `i`; ranks skipped are not found. Ranks come in ascending order but for extracts not
    /// sorted by id.
    fn push(&mut self, i: usize, position: Packed) {
        if i < self.len {
            self.late.insert(i, position);
            return;
        }
        while self.len < i {
            self.next_rank();
        }
        let k = self.next_rank();
        let b = self.found.len() - 1;
        self.found[b] |= 1 << k;
        let (x, y) = ((position >> 32) as i64, (position & 0xffff_ffff) as i64);
        for d in [x - self.last.0, y - self.last.1] {
            let mut z = ((d << 1) ^ (d >> 63)) as u64;
            while z >= 0x80 {
                self.bytes.push((z as u8) | 0x80);
                z >>= 7;
            }
            self.bytes.push(z as u8);
        }
        self.last = (x, y);
    }

    /// Opens a rank (not found yet) and gives its place in its block.
    fn next_rank(&mut self) -> usize {
        let k = self.len % POSITION_BLOCK;
        if k == 0 {
            self.found.push(0);
            self.starts.push(self.bytes.len() as u64);
            self.last = (0, 0);
        }
        self.len += 1;
        k
    }

    /// Ends the table at `len` ranks and gives back the room it grew into.
    fn finish(&mut self, len: usize) {
        while self.len < len {
            self.next_rank();
        }
        self.found.shrink_to_fit();
        self.starts.shrink_to_fit();
        self.bytes.shrink_to_fit();
    }

    /// Bytes the table takes.
    fn memory(&self) -> usize {
        (self.found.len() + self.starts.len()) * 8 + self.bytes.len() + self.late.len() * 24
    }

    /// Looks positions up, keeping the block decoded last (a way's nodes mostly lie in the same few blocks).
    fn lookup(&self) -> Lookup<'_> {
        Lookup { positions: self, block: usize::MAX, upto: 0, at: 0, x: 0, y: 0, decoded: [MISSING; POSITION_BLOCK] }
    }
}

/// Lookups in [`Positions`]: the block looked at last, decoded as far as asked for.
struct Lookup<'a> {
    positions: &'a Positions,
    block: usize,
    /// Ranks of the block decoded so far, and where its bytes go on.
    upto: usize,
    at: usize,
    x: i64,
    y: i64,
    decoded: [Packed; POSITION_BLOCK],
}

impl Lookup<'_> {
    fn get(&mut self, i: usize) -> Option<Packed> {
        let (b, k) = (i / POSITION_BLOCK, i % POSITION_BLOCK);
        let p = self.positions;
        if b != self.block {
            (self.block, self.upto, self.at, self.x, self.y) = (b, 0, p.starts[b] as usize, 0, 0);
        }
        let found = p.found[b];
        while self.upto <= k {
            self.decoded[self.upto] = if found >> self.upto & 1 == 0 {
                MISSING
            } else {
                self.x += unzigzag(read_varint(&p.bytes, &mut self.at));
                self.y += unzigzag(read_varint(&p.bytes, &mut self.at));
                (self.x as u64) << 32 | self.y as u64
            };
            self.upto += 1;
        }
        match self.decoded[k] {
            MISSING => p.late.get(&i).copied(),
            position => Some(position),
        }
    }
}

fn unzigzag(z: u64) -> i64 {
    ((z >> 1) as i64) ^ -((z & 1) as i64)
}

fn read_varint(bytes: &[u8], at: &mut usize) -> u64 {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let b = bytes[*at];
        *at += 1;
        v |= ((b & 0x7f) as u64) << shift;
        if b < 0x80 {
            return v;
        }
        shift += 7;
    }
}

/// A node position not found (`geom::pack` never gives it).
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
        remap(&mut ways, |w| &mut w.4, &mut arena, &|id| table.find(id).unwrap() as i64);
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
    fn positions_by_rank() {
        let mut positions = Positions::default();
        let at = |i: usize| pack([0.5 + i as f64 * 1e-6, 0.3 - (i % 7) as f64 * 1e-6]);
        // Found: every rank but multiples of 5, one rank handed over late, a far jump.
        for i in (0..300).filter(|i| i % 5 != 0 && *i != 77) {
            positions.push(i, if i == 151 { pack([0.01, 0.99]) } else { at(i) });
        }
        positions.push(77, at(77));
        positions.finish(310);
        let mut lookup = positions.lookup();
        for i in [3, 299, 1, 151, 152, 77, 64, 63, 128] {
            assert_eq!(lookup.get(i), Some(if i == 151 { pack([0.01, 0.99]) } else { at(i) }), "rank {i}");
        }
        for i in [0, 5, 300, 305, 309] {
            assert_eq!(lookup.get(i), None, "rank {i}");
        }
    }

    #[test]
    fn small_lists() {
        // Tens of millions of each for Germany.
        assert_eq!(size_of::<Span>(), 12);
        assert_eq!(size_of::<Way>(), 24);
        assert_eq!(size_of::<(bool, Span)>(), 16);
    }

    #[test]
    fn compact_refs() {
        let ids = vec![1, 2, 3, 1_000_000_000_000, 5, -7, i64::MAX, i64::MIN, 0];
        let mut arena = RefArena::default();
        let (a, b, c) = (arena.push(&ids), arena.push(&[]), arena.push(&[100, 101, 102, 99]));
        assert_eq!(arena.to_vec(a), ids);
        assert!(arena.to_vec(b).is_empty());
        assert_eq!(c.len, 2 + 3);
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
