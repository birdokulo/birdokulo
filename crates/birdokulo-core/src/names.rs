// SPDX-License-Identifier: AGPL-3.0-or-later
//! Named places (spec § 5.6): shops, sights, offices, stations … from OpenStreetMap, found by their name – with the
//! place they lie in or without – and answered with the quality `name`, their category and, where they have one, their
//! address.

use crate::{
    index::{COMPLETE_KEYS, COMPLETE_MIN, Hit, Matched, Quality, Store},
    normalize::{distance, key, tolerance},
    query::Reading,
};

/// Where something lies: place, district, municipality, with the keys to compare them by – kept once for all the
/// named places that share it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Locality {
    pub(crate) place: String,
    pub(crate) place_key: String,
    /// The key of the part of the place's name people often leave out ("Frankfurt" of "Frankfurt am Main"), or empty.
    pub(crate) short_key: String,
    pub(crate) district: String,
    pub(crate) district_key: String,
    /// The municipality's official key, or empty.
    pub(crate) area: String,
}

/// A named place as the index keeps it.
#[derive(Debug, Clone)]
pub(crate) struct Named {
    pub(crate) name: String,
    /// Index into the index's categories.
    pub(crate) category: u32,
    pub(crate) street: String,
    pub(crate) housenumber: String,
    /// Index into the postcodes; 0 is none.
    pub(crate) postcode: u32,
    /// Index into the localities.
    pub(crate) locality: u32,
    pub(crate) lon: f64,
    pub(crate) lat: f64,
    /// One bit per source.
    pub(crate) sources: u32,
}

/// A named place as the search reads it, from either store.
#[derive(Debug)]
pub(crate) struct NamedView<'a> {
    pub(crate) name: &'a str,
    pub(crate) category: &'a str,
    pub(crate) street: &'a str,
    pub(crate) housenumber: &'a str,
    pub(crate) postcode: &'a str,
    pub(crate) place: &'a str,
    pub(crate) place_key: &'a str,
    pub(crate) short_key: &'a str,
    pub(crate) district: &'a str,
    pub(crate) district_key: &'a str,
    pub(crate) area: &'a str,
    pub(crate) lon: f64,
    pub(crate) lat: f64,
    pub(crate) sources: u32,
    /// How many addresses its place has, for ranking.
    pub(crate) place_size: usize,
}

/// A part of a name – the rest from a word on, or one word – is a key of its own from this many characters:
/// "Berliner Fernsehturm" is found by "Fernsehturm", "Apotheke am Markt" by "Apotheke" and by "Markt".
const PART_MIN: usize = 4;

/// The keys a name is found by: the whole name, the rest of it from each word on, and each word.
pub(crate) fn name_keys(name: &str) -> Vec<String> {
    let mut keys = vec![key(name)];
    let mut add = |part: String| {
        if part.chars().count() >= PART_MIN && !keys.contains(&part) {
            keys.push(part);
        }
    };
    for (at, _) in name.match_indices([' ', '-', '/']) {
        add(key(&name[at + 1..]));
    }
    for word in name.split([' ', '-', '/']) {
        add(key(word));
    }
    keys.retain(|k| !k.is_empty());
    keys
}

/// How many named places one reading looks at at most: with a place, to find those in it among all of a common name
/// ("Apotheke"); without a place, as answers.
const CANDIDATES: usize = 20_000;
const CANDIDATES_ANYWHERE: usize = 200;

/// The score of a named place found by its whole name, and by a part of it: above a street without a house number
/// (0.75), below a place (0.85) – "Berlin" is the city, not a shop called Berlin.
const WHOLE: f64 = 0.8;
const PART: f64 = 0.78;

