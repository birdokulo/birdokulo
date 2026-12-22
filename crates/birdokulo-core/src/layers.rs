// SPDX-License-Identifier: AGPL-3.0-or-later
//! Several indexes as one (spec § 7.2): each source can be its own index file – one licence each, and a source whose
//! licence is unclear is built by the operator alone, without rebuilding the rest. Every layer is searched; the same
//! address from several layers becomes one answer, as the build would link it: the better quality wins, at equal
//! quality the official coordinate, and the sources, the attribution and a missing postcode or district are joined.

use crate::index::{Coverage, Geocoder, Hit, Meta, Nearby, Options, Quality, Query, Reverse, rank};
use crate::normalize::key;

/// A layer: an index or an index file.
pub type Layer = Box<dyn Geocoder + Send + Sync>;

/// How far apart one address may lie in two layers, in metres: as far as the build links them (spec § 7.2); a
/// street's centre may move further.
const SAME_HOUSE: f64 = 300.0;
const SAME_STREET: f64 = 2000.0;
/// Place answers of two layers within this many metres are one place: their centres are means of different addresses.
const SAME_PLACE: f64 = 10_000.0;

/// Answers more than asked from each layer, so that joining does not leave fewer than `limit`.
const MORE: usize = 5;

/// Several layers, searched as one.
pub struct Layers(Vec<Layer>);

impl Layers {
    /// The layers in the order given; the order decides nothing.
    pub fn new(layers: Vec<Layer>) -> Self {
        Layers(layers)
    }
}

impl std::fmt::Debug for Layers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Layers({})", self.0.len())
    }
}

impl Geocoder for Layers {
    fn find(&self, query: &Query, options: &Options) -> Vec<Hit> {
        if let [one] = self.0.as_slice() {
            return one.find(query, options);
        }
        let more = Options { limit: options.limit + MORE, ..*options };
        let found: Vec<Hit> = self.0.iter().flat_map(|layer| layer.find(query, &more)).collect();
        let mut hits: Vec<Hit> = Vec::new();
        for hit in closest(found) {
            match hits.iter_mut().find(|h| same(h, &hit)) {
                Some(found) => join(found, hit),
                None => hits.push(hit),
            }
        }
        rank(&mut hits, options.focus);
        hits.truncate(options.limit);
        hits
    }

    /// Each layer's nearest, joined where two name the same house, the nearest first.
    fn reverse(&self, lat: f64, lon: f64, options: &Reverse) -> Vec<Hit> {
        if let [one] = self.0.as_slice() {
            return one.reverse(lat, lon, options);
        }
        by_distance(self.0.iter().flat_map(|layer| layer.reverse(lat, lon, options)), options.limit)
    }

    /// Each layer's nearest, joined as for [`Self::reverse`].
    fn nearby(&self, lat: f64, lon: f64, options: &Nearby) -> Vec<Hit> {
        if let [one] = self.0.as_slice() {
            return one.nearby(lat, lon, options);
        }
        by_distance(self.0.iter().flat_map(|layer| layer.nearby(lat, lon, options)), options.limit)
    }

    /// Summed over the layers.
    fn names(&self) -> usize {
        self.0.iter().map(|l| l.names()).sum()
    }

    /// Summed over the layers: an address in two layers counts twice.
    fn size(&self) -> (usize, usize) {
        self.0.iter().map(|l| l.size()).fold((0, 0), |(s, a), (s2, a2)| (s + s2, a + a2))
    }

    /// The dates of all layers; where two name the same source, the later date.
    fn meta(&self) -> Meta {
        let mut meta = Meta::default();
        for layer in &self.0 {
            for (source, date) in layer.meta().dates {
                let entry = meta.dates.entry(source).or_default();
                if date > *entry {
                    *entry = date;
                }
            }
        }
        meta
    }

    /// Summed over the layers: an address in two layers counts twice.
    fn coverage(&self) -> Coverage {
        let mut coverage = Coverage::default();
        for layer in &self.0 {
            coverage.add(layer.coverage());
        }
        coverage
    }
}

/// Answers of several layers joined where two name the same thing, the nearest first.
fn by_distance(found: impl Iterator<Item = Hit>, limit: usize) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    for hit in found {
        match hits.iter_mut().find(|h| same(h, &hit)) {
            Some(found) => {
                let distance = found.distance.zip(hit.distance).map(|(a, b)| a.min(b));
                join(found, hit);
                found.distance = distance;
            }
            None => hits.push(hit),
        }
    }
    hits.sort_by(|a, b| a.distance.unwrap_or(0.0).total_cmp(&b.distance.unwrap_or(0.0)).then(a.label.cmp(&b.label)));
    hits.truncate(limit);
    hits
}

/// What one index would have kept: per reading of the query, only the places with the fewest typing errors, and
/// only exact street names where any layer has one – each layer alone would take the closest it has ("Friedrichshafen"
/// for "Friedrichshain", where Berlin is another layer).
fn closest(hits: Vec<Hit>) -> Vec<Hit> {
    let best = |reading: usize| {
        let of = || hits.iter().filter(move |h| h.matched.reading == reading);
        let place = of().map(|h| h.matched.place_errors).min().unwrap_or(0);
        let street = of().filter(|h| h.matched.place_errors == place).map(|h| h.matched.street_errors).min();
        (place, street.unwrap_or(0))
    };
    let keep: Vec<bool> = hits
        .iter()
        .map(|h| {
            let (place, street) = best(h.matched.reading);
            h.matched.place_errors == place && (street > 0 || h.matched.street_errors == 0)
        })
        .collect();
    hits.into_iter().zip(keep).filter_map(|(h, k)| k.then_some(h)).collect()
}

