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

/// The category of a former street name (spec § 5.3, § 7.2): a named place whose name is the street's former name
/// (OpenStreetMap's `old_name`) and whose street is its name today. Not an answer of its own: it leads a search to
/// today's street.
pub const FORMER_NAME: &str = "old_name";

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
/// What a typing error costs a named place (spec § 5.4), so that the order of exact answers holds with one error too:
/// a street typed exactly (0.75), a place with an error (0.74, `index::PLACE_TYPO`), a named place with an error (at
/// most [`TYPED_MOST`]), a street with an error (0.70). In its whole name – "Brandenburger Tro", or the name without its
/// place's name, "Hauptbahnhf" for Berlin Hauptbahnhof – an error costs 0.05, as before; in only a word of a longer
/// name 0.15:
/// "Potsdm" is the city of Potsdam typed with an error, not Potsdam Hauptbahnhof (G-10). An error in the place the
/// named place lies in costs what it costs a street (0.05) – unless the name is itself a word of that place's name
/// ("Oder" of Frankfurt (Oder)), which only splits the place typed in two. A name completed from the start typed
/// counts as one error (spec § 5.5) and costs 0.05, as before 0.2.4.
const WHOLE_ERROR: f64 = 0.05;
const PART_ERROR: f64 = 0.15;
const PLACE_ERROR: f64 = 0.05;
const COMPLETION: f64 = 0.05;
/// The most a named place typed with an error in its name scores: below a place typed with one (0.74).
const TYPED_MOST: f64 = 0.73;

/// Whether a name is the words asked for, within `errors` typing errors, on its own or beside its place's name.
fn whole_within(name: &str, wanted: &str, errors: usize, named: &NamedView) -> bool {
    distance(wanted, name, errors).is_some()
        || [named.place_key, named.short_key, named.district_key]
            .iter()
            .filter(|k| k.chars().count() >= COMPLETE_MIN)
            .filter_map(|k| name.strip_prefix(*k).or_else(|| name.strip_suffix(*k)))
            .any(|rest| !rest.is_empty() && distance(wanted, rest, errors).is_some())
}

/// What a name found only in its brackets loses: "Ruhbank (Fernsehturm)" is a stop named after the tower, not the tower.
const IN_BRACKETS: f64 = 0.02;

/// Whether a key is found in a name only within brackets: `(Fernsehturm)` of "Ruhbank (Fernsehturm)".
fn only_in_brackets(name: &str, wanted: &str) -> bool {
    if !name.contains('(') {
        return false;
    }
    let mut outside = String::new();
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if depth == 0 => outside.push(c),
            _ => {}
        }
    }
    !key(&outside).contains(wanted)
}

/// What prominence adds to the score at most (spec § 5.6): a prominent named place found by a part of its name comes
/// before an obscure one of exactly that name – "Fernsehturm" is the tower in Berlin, not a bar called so –, and the
/// score stays below a place's (0.85).
const PROMINENT: f64 = 0.04;

/// Between a category and the importance kept with it in the index (spec § 5.6, § 7.2): the unit separator, which no
/// tag of OpenStreetMap holds.
const MARK: char = '\u{1f}';

/// A category as the index keeps it: with the named place's importance, where it has one.
pub(crate) fn stored_category(category: &str, importance: u8) -> String {
    if importance == 0 { category.to_owned() } else { format!("{category}{MARK}{}", importance.min(100)) }
}

/// A category as the index keeps it, split into the category and the importance.
pub(crate) fn split_category(stored: &str) -> (&str, u8) {
    match stored.split_once(MARK) {
        Some((category, importance)) => (category, importance.parse::<u8>().map_or(0, |i| i.min(100))),
        None => (stored, 0),
    }
}

/// How much people look for a kind of named place by its name, 0 to 100 (spec § 5.6): stations, airports and sights
/// most, then public buildings and large venues, then shops, restaurants, offices and crafts – there are many of
/// those, and their names are often those of something bigger ("Hauptbahnhof", "Fernsehturm", "Zum Dom").
pub fn category_weight(category: &str) -> u8 {
    let (key, value) = category.split_once('=').unwrap_or((category, ""));
    match (key, value) {
        ("aeroway", "aerodrome") => 90,
        // A sight a little more than a station: many stations are named after the sight beside them ("Brandenburger
        // Tor", "Olympiastadion").
        ("tourism", "attraction" | "museum" | "zoo" | "theme_park" | "aquarium") => 85,
        ("historic", "castle" | "monument" | "city_gate" | "palace" | "fort") => 85,
        ("leisure", "stadium") => 85,
        ("railway", "station") => 80,
        ("amenity", "university" | "townhall" | "theatre" | "concert_hall") => 70,
        ("aeroway", "terminal") | ("man_made", "lighthouse" | "tower" | "observatory") => 70,
        ("amenity", "hospital" | "place_of_worship" | "arts_centre" | "ferry_terminal" | "bus_station") => 60,
        ("railway", "halt") | ("leisure", "park" | "garden" | "nature_reserve") | ("tourism", "viewpoint") => 60,
        ("landuse", "recreation_ground") => 60,
        // Since 0.4: what lies outside towns. A field's or a wood's name is rarely looked for alone.
        ("natural", "peak" | "volcano" | "glacier" | "water" | "bay" | "gorge") | ("waterway", "waterfall") => 60,
        ("place", "island" | "islet" | "archipelago") => 65,
        ("natural", "wood") | ("landuse", "forest") => 25,
        ("natural", _) => 40,
        ("place", _) => 10,
        ("historic", _) | ("man_made", _) => 50,
        ("amenity", "college" | "library" | "cinema" | "courthouse" | "prison" | "school") => 50,
        ("shop", "mall" | "department_store") | ("office", "government") => 50,
        ("tourism", _) => 40,
        ("leisure", _) => 30,
        ("amenity", "restaurant" | "cafe" | "bar" | "pub" | "fast_food" | "biergarten" | "ice_cream") => 20,
        ("amenity", _) => 30,
        ("shop" | "office" | "healthcare", _) => 20,
        _ => 10,
    }
}