/// The named places one reading of a query names, with the street their name stands in (the query's street words)
/// and the place they lie in. `unfinished` is the last word where it may be unfinished (spec § 5.5).
pub(crate) fn find(store: &impl Store, reading: &Reading, unfinished: Option<&str>) -> Vec<(Hit, usize)> {
    if reading.numbers.is_some() || store.name_count() == 0 {
        return Vec::new();
    }
    let wanted = key(&reading.street);
    if wanted.chars().count() < COMPLETE_MIN {
        return Vec::new();
    }
    let last = unfinished.filter(|_| reading.natural);
    let name_unfinished = last.is_some_and(|w| reading.street.ends_with(w));
    let place_unfinished = last.is_some_and(|w| reading.place.ends_with(w));
    // By the exact key, else – in the natural readings – within the typing tolerance; and, unfinished, what it
    // completes to. (id, typing errors, completed)
    let mut found: Vec<(usize, usize, bool)> =
        store.names_by_key(&wanted).into_iter().map(|id| (id, 0, false)).collect();
    // Typing errors only in a finished name: while it is typed, its completions are looked at instead – a search of
    // the name keys within the tolerance cost search as you type 1.4 ms in the median (Germany, 2026-12-12).
    if found.is_empty() && reading.natural && !name_unfinished {
        found = store
            .names_within(&wanted, tolerance(&wanted))
            .into_iter()
            .map(|(id, errors)| (id, errors, false))
            .collect();
        found.sort_by_key(|(id, errors, _)| (*errors, *id));
    }
    if name_unfinished {
        for id in store.names_with_prefix(&wanted, COMPLETE_KEYS) {
            if !found.iter().any(|(f, _, _)| *f == id) {
                found.push((id, 1, true));
            }
        }
    }
    let place = key(&reading.place);
    let postcode = reading.postcode.as_deref();
    found.truncate(if place.is_empty() && postcode.is_none() { CANDIDATES_ANYWHERE } else { CANDIDATES });
    let mut out = Vec::new();
    for (id, errors, completed) in found {
        let named = store.named(id);
        if postcode.is_some_and(|p| !named.postcode.is_empty() && named.postcode != p) {
            continue;
        }
        let Some((place_errors, place_completed)) = in_place(&named, &place, place_unfinished) else { continue };
        let whole = key(named.name) == wanted || (completed && key(named.name).starts_with(&wanted));
        let natural = if reading.natural { 0.0 } else { 0.05 };
        let score = (if whole { WHOLE } else { PART }) - natural - (errors + place_errors) as f64 * 0.05;
        let mut hit = answer(&named, store);
        hit.score = (score * 100.0).round().max(0.0) / 100.0;
        // While its name is being typed, a named place ranks with the completions: an abbreviation like "Hamb." or a
        // shop called "Frankf" must not hide the place the typed letters start (§ 5.5, § 5.6).
        let completed = completed || place_completed || name_unfinished;
        hit.matched = Matched { reading: 0, place_errors, street_errors: errors, completed };
        out.push((hit, id));
    }
    out
}

/// Whether a named place lies in the place or district asked for: with how many typing errors, and whether only by
/// completing an unfinished name. Nothing asked: anywhere.
fn in_place(named: &NamedView, wanted: &str, unfinished: bool) -> Option<(usize, bool)> {
    if wanted.is_empty() {
        return Some((0, false));
    }
    let names = [named.place_key, named.short_key, named.district_key];
    let names = names.iter().filter(|k| !k.is_empty());
    if names.clone().any(|k| *k == wanted) {
        return Some((0, false));
    }
    if unfinished && wanted.chars().count() >= COMPLETE_MIN && names.clone().any(|k| k.starts_with(wanted)) {
        return Some((0, true));
    }
    names.filter_map(|k| distance(wanted, k, tolerance(wanted))).min().map(|errors| (errors, unfinished))
}

/// The answer for a named place: its name, its address where it has one, its category.
pub(crate) fn answer(named: &NamedView, store: &impl Store) -> Hit {
    let sources = store.sources(named.sources);
    let mut label = named.name.to_owned();
    if !named.street.is_empty() {
        label.push_str(&format!(", {}", named.street));
        if !named.housenumber.is_empty() {
            label.push_str(&format!(" {}", named.housenumber));
        }
    }
    let postcode = (!named.postcode.is_empty()).then(|| named.postcode.to_owned());
    label.push_str(&format!(", {}{}", postcode.as_deref().map_or(String::new(), |p| format!("{p} ")), named.place));
    let mut hit = Hit {
        label,
        street: named.street.to_owned(),
        housenumbers: if named.housenumber.is_empty() { Vec::new() } else { vec![named.housenumber.to_owned()] },
        postcode,
        place: named.place.to_owned(),
        district: (!named.district.is_empty()).then(|| named.district.to_owned()),
        lat: named.lat,
        lon: named.lon,
        quality: Quality::Name,
        attribution: crate::attribution::attributions(&sources),
        sources,
        name: Some(named.name.to_owned()),
        category: Some(named.category.to_owned()),
        place_size: named.place_size,
        ..Hit::default()
    };
    hit.locate(named.area);
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_by_its_parts() {
        assert_eq!(name_keys("Berliner Fernsehturm"), ["berlinerfernsehturm", "fernsehturm", "berliner"]);
        assert_eq!(name_keys("Café am Markt"), ["cafeammarkt", "ammarkt", "markt", "cafe"]);
        assert_eq!(name_keys("Apotheke am Markt"), ["apothekeammarkt", "ammarkt", "markt", "apotheke"]);
        assert_eq!(name_keys("Zoo"), ["zoo"]);
        assert!(name_keys("!").is_empty());
    }
}