/// Whether two answers name the same address, street or place.
fn same(a: &Hit, b: &Hit) -> bool {
    let street = |h: &Hit| h.quality == Quality::Street;
    let place = |h: &Hit| h.quality == Quality::Place;
    let limit = if place(a) && place(b) {
        SAME_PLACE
    } else if street(a) && street(b) {
        SAME_STREET
    } else {
        SAME_HOUSE
    };
    if place(a) != place(b) {
        return false;
    }
    let name = |h: &Hit| h.quality == Quality::Name;
    if name(a) || name(b) {
        return name(a) && name(b) && a.name == b.name && metres(a, b) <= SAME_HOUSE;
    }
    a.housenumbers == b.housenumbers
        && key(&a.street) == key(&b.street)
        && key(&a.place) == key(&b.place)
        && metres(a, b) <= limit
}

/// Roughly, which is enough for some hundred metres.
fn metres(a: &Hit, b: &Hit) -> f64 {
    let lat = (a.lat + b.lat).to_radians() / 2.0;
    let dx = (a.lon - b.lon).to_radians() * lat.cos();
    let dy = (a.lat - b.lat).to_radians();
    (dx * dx + dy * dy).sqrt() * 6_371_000.0
}

fn official(hit: &Hit) -> bool {
    hit.sources.iter().any(|s| s != "osm" && s != "interpolated")
}

/// Joins `other` into `hit`.
fn join(hit: &mut Hit, mut other: Hit) {
    let better = other.quality < hit.quality || (other.quality == hit.quality && official(&other) && !official(hit));
    if better {
        std::mem::swap(hit, &mut other);
    }
    if other.quality == hit.quality {
        for source in other.sources {
            if !hit.sources.contains(&source) {
                hit.sources.push(source);
            }
        }
        hit.attribution = crate::attribution::attributions(&hit.sources);
    }
    // A postcode only from a house that exists, not from neighbours: found, not guessed.
    if hit.postcode.is_none()
        && other.quality <= Quality::PartialBlock
        && let Some(postcode) = other.postcode
    {
        if let Some(head) = hit.label.strip_suffix(&format!(", {}", hit.place)) {
            hit.label = format!("{head}, {postcode} {}", hit.place);
        }
        hit.postcode = Some(postcode);
    }
    if hit.district.is_none() {
        hit.district = other.district;
    }
    if hit.municipality_key.is_none() && other.municipality_key.is_some() {
        (hit.municipality_key, hit.state, hit.country) = (other.municipality_key, other.state, other.country);
    } else if hit.state.is_none() && other.state.is_some() {
        (hit.state, hit.country) = (other.state, other.country);
    }
    hit.score = hit.score.max(other.score);
    hit.place_size = hit.place_size.max(other.place_size);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Index, Record};

    fn record(source: &str, street: &str, number: &str, postcode: &str, lon: f64) -> Record {
        Record {
            source: source.into(),
            street: street.into(),
            housenumber: number.into(),
            postcode: postcode.into(),
            place: "Musterstadt".into(),
            district: String::new(),
            area: String::new(),
            lon,
            lat: 52.5,
            ..Default::default()
        }
    }

    fn layer(records: &[Record]) -> Layer {
        let mut index = Index::default();
        for r in records {
            index.add(r);
        }
        Box::new(index)
    }

    #[test]
    fn one_address_from_two_layers_is_one_answer() {
        let official = layer(&[record("bb", "Lindenweg", "1", "", 13.0), record("bb", "Lindenweg", "3", "", 13.001)]);
        let osm = layer(&[record("osm", "Lindenweg", "1", "14612", 13.0005)]);
        let layers = Layers::new(vec![osm, official]);
        let hits = layers.search("Lindenweg 1, Musterstadt", 5);
        assert_eq!(hits.len(), 1, "{hits:?}");
        let hit = &hits[0];
        assert_eq!(hit.quality, Quality::Exact);
        assert_eq!(hit.lon, 13.0, "the official coordinate");
        assert_eq!(hit.sources, ["bb", "osm"]);
        assert_eq!(hit.label, "Lindenweg 1, 14612 Musterstadt", "the postcode from OpenStreetMap");
        assert_eq!(hit.attribution.len(), 2);
    }

    #[test]
    fn a_postcode_and_a_place_find_the_official_layer() {
        let official = layer(&[record("bb", "Lindenweg", "1", "", 13.0)]);
        let layers = Layers::new(vec![official]);
        assert_eq!(layers.search("Lindenweg 1, 14612 Musterstadt", 5).len(), 1);
        assert!(layers.search("Lindenweg 1, 14612", 5).is_empty(), "no place: it cannot tell");
    }

    #[test]
    fn the_closest_place_of_all_layers() {
        let mut a = record("be", "Mühlenstraße", "3", "", 13.0);
        a.place = "Friedrichshain".into();
        let mut b = record("bw", "Mühlenstraße", "1", "", 9.5);
        b.place = "Friedrichshafen".into();
        let hits = Layers::new(vec![layer(&[a]), layer(&[b])]).search("Mühlenstraße 1 Friedrichshain", 5);
        assert!(hits.iter().all(|h| h.place == "Friedrichshain"), "{hits:?}");
    }

    #[test]
    fn far_apart_is_not_the_same() {
        let a = layer(&[record("bb", "Lindenweg", "1", "", 13.0)]);
        let b = layer(&[record("osm", "Lindenweg", "1", "", 13.1)]);
        assert_eq!(Layers::new(vec![a, b]).search("Lindenweg 1 Musterstadt", 5).len(), 2);
    }
}