/// What an obscure piece of nature loses, so that it comes after a street of its name (0.75).
const OBSCURE: f64 = 0.1;

/// Whether a named place is a field, a wood, a pond or a hill that OpenStreetMap links to neither Wikidata nor
/// Wikipedia (importance under 40): there are 200,000 of them in Germany, and many are called like streets – "Am Mühlberg",
/// "Regenrückhaltebecken Schillerstraße".
fn obscure_nature(stored_category: &str) -> bool {
    let (category, importance) = split_category(stored_category);
    let nature = category == "landuse=forest" || matches!(category.split_once('='), Some(("natural" | "place", _)));
    nature && importance < 40
}

/// How prominent a named place is, 0 to 100: its category's weight and the importance the source gives it, half
/// each (spec § 5.6).
pub(crate) fn prominence(stored_category: &str) -> u8 {
    let (category, importance) = split_category(stored_category);
    ((u16::from(category_weight(category)) + u16::from(importance)) / 2) as u8
}

/// Whether a name is the words asked for and the name of its place, in either order – "Leipzig Hauptbahnhof" for
/// "Hauptbahnhof Leipzig", "Berliner Fernsehturm" for "Fernsehturm Berlin", "Frankfurt (Main) Hauptbahnhof" for
/// "Hauptbahnhof Frankfurt": the rest of the name starts with a key of its place and is at most a few letters longer.
/// Since 0.2.3 also without a place asked for: "Olympiastadion Berlin" is the whole name for "Olympiastadion", as the
/// station "Olympiastadion" beside it is – then prominence decides.
fn name_and_place(name: &str, wanted: &str, named: &NamedView) -> bool {
    let rest = name.strip_prefix(wanted).or_else(|| name.strip_suffix(wanted)).filter(|r| !r.is_empty());
    let Some(rest) = rest else { return false };
    [named.place_key, named.short_key, named.district_key]
        .iter()
        .filter(|k| k.chars().count() >= COMPLETE_MIN)
        .any(|k| rest.starts_with(*k) && rest.len() <= k.len() + 6)
}

/// The score of a sight of nature asked for by its landscape: above the place named after both (0.85).
const LANDSCAPE: f64 = 0.86;

/// Whether a reading names a summit or another known piece of nature and the landscape in the brackets of its place's
/// name: "Feldberg Schwarzwald" is the mountain in Feldberg (Schwarzwald). With the brackets typed it is the
/// municipality, whose name is written so. Only where the place is named after it, and only nature OpenStreetMap links
/// to Wikidata or Wikipedia (importance 40): every other name keeps the order of § 5.4.
fn by_landscape(named: &NamedView, name: &str, reading: &Reading, wanted: &str, place: &str) -> bool {
    let (category, importance) = split_category(named.category);
    let nature = category == "tourism=viewpoint" || category.starts_with("natural=");
    nature
        && importance >= 40
        && name == wanted
        && named.short_key == wanted
        && !reading.place.contains('(')
        && named
            .place
            .split_once('(')
            .and_then(|(_, rest)| rest.split_once(')'))
            .is_some_and(|(landscape, _)| !place.is_empty() && key(landscape) == place)
}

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
    let place = key(&reading.place);
    let postcode = reading.postcode.as_deref();
    let most = if place.is_empty() && postcode.is_none() { CANDIDATES_ANYWHERE } else { CANDIDATES };
    if name_unfinished && found.len() < most {
        // A completion already found is told by a set, not by a scan of all found – with thousands of completions
        // that scan was quadratic; and no more are taken than are looked at.
        let mut seen: std::collections::HashSet<usize> = found.iter().map(|(id, _, _)| *id).collect();
        for id in store.names_with_prefix(&wanted, COMPLETE_KEYS) {
            if found.len() >= most {
                break;
            }
            if seen.insert(id) {
                found.push((id, 1, true));
            }
        }
    }
    found.truncate(most);
    let mut out = Vec::new();
    for (id, errors, completed) in found {
        let named = store.named(id);
        if split_category(named.category).0 == FORMER_NAME {
            continue;
        }
        if postcode.is_some_and(|p| !named.postcode.is_empty() && named.postcode != p) {
            continue;
        }
        let name = key(named.name);
        let landscape = errors == 0 && !completed && by_landscape(&named, &name, reading, &wanted, &place);
        let in_place = if landscape { Some((0, false)) } else { in_place(&named, &place, place_unfinished) };
        let Some((place_errors, place_completed)) = in_place else { continue };
        let whole = name == wanted
            || (completed && name.starts_with(&wanted))
            || (errors == 0 && name_and_place(&name, &wanted, &named));
        let natural = if reading.natural { 0.0 } else { 0.05 };
        let prominence = prominence(named.category);
        let brackets = if !whole && only_in_brackets(named.name, &wanted) { IN_BRACKETS } else { 0.0 };
        let error = if completed {
            COMPLETION
        } else if whole || whole_within(&name, &wanted, errors, &named) {
            WHOLE_ERROR
        } else {
            PART_ERROR
        };
        let splits_place = [named.place_key, named.short_key].iter().any(|k| !k.is_empty() && k.contains(&wanted));
        let place_error = if splits_place { PART_ERROR } else { PLACE_ERROR };
        let score = (if whole { WHOLE } else { PART })
            - natural
            - brackets
            - errors as f64 * error
            - place_errors as f64 * place_error
            + PROMINENT * f64::from(prominence) / 100.0
            - if obscure_nature(named.category) { OBSCURE } else { 0.0 };
        let mut hit = answer(&named, store);
        let most = if errors > 0 && !completed { TYPED_MOST } else { 0.84 };
        hit.score = if landscape { LANDSCAPE } else { (score * 100.0).round().clamp(0.0, most * 100.0) / 100.0 };
        hit.prominence = prominence;
        // While its name is being typed, a named place ranks with the completions: an abbreviation like "Hamb." or a
        // shop called "Frankf" must not hide the place the typed letters start (§ 5.5, § 5.6).
        let completed = completed || place_completed || name_unfinished;
        // An error in the part of the name that is its place's name is an error in the place (G-1).
        let place_typed =
            if place_errors == 0 && errors > 0 && !completed && typed_in_place(&name, &wanted, errors, &named) {
                errors
            } else {
                place_errors
            };
        hit.matched = Matched {
            reading: 0,
            place_errors,
            street_errors: errors,
            completed,
            place_typed,
            part: errors == 0 && !whole && place.is_empty() && postcode.is_none(),
        };
        out.push((hit, id));
    }
    out
}

/// Whether the typing errors of a name lie in the part that is its place's name: "rathauskassl" for "Rathaus Kastl" in
/// Kastl – the rest typed right, the place's name within `errors`.
fn typed_in_place(name: &str, wanted: &str, errors: usize, named: &NamedView) -> bool {
    [named.place_key, named.short_key].iter().filter(|k| k.chars().count() >= COMPLETE_MIN).any(|k| {
        let suffix = name
            .strip_suffix(*k)
            .filter(|rest| !rest.is_empty())
            .and_then(|rest| wanted.strip_prefix(rest))
            .is_some_and(|typed| distance(typed, k, errors).is_some());
        let prefix = name
            .strip_prefix(*k)
            .filter(|rest| !rest.is_empty())
            .and_then(|rest| wanted.strip_suffix(rest))
            .is_some_and(|typed| distance(typed, k, errors).is_some());
        suffix || prefix
    })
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
        category: Some(split_category(named.category).0.to_owned()),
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
    fn categories_keep_the_importance() {
        assert_eq!(stored_category("railway=station", 0), "railway=station");
        assert_eq!(split_category(&stored_category("railway=station", 60)), ("railway=station", 60));
        assert_eq!(split_category("shop=bakery"), ("shop=bakery", 0));
        assert_eq!(prominence(&stored_category("railway=station", 60)), 70);
        assert!(only_in_brackets("Ruhbank (Fernsehturm)", "fernsehturm"));
        assert!(!only_in_brackets("Fernsehturm (Stuttgart)", "fernsehturm"));
        assert!(!only_in_brackets("Berliner Fernsehturm", "fernsehturm"));
        assert!(obscure_nature("place=locality") && obscure_nature("natural=water\u{1f}30"));
        assert!(!obscure_nature("natural=peak\u{1f}60") && !obscure_nature("tourism=attraction"));
        assert!(prominence("railway=station") > prominence("amenity=restaurant"));
        assert!(prominence("tourism=attraction") > prominence("amenity=bar"));
        assert!(prominence("amenity=bar\u{1f}100") < prominence("railway=station\u{1f}100"));
    }

    #[test]
    fn a_name_is_found_by_its_parts() {
        assert_eq!(name_keys("Berliner Fernsehturm"), ["berlinerfernsehturm", "fernsehturm", "berliner"]);
        assert_eq!(name_keys("Café am Markt"), ["cafeammarkt", "ammarkt", "markt", "cafe"]);
        assert_eq!(name_keys("Apotheke am Markt"), ["apothekeammarkt", "ammarkt", "markt", "apotheke"]);
        assert_eq!(name_keys("Zoo"), ["zoo"]);
        assert!(name_keys("!").is_empty());
    }
}
